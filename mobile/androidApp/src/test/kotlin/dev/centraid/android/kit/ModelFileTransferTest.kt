package dev.centraid.android.kit

import centraid.core.v1.AssistNetwork
import centraid.core.v1.ModelDownload
import java.io.ByteArrayInputStream
import java.io.InputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.Rule

class ModelFileTransferTest {
    @get:Rule val temp = TemporaryFolder()

    @Test
    fun followsBoundedHttpsRedirectAndKeepsOnlyTheWholeVerifiedFile() = runTest {
        val bytes = "verified model bytes".toByteArray()
        val transfer = request("https://models.example/model", bytes)
        val calls = mutableListOf<String>()

        val completed = ModelFileTransfer.downloadTo(transfer, unmetered = true) { url ->
            calls += url.toString()
            if (calls.size == 1) {
                Connection(url, 302, header = "https://cdn.example/model")
            } else {
                Connection(url, 200, body = bytes)
            }
        }

        assertTrue(completed)
        assertEquals(listOf("https://models.example/model", "https://cdn.example/model"), calls)
        assertEquals(bytes.toList(), modelFile(transfer).readBytes().toList())
    }

    @Test
    fun wrongHashLeavesAnExistingVerifiedModelUntouched() = runTest {
        val bytes = "new model".toByteArray()
        val transfer = request("https://models.example/model", bytes).copy(sha256 = "0".repeat(64))
        val target = modelFile(transfer).apply { parentFile!!.mkdirs(); writeText("previous verified model") }

        val completed = ModelFileTransfer.downloadTo(transfer, unmetered = true) { url -> Connection(url, 200, body = bytes) }

        assertFalse(completed)
        assertEquals("previous verified model", target.readText())
    }

    @Test
    fun truncatedBodyDoesNotBecomeTheModel() = runTest {
        val full = "the complete model".toByteArray()
        val transfer = request("https://models.example/model", full)

        val completed = ModelFileTransfer.downloadTo(transfer, unmetered = true) { url ->
            Connection(url, 200, body = full.copyOf(full.size - 1), declaredLength = full.size.toLong())
        }

        assertFalse(completed)
        assertFalse(modelFile(transfer).exists())
    }

    @Test
    fun stalePartialIsRemovedBeforeTheNextVerifiedTransfer() = runTest {
        val bytes = "verified after interruption".toByteArray()
        val transfer = request("https://models.example/model", bytes)
        val stale = java.io.File(temp.root, ".text-model.bin.interrupted.part").apply { writeText("partial") }

        val completed = ModelFileTransfer.downloadTo(transfer, unmetered = true) { url ->
            Connection(url, 200, body = bytes)
        }

        assertTrue(completed)
        assertFalse(stale.exists())
        assertEquals(bytes.toList(), modelFile(transfer).readBytes().toList())
    }

    @Test
    fun unmeteredTextAndVisionTransfersStayBoundToTheApprovedNetwork() = runTest {
        val bytes = "existing model".toByteArray()
        val transfer = request("https://models.example/projector", bytes).copy(vision = true, allow_cellular = false)
        val target = modelFile(transfer).apply { parentFile!!.mkdirs(); writeText("previous verified model") }
        val calls = mutableListOf<String>()
        val open = ModelFileTransfer.connectionOpener(
            transfer,
            openApproved = { url ->
                calls += "approved:${transfer.vision}:${url.host}"
                throw IOException("approved Wi-Fi network was lost")
            },
            openDefault = { url ->
                calls += "default:${url.host}"
                Connection(url, 200, body = bytes)
            },
        )

        val completed = ModelFileTransfer.downloadTo(transfer, unmetered = true, open = open)

        assertFalse(completed)
        assertEquals(listOf("approved:true:models.example"), calls)
        assertEquals("previous verified model", target.readText())
    }

