package dev.centraid.android.kit

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Network
import centraid.core.v1.AssistFile
import centraid.core.v1.AssistLoadRequest
import centraid.core.v1.AssistOffer
import centraid.core.v1.AssistRequest
import centraid.core.v1.ModelDownload
import centraid.core.v1.Request
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Locale
import java.util.TimeZone
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlin.coroutines.coroutineContext
import kotlin.coroutines.resume

internal object ModelFileTransfer {
    fun fromAssistFile(modelsDir: String, file: AssistFile): ModelDownload = ModelDownload(
        vision = false,
        url = file.url,
        file_name = file.file_name,
        sha256 = file.digest.ifEmpty { file.sha256 },
        bytes = file.bytes,
        models_dir = modelsDir,
        allow_cellular = file.allow_mobile_data && !file.waits_for_wifi,
    )

    fun isUnifiedBundleOffer(offer: AssistOffer): Boolean =
        offer == AssistOffer.ASSIST_OFFER_BUNDLE ||
            offer == AssistOffer.ASSIST_OFFER_MODEL ||
            offer == AssistOffer.ASSIST_OFFER_ADAPTER_ONLY

    fun loadRequest(
        modelPath: String,
        projectorPath: String = "",
        adapterPath: String = "",
        cacheDir: String = "",
    ): Request = Request(
        assist = AssistRequest(
            load = AssistLoadRequest(
                model_path = modelPath,
                projector_path = projectorPath,
                adapter_path = adapterPath,
                cache_dir = cacheDir,
            ),
        ),
    )

    enum class Outcome { KEPT, FAILED, PAUSED }

    /** Bytes so far for `file_name`, and whether the transfer is held for Wi-Fi. */
    @Volatile var onProgress: ((ModelDownload, Long, Boolean) -> Unit)? = null

    private val pauseFlags = ConcurrentHashMap<String, AtomicBoolean>()

    private fun key(transfer: ModelDownload) = "${transfer.models_dir}/${transfer.file_name}"

    /** Stop the running transfer of `fileName`, keeping what arrived so the next download resumes it. */
    fun pause(modelsDir: String, fileName: String) {
        pauseFlags["$modelsDir/$fileName"]?.set(true)
    }

    suspend fun download(context: Context, transfer: ModelDownload): Boolean =
        downloadOutcome(context, transfer) == Outcome.KEPT

    suspend fun downloadOutcome(context: Context, transfer: ModelDownload): Outcome {
        if (File(transfer.models_dir).canonicalFile != ChatModelStore.directory(context).canonicalFile) return Outcome.FAILED
        val flag = AtomicBoolean(false)
        pauseFlags[key(transfer)] = flag
        try {
            if (!transfer.allow_cellular && onUnmeteredNetwork(context) == null) onProgress?.invoke(transfer, 0L, true)
            // Without the member's consent to mobile data every redirect and byte read is pinned to
            // the unmetered network approved here: a Wi-Fi loss fails this attempt rather than
            // silently moving the socket onto mobile data.
            val approved = if (transfer.allow_cellular) null else awaitUnmeteredNetwork(context) ?: return Outcome.FAILED
            if (flag.get()) return Outcome.PAUSED
            val kept = downloadTo(
                transfer,
                unmetered = transfer.allow_cellular || approved != null,
                open = connectionOpener(
                    transfer,
                    openApproved = { url -> (approved?.openConnection(url) ?: url.openConnection()) as HttpURLConnection },
                    openDefault = { url -> url.openConnection() as HttpURLConnection },
                ),
                paused = flag,
            )
            return when {
                kept -> Outcome.KEPT
                flag.get() -> Outcome.PAUSED
                else -> Outcome.FAILED
            }
        } finally {
            pauseFlags.remove(key(transfer), flag)
        }
    }

    /** Cellular consent is per named bundle file transfer, not a one-time Wi-Fi check. */
    internal fun connectionOpener(
        transfer: ModelDownload,
        openApproved: (URL) -> HttpURLConnection,
        openDefault: (URL) -> HttpURLConnection,
    ): (URL) -> HttpURLConnection = if (transfer.allow_cellular) openDefault else openApproved

    internal suspend fun downloadTo(
        transfer: ModelDownload,
        unmetered: Boolean,
        paused: AtomicBoolean = AtomicBoolean(false),
        open: (URL) -> HttpURLConnection = { it.openConnection() as HttpURLConnection },
    ): Boolean = withContext(Dispatchers.IO) {
        val mutex = transferLocks.computeIfAbsent(key(transfer)) { Mutex() }
        mutex.withLock { downloadLocked(transfer, unmetered, open, paused) }
    }

