package org.centraid.android.kit

import android.app.ActivityManager
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.StatFs
import centraid.core.v1.AssistFacts
import centraid.core.v1.AssistNetwork
import kotlinx.coroutines.launch

/**
 * What the phone says of itself for the chat's model plan: network, free space and memory. It is
 * pushed to Rust when it changes, never polled by Rust.
 */
internal class ChatDeviceFacts(
    private val context: Context,
    private val scope: kotlinx.coroutines.CoroutineScope,
    /** Whether the core took the facts; only facts it took count as said. */
    private val send: suspend (AssistFacts, reduceMotion: Boolean) -> Boolean,
) {
    data class Override(
        val network: AssistNetwork? = null,
        val freeBytes: Long? = null,
        val memoryBytes: Long? = null,
        /** Withhold the facts, so Chat stays on "Checking this phone". */
        val hold: Boolean = false,
        /** How many notifications the phone says it can hold (`NotifyLaunched.pending_cap`). */
        val pendingCap: Int? = null,
    )

    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    @Volatile private var lastSent: Pair<AssistFacts, Boolean>? = null
    private val refresher: () -> Unit = { refresh() }
    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) = refresh()
        override fun onLost(network: Network) = refresh()
    }

    fun start() {
        ChatModelStore.prepare(context)
        listener = refresher
        connectivity?.registerDefaultNetworkCallback(callback)
        refresh()
    }

    fun stop() {
        runCatching { connectivity?.unregisterNetworkCallback(callback) }
        if (listener === refresher) listener = null
    }

    fun refresh() = refresh(force = false)

    fun refresh(force: Boolean) {
        if (debugOverride.hold) return
        val facts = read() to reducedMotion(context)
        if (!force && facts == lastSent) return
        scope.launch { if (send(facts.first, facts.second)) lastSent = facts }
    }

    fun read(): AssistFacts {
        val forced = debugOverride
        return AssistFacts(
            network = forced.network ?: network(),
            free_bytes = forced.freeBytes ?: runCatching {
                ChatModelStore.directory(context).apply { mkdirs() }.let { StatFs(it.path).availableBytes }
            }.getOrDefault(0L),
            memory_bytes = forced.memoryBytes ?: ActivityManager.MemoryInfo().also {
                context.getSystemService(ActivityManager::class.java)?.getMemoryInfo(it)
            }.totalMem,
        )
    }

    private fun network(): AssistNetwork {
        val capabilities = connectivity?.getNetworkCapabilities(connectivity.activeNetwork)
            ?: return AssistNetwork.ASSIST_NETWORK_OFFLINE
        return when {
            !capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) -> AssistNetwork.ASSIST_NETWORK_OFFLINE
            capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) -> AssistNetwork.ASSIST_NETWORK_WIFI
            else -> AssistNetwork.ASSIST_NETWORK_CELLULAR
        }
    }

    companion object {
        @Volatile private var listener: (() -> Unit)? = null

        fun filesChanged() {
            listener?.invoke()
        }

        /**
         * Set only by a debuggable build from the launch intent (`MainActivity.DEBUG_FACTS_EXTRA`,
         * e.g. `network=cellular,free=200000000,memory=2000000000`; `hold=1` withholds the facts and
         * `cap=3` lowers the notification cap), so the model-lifecycle and Notify boards can be reached on an
         * emulator.
         */
        @Volatile var debugText: String = ""

        val debugOverride: Override get() = parse(debugText)

        fun parse(text: String): Override {
            var result = Override()
            for (pair in text.split(',')) {
                val parts = pair.split('=', limit = 2).map(String::trim)
                if (parts.size != 2) continue
                result = when (parts[0]) {
                    "network" -> when (parts[1]) {
                        "wifi" -> result.copy(network = AssistNetwork.ASSIST_NETWORK_WIFI)
                        "cellular" -> result.copy(network = AssistNetwork.ASSIST_NETWORK_CELLULAR)
                        "offline" -> result.copy(network = AssistNetwork.ASSIST_NETWORK_OFFLINE)
                        else -> result
                    }
                    "free" -> result.copy(freeBytes = parts[1].toLongOrNull())
                    "memory" -> result.copy(memoryBytes = parts[1].toLongOrNull())
                    "hold" -> result.copy(hold = parts[1] == "1")
                    "cap" -> result.copy(pendingCap = parts[1].toIntOrNull()?.takeIf { it > 0 })
                    else -> result
                }
            }
            return result
        }
    }
}