    @Test
    fun interruptedTransferHonoursRetryAfterAndOnlyAppendsTheRequestedRange() = runTest {
        val bytes = "verified after an interruption".toByteArray()
        val split = 9
        val transfer = request("https://models.example/model", bytes)
        assertFalse(ModelFileTransfer.downloadTo(transfer, unmetered = true) { url ->
            Connection(url, 200, body = bytes.copyOf(split), declaredLength = bytes.size.toLong())
        })
        // A pause while the server ignores Range must not truncate the existing partial.
        val paused = CompletableDeferred<Unit>()
        assertFalse(ModelFileTransfer.downloadTo(transfer, unmetered = true, paused = paused) { url ->
            paused.complete(Unit)
            Connection(url, 200, body = bytes)
        })
        val calls = mutableListOf<Connection>()
        val kept = ModelFileTransfer.downloadTo(transfer, unmetered = true) { url ->
            val response = if (calls.isEmpty()) Connection(url, 429, headers = mapOf("Retry-After" to "0"))
                else Connection(url, 206, body = bytes.copyOfRange(split, bytes.size),
                    headers = mapOf("Content-Range" to "bytes $split-${bytes.lastIndex}/${bytes.size}"))
            response.also(calls::add)
        }
        assertTrue(kept)
        assertEquals(listOf("bytes=$split-", "bytes=$split-"), calls.map { it.getRequestProperty("Range") })
        assertEquals(bytes.toList(), modelFile(transfer).readBytes().toList())
        assertEquals(3_000L, ModelFileTransfer.retryDelayMillis("3", 0))
        assertEquals(2_000L, ModelFileTransfer.retryDelayMillis("Thu, 01 Jan 1970 00:00:04 GMT", 0, 2_000L))
        assertEquals(null, ModelFileTransfer.retryDelayMillis("3600", 0))
    }

    @Test
    fun theDownloaderObeysTheNetworkThePageWasTold() {
        val cellular = AssistNetwork.ASSIST_NETWORK_CELLULAR
        assertEquals(ModelFileTransfer.Route.HOLD, ModelFileTransfer.route(allowCellular = false, told = cellular))
        assertEquals(ModelFileTransfer.Route.HOLD, ModelFileTransfer.route(allowCellular = false, told = AssistNetwork.ASSIST_NETWORK_OFFLINE))
        assertEquals(ModelFileTransfer.Route.DEFAULT, ModelFileTransfer.route(allowCellular = false, told = AssistNetwork.ASSIST_NETWORK_WIFI))
        assertEquals(ModelFileTransfer.Route.DEFAULT, ModelFileTransfer.route(allowCellular = true, told = cellular))
        assertEquals(ModelFileTransfer.Route.APPROVED_NETWORK, ModelFileTransfer.route(allowCellular = false, told = null))
    }

    @Test
    fun aPauseThatMetNoTransferStopsTheFileThatFollows() {
        val dir = temp.root.path
        ModelFileTransfer.pause(dir, "first.gguf")
        assertTrue(ModelFileTransfer.pausedBefore(dir, "second.gguf"))
        assertFalse(ModelFileTransfer.pausedBefore(dir, "second.gguf"))
        ModelFileTransfer.pause(dir, "first.gguf")
        assertFalse(ModelFileTransfer.pausedBefore(dir, "first.gguf"))
    }

    private fun request(url: String, bytes: ByteArray) = ModelDownload(
        url = url,
        file_name = "model.bin",
        sha256 = bytes.sha256(),
        bytes = bytes.size.toLong(),
        models_dir = temp.root.absolutePath,
        allow_cellular = false,
    )

    private fun modelFile(transfer: ModelDownload) = java.io.File(transfer.models_dir, transfer.file_name)

    private fun ByteArray.sha256() = MessageDigest.getInstance("SHA-256").digest(this)
        .joinToString("") { "%02x".format(it.toInt() and 0xff) }

    private class Connection(
        url: URL,
        private val status: Int,
        private val body: ByteArray = byteArrayOf(),
        private val header: String? = null,
        private val declaredLength: Long? = null,
        private val headers: Map<String, String> = emptyMap(),
    ) : HttpURLConnection(url) {
        override fun connect() = Unit
        override fun disconnect() = Unit
        override fun usingProxy() = false
        override fun getResponseCode() = status
        override fun getHeaderField(name: String?): String? = if (name.equals("Location", ignoreCase = true)) header else headers[name]
        override fun getInputStream(): InputStream = ByteArrayInputStream(body)
        override fun getContentLengthLong(): Long = if (status in 200..299) declaredLength ?: body.size.toLong() else -1L
    }
}