    private suspend fun downloadLocked(
        transfer: ModelDownload,
        unmetered: Boolean,
        open: (URL) -> HttpURLConnection,
        paused: AtomicBoolean,
    ): Boolean {
        val name = transfer.file_name
        val expectedBytes = transfer.bytes
        val expectedHash = transfer.sha256
        val url = runCatching { URL(transfer.url) }.getOrNull() ?: return false
        if (
            url.protocol != "https" || url.userInfo != null || name.isBlank() ||
            name == "." || name == ".." || name.contains('/') || name.contains('\\') ||
            expectedBytes <= 0 || expectedHash.length != 64 || !expectedHash.all { it in '0'..'9' || it in 'a'..'f' }
        ) return false

        val directory = File(transfer.models_dir).canonicalFile
        val target = File(directory, name).canonicalFile
        if (target.parentFile != directory) return false
        if (!transfer.allow_cellular && !unmetered) return false
        if (!directory.exists() && !directory.mkdirs()) return false
        val modelKind = if (transfer.vision) "vision" else "bundle"
        // One partial per file and digest, kept across a pause so the next transfer resumes it;
        // any other partial of this file is stale (transfers for one target are serialized above).
        val partial = File(directory, ".$modelKind-$name.$expectedHash.part")
        val prefixes = listOf(".bundle-$name.", ".text-$name.", ".vision-$name.")
        directory.listFiles()
            ?.filter { file -> file != partial && file.name.endsWith(".part") && prefixes.any { file.name.startsWith(it) } }
            ?.forEach(File::delete)
        var resumeFrom = partial.length().takeIf { partial.isFile && it in 1 until expectedBytes } ?: 0L
        if (resumeFrom == 0L) partial.delete()
        if (directory.usableSpace < expectedBytes - resumeFrom) return false
        var connection: HttpURLConnection? = null
        var keepPartial = false
        return try {
            var currentUrl = url
            var redirects = 0
            var retries = 0
            var finalConnection: HttpURLConnection
            while (true) {
                coroutineContext.ensureActive()
                if (paused.get()) { keepPartial = true; return false }
                val nextConnection = open(currentUrl).apply {
                    instanceFollowRedirects = false
                    connectTimeout = 30_000
                    readTimeout = 30_000
                    requestMethod = "GET"
                    if (resumeFrom > 0) setRequestProperty("Range", "bytes=$resumeFrom-")
                    connect()
                }
                connection = nextConnection
                val response = nextConnection.responseCode
                if (response == 429) {
                    keepPartial = true
                    if (retries >= 3) return false
                    val wait = retryDelayMillis(nextConnection.getHeaderField("Retry-After"), retries++) ?: return false
                    nextConnection.disconnect()
                    var remaining = wait
                    while (remaining > 0 && !paused.get()) {
                        val step = minOf(remaining, 1_000L)
                        delay(step)
                        remaining -= step
                    }
                    currentUrl = url
                    redirects = 0
                    continue
                }
                if (response == 416 && resumeFrom > 0) {
                    nextConnection.disconnect()
                    partial.delete()
                    resumeFrom = 0
                    currentUrl = url
                    redirects = 0
                    continue
                }
                if (response in REDIRECT_CODES) {
                    val location = nextConnection.getHeaderField("Location") ?: return false
                    nextConnection.disconnect()
                    if (redirects == MAX_REDIRECTS) return false
                    redirects += 1
                    currentUrl = URL(currentUrl, location)
                    if (currentUrl.protocol != "https" || currentUrl.userInfo != null) return false
                    continue
                }
                if (response != 200 && response != 206) return false
                finalConnection = nextConnection
                break
            }
            keepPartial = false
            val resumed = finalConnection.responseCode == 206
            if (resumed && finalConnection.getHeaderField("Content-Range") != "bytes $resumeFrom-${expectedBytes - 1}/$expectedBytes") return false
            val start = if (resumed) resumeFrom else 0L
            if (finalConnection.contentLengthLong >= 0 && finalConnection.contentLengthLong != expectedBytes - start) return false
            val digest = MessageDigest.getInstance("SHA-256")
            if (resumed) {
                partial.inputStream().use { existing ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        val size = existing.read(buffer)
                        if (size < 0) break
                        digest.update(buffer, 0, size)
                    }
                }
            }
            var copied = start
            var reported = start
            finalConnection.inputStream.use { input ->
                java.io.FileOutputStream(partial, resumed).buffered().use { output ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        coroutineContext.ensureActive()
                        if (paused.get()) {
                            keepPartial = true
                            return false
                        }
                        val size = input.read(buffer)
                        if (size < 0) break
                        copied += size
                        if (copied > expectedBytes) return false
                        digest.update(buffer, 0, size)
                        output.write(buffer, 0, size)
                        if (copied - reported >= PROGRESS_STEP) {
                            reported = copied
                            onProgress?.invoke(transfer, copied, false)
                        }
                    }
                }
            }
            if (copied < expectedBytes) { keepPartial = true; return false }
            if (digest.digest().joinToString("") { "%02x".format(it.toInt() and 0xFF) } != expectedHash) return false
            replaceVerified(target, partial)
        } catch (cancelled: CancellationException) {
            keepPartial = true
            throw cancelled
        } catch (_: java.io.IOException) {
            keepPartial = true
            false
        } catch (_: Exception) {
            false
        } finally {
            connection?.disconnect()
            if (!keepPartial) partial.delete()
        }
    }

    internal fun retryDelayMillis(header: String?, attempt: Int, now: Long = System.currentTimeMillis()): Long? {
        val value = header?.trim()
        val seconds = value?.toLongOrNull()
        if (seconds != null && seconds >= 0) return if (seconds <= 900) seconds * 1_000L else null
        val date = value?.let {
            runCatching {
                SimpleDateFormat("EEE, dd MMM yyyy HH:mm:ss zzz", Locale.US).apply {
                    timeZone = TimeZone.getTimeZone("GMT")
                    isLenient = false
                }.parse(it)?.time
            }.getOrNull()
        }
        val wait = date?.let { (it - now).coerceAtLeast(0) } ?: (1_000L shl attempt.coerceIn(0, 2))
        return wait.takeIf { it <= 900_000L }
    }

    private fun onUnmeteredNetwork(context: Context): android.net.Network? {
        val manager = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return null
        val network = manager.activeNetwork ?: return null
        val capabilities = manager.getNetworkCapabilities(network) ?: return null
        return if (capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) &&
            (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
        ) network else null
    }

    private suspend fun awaitUnmeteredNetwork(context: Context): android.net.Network? {
        onUnmeteredNetwork(context)?.let { return it }
        val manager = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return null
        return suspendCancellableCoroutine { continuation ->
            val finished = AtomicBoolean(false)
            lateinit var callback: ConnectivityManager.NetworkCallback
            fun unregister() {
                if (finished.compareAndSet(false, true)) {
                    runCatching { manager.unregisterNetworkCallback(callback) }
                }
            }
            fun resumeIfUnmetered(network: android.net.Network) {
                if (continuation.isActive && finished.compareAndSet(false, true)) {
                    runCatching { manager.unregisterNetworkCallback(callback) }
                    continuation.resume(network)
                }
            }
            fun checkNetwork(network: Network) {
                val capabilities = manager.getNetworkCapabilities(network) ?: return
                if (
                    capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) &&
                    (capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                        capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
                ) resumeIfUnmetered(network)
            }
            callback = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = checkNetwork(network)

                override fun onCapabilitiesChanged(network: Network, networkCapabilities: NetworkCapabilities) = checkNetwork(network)
            }
            try {
                manager.registerDefaultNetworkCallback(callback)
                continuation.invokeOnCancellation { unregister() }
                manager.activeNetwork?.let(::checkNetwork)
            } catch (_: Exception) {
                if (continuation.isActive && finished.compareAndSet(false, true)) continuation.resume(null)
            }
        }
    }

    private fun replaceVerified(target: File, partial: File): Boolean {
        val previous = if (target.exists()) File(target.parentFile, ".${target.name}.${java.util.UUID.randomUUID()}.previous") else null
        if (previous != null && !target.renameTo(previous)) return false
        if (partial.renameTo(target)) {
            previous?.delete()
            ChatDeviceFacts.filesChanged()
            return true
        }
        if (previous != null) previous.renameTo(target)
        return false
    }

    private const val MAX_REDIRECTS = 5
    private const val PROGRESS_STEP = 1L shl 20
    private val REDIRECT_CODES = setOf(301, 302, 303, 307, 308)
    private val transferLocks = ConcurrentHashMap<String, Mutex>()
}
