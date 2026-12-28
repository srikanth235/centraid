package org.centraid.android.share

import android.content.ComponentName
import android.content.Intent
import android.net.Uri
import java.io.ByteArrayInputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.nio.file.Files
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.Shadows.shadowOf

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28])
class ShareInboxWriterTest {
    @Test
    fun theInboxDoesNotBecomeTheLaunchedTask() {
        val app = RuntimeEnvironment.getApplication()
        val component = ComponentName(app, ShareInReceiverActivity::class.java)
        val receiver = app.packageManager.getActivityInfo(component, 0)
        assertTrue(receiver.taskAffinity.isNullOrEmpty())
    }

    private fun tempInbox(): File = Files.createTempDirectory("centraid-share-inbox-test").toFile()

    @Test
    fun overlappingStartsDoNotDoubleFileTheSameShare() = runTest {
        val inbox = tempInbox()
        try {
            val item = ShareInboxWriter.writeTextOrUrl(inbox, "One item")
            val entered = CompletableDeferred<Unit>()
            val finish = CompletableDeferred<Unit>()
            val first = launch {
                ShareInboxWriter.drainPending(inbox) {
                    entered.complete(Unit)
                    finish.await()
                    assertTrue(item.deleteRecursively())
                }
            }
            entered.await()
            val again = launch {
                ShareInboxWriter.drainPending(inbox) { error("second drain claimed an item already in flight") }
            }
            finish.complete(Unit)
            first.join()
            again.join()
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun aShareDeliveredDuringAnActiveDrainIsNotLost() = runTest {
        val inbox = tempInbox()
        try {
            val first = ShareInboxWriter.writeTextOrUrl(inbox, "One item")
            val entered = CompletableDeferred<Unit>()
            val finish = CompletableDeferred<Unit>()
            val opening = launch {
                ShareInboxWriter.drainPending(inbox) {
                    entered.complete(Unit)
                    finish.await()
                    assertTrue(first.deleteRecursively())
                }
            }
            entered.await()
            val second = ShareInboxWriter.writeTextOrUrl(inbox, "Another item")
            var drained = false
            val arriving = launch {
                ShareInboxWriter.drainPending(inbox) {
                    assertFalse(first.exists())
                    assertTrue(second.isDirectory)
                    drained = true
                }
            }
            finish.complete(Unit)
            opening.join()
            arriving.join()
            assertTrue(drained)
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun writesTextItemWithManifestV1Schema() {
        val inbox = tempInbox()
        try {
            assertFalse(ShareInboxWriter.hasPendingItems(inbox))
            val uuid = ShareInboxWriter.newUuidV7(1_732_680_000_000L)
            val dir = ShareInboxWriter.writeTextOrUrl(
                inboxDir = inbox,
                text = "Buy oat milk\nand coffee beans",
                fromApp = "com.example.notes",
                name = "Groceries",
                receivedAtMs = 1_732_680_000_000L,
                uuid = uuid,
            )

            assertTrue(ShareInboxWriter.hasPendingItems(inbox))
            assertEquals(uuid, dir.name)
            assertEquals("Buy oat milk\nand coffee beans", File(dir, ShareInboxWriter.PAYLOAD_FILE).readText())
            val manifest = JSONObject(File(dir, ShareInboxWriter.MANIFEST_FILE).readText())
            assertEquals(1, manifest.getInt("v"))
            assertEquals("text", manifest.getString("type"))
            assertEquals("text/plain", manifest.getString("uti_or_mime"))
            assertEquals("Groceries", manifest.getString("name"))
            assertEquals("com.example.notes", manifest.getString("from_app"))
            assertEquals(1_732_680_000_000L, manifest.getLong("received_at"))
            assertEquals(setOf("payload", "manifest.json"), dir.list()?.toSet())
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun classifiesAndWritesUrlItem() {
        val inbox = tempInbox()
        try {
            val dir = ShareInboxWriter.writeTextOrUrl(
                inboxDir = inbox,
                text = "https://centraid.org/guide?tab=1",
                fromApp = "org.mozilla.firefox",
                name = "Guide",
                receivedAtMs = 1_732_680_001_000L,
            )

            assertEquals("https://centraid.org/guide?tab=1", File(dir, ShareInboxWriter.PAYLOAD_FILE).readText())
            val manifest = JSONObject(File(dir, ShareInboxWriter.MANIFEST_FILE).readText())
            assertEquals(1, manifest.getInt("v"))
            assertEquals("url", manifest.getString("type"))
            assertEquals("text/uri-list", manifest.getString("uti_or_mime"))
            assertEquals("org.mozilla.firefox", manifest.getString("from_app"))
            assertEquals("text", ShareInboxWriter.classifyText("Read https://centraid.org later"))
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun writesSingleFileAtomicallyWithUuidV7() {
        val inbox = tempInbox()
        try {
            val payloadBytes = byteArrayOf(0x25, 0x50, 0x44, 0x46, 0x2D, 0x31, 0x2E, 0x37)
            val dir = ShareInboxWriter.writeFile(
                inboxDir = inbox,
                source = ByteArrayInputStream(payloadBytes),
                mime = "application/pdf",
                name = "receipt.pdf",
                fromApp = "com.android.documentsui",
                receivedAtMs = 1_732_680_002_000L,
            )

            assertTrue("uuid must be lowercase RFC 9562 UUIDv7", isUuidV7(dir.name))
            assertArrayEquals(payloadBytes, File(dir, ShareInboxWriter.PAYLOAD_FILE).readBytes())
            val manifest = JSONObject(File(dir, ShareInboxWriter.MANIFEST_FILE).readText())
            assertEquals(1, manifest.getInt("v"))
            assertEquals("file", manifest.getString("type"))
            assertEquals("application/pdf", manifest.getString("uti_or_mime"))
            assertEquals("receipt.pdf", manifest.getString("name"))
            assertEquals("com.android.documentsui", manifest.getString("from_app"))
            assertEquals(setOf("payload", "manifest.json"), dir.list()?.toSet())
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun writesMultipleFilesIntoDistinctDirectories() {
        val inbox = tempInbox()
        try {
            val first = ShareInboxWriter.writeFile(
                inboxDir = inbox,
                source = ByteArrayInputStream("img-1".toByteArray()),
                mime = "image/jpeg",
                name = "one.jpg",
                receivedAtMs = 1_732_680_003_000L,
            )
            val second = ShareInboxWriter.writeFile(
                inboxDir = inbox,
                source = ByteArrayInputStream("img-2".toByteArray()),
                mime = "image/png",
                name = "two.png",
                receivedAtMs = 1_732_680_004_000L,
            )

            assertTrue(first.name != second.name)
            assertEquals(setOf(first.name, second.name), inbox.list()?.toSet())
            assertEquals("img-1", File(first, ShareInboxWriter.PAYLOAD_FILE).readText())
            assertEquals("img-2", File(second, ShareInboxWriter.PAYLOAD_FILE).readText())
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun fileCopyStopsAtConfiguredByteLimitAndRemovesPartialItem() {
        val inbox = tempInbox()
        try {
            val id = ShareInboxWriter.newUuidV7(1_732_680_007_000L)
            val failure = org.junit.Assert.assertThrows(IOException::class.java) {
                ShareInboxWriter.writeFile(
                    inboxDir = inbox,
                    source = ByteArrayInputStream(byteArrayOf(1, 2, 3, 4, 5, 6)),
                    mime = "application/octet-stream",
                    name = "large.bin",
                    uuid = id,
                    maxBytes = 4,
                )
            }
            assertEquals("shared file exceeds the size limit", failure.message)
            assertFalse(File(inbox, id).exists())
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun idempotentDirectoryLayoutByUuidAndFailedWriteCleanup() {
        val inbox = tempInbox()
        try {
            val uuid = ShareInboxWriter.newUuidV7(1_732_680_005_000L)
            ShareInboxWriter.writeText(inbox, "first", uuid = uuid, receivedAtMs = 1_732_680_005_000L)
            val rewritten = ShareInboxWriter.writeText(inbox, "second", uuid = uuid, receivedAtMs = 1_732_680_006_000L)

            assertEquals(listOf(uuid), inbox.list()?.toList())
            assertEquals("second", File(rewritten, ShareInboxWriter.PAYLOAD_FILE).readText())
            assertEquals(setOf("payload", "manifest.json"), rewritten.list()?.toSet())

            val failingStream = object : InputStream() {
                override fun read(): Int = throw IOException("stream interrupted")
            }
            val failedUuid = ShareInboxWriter.newUuidV7(1_732_680_007_000L)
            var threw = false
            try {
                ShareInboxWriter.writeFile(inbox, failingStream, "application/pdf", "broken.pdf", uuid = failedUuid)
            } catch (_: IOException) {
                threw = true
            }
            assertTrue(threw)
            assertFalse(File(inbox, failedUuid).exists())
            assertEquals(listOf(uuid), inbox.list()?.toList())
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun receiverIngestHandlesActionSendAndActionSendMultiple() {
        val app = RuntimeEnvironment.getApplication()
        val inbox = tempInbox()
        try {
            val sendUrl = Intent(Intent.ACTION_SEND).apply {
                type = "text/plain"
                putExtra(Intent.EXTRA_TEXT, "https://example.org/article")
                putExtra(Intent.EXTRA_SUBJECT, "Article")
            }
            assertEquals(1, ShareInReceiverActivity.ingest(app, sendUrl, "com.example.browser", inbox))

            val sendMultiple = Intent(Intent.ACTION_SEND_MULTIPLE).apply {
                type = "text/plain"
                putStringArrayListExtra(Intent.EXTRA_TEXT, arrayListOf("First note", "Second note"))
            }
            assertEquals(2, ShareInReceiverActivity.ingest(app, sendMultiple, "com.example.chat", inbox))

            val items = inbox.listFiles()?.filter { it.isDirectory }.orEmpty()
            assertEquals(3, items.size)
            val types = items.map { JSONObject(File(it, ShareInboxWriter.MANIFEST_FILE).readText()).getString("type") }.sorted()
            assertEquals(listOf("text", "text", "url"), types)
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun multipleShareKeepsGrantedContentAndRejectsPrivateFileUri() {
        val app = RuntimeEnvironment.getApplication()
        val inbox = tempInbox()
        val file = File(app.filesDir, "must-not-import.txt").apply { writeText("private") }
        val granted = Uri.parse("content://sender/shared/1")
        shadowOf(app.contentResolver).registerInputStream(granted, ByteArrayInputStream("shared".toByteArray()))
        try {
            val intent = Intent(Intent.ACTION_SEND_MULTIPLE).apply {
                type = "text/plain"
                putParcelableArrayListExtra(
                    Intent.EXTRA_STREAM,
                    arrayListOf(Uri.fromFile(file), granted),
                )
            }

            val result = ShareInReceiverActivity.ingestResult(app, intent, inboxDir = inbox)
            assertEquals(1, result.written)
            assertEquals(1, result.failed)
            val items = inbox.listFiles()?.filter { it.isDirectory }.orEmpty()
            assertEquals(1, items.size)
            assertEquals("shared", File(items.single(), ShareInboxWriter.PAYLOAD_FILE).readText())
        } finally {
            inbox.deleteRecursively()
            file.delete()
        }
    }

    @Test
    fun repeatingAUriRetriesAFailedOpenButDoesNotChargeOrSaveItTwice() {
        val app = RuntimeEnvironment.getApplication()
        val inbox = tempInbox()
        val first = Uri.parse("content://sender/one/guide.pdf")
        val other = Uri.parse("content://sender/two/guide.pdf")
        var attempts = 0
        val resolver = shadowOf(app.contentResolver)
        resolver.registerInputStreamSupplier(first) {
            attempts++
            if (attempts == 1) throw IOException("source temporarily unavailable")
            ByteArrayInputStream("abc".toByteArray())
        }
        resolver.registerInputStreamSupplier(other) { ByteArrayInputStream("abc".toByteArray()) }
        try {
            val intent = Intent(Intent.ACTION_SEND_MULTIPLE)
                .putParcelableArrayListExtra(Intent.EXTRA_STREAM, arrayListOf(first, first, first, other, first))
            val result = ShareInReceiverActivity.ingestMultiple(app, intent, "", inbox, byteLimit = 6L)
            assertEquals(ShareInIngestResult(2, 0), result)
            assertEquals(2, attempts)
            assertEquals(listOf("abc", "abc"), inbox.listFiles().orEmpty().map { File(it, ShareInboxWriter.PAYLOAD_FILE).readText() })

            val next = Intent(Intent.ACTION_SEND_MULTIPLE)
                .putParcelableArrayListExtra(Intent.EXTRA_STREAM, arrayListOf(first))
            assertEquals(ShareInIngestResult(1, 0), ShareInReceiverActivity.ingestResult(app, next, inboxDir = inbox))
            assertEquals(3, attempts)
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun repeatedTextRemainsTwoItems() {
        val inbox = tempInbox()
        try {
            val intent = Intent(Intent.ACTION_SEND_MULTIPLE)
                .putStringArrayListExtra(Intent.EXTRA_TEXT, arrayListOf("same", "same"))
            val result = ShareInReceiverActivity.ingestResult(RuntimeEnvironment.getApplication(), intent, inboxDir = inbox)
            assertEquals(ShareInIngestResult(2, 0), result)
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun failedItemsDoNotConsumeTheRemainingShareBudget() {
        val app = RuntimeEnvironment.getApplication()
        val inbox = tempInbox()
        try {
            val streams = arrayListOf<Uri>()
            for (payload in listOf("abc", "def", "gh")) {
                val uri = Uri.parse("content://sender/shared/$payload")
                shadowOf(app.contentResolver).registerInputStream(uri, ByteArrayInputStream(payload.toByteArray()))
                streams.add(uri)
            }
            val intent = Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, streams)
            val result = ShareInReceiverActivity.ingestMultiple(app, intent, "", inbox, byteLimit = 5L)
            assertEquals(ShareInIngestResult(2, 1), result)
            assertEquals(listOf("abc", "gh"), inbox.listFiles().orEmpty().map { File(it, ShareInboxWriter.PAYLOAD_FILE).readText() }.sorted())
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun blankTextCountsAsAFailureAlongsideSavedItems() {
        val inbox = tempInbox()
        try {
            val intent = Intent(Intent.ACTION_SEND_MULTIPLE)
                .putStringArrayListExtra(Intent.EXTRA_TEXT, arrayListOf("First", "  ", "https://centraid.org", "Last"))
            val result = ShareInReceiverActivity.ingestMultiple(RuntimeEnvironment.getApplication(), intent, "", inbox, byteLimit = 9L)
            assertEquals(ShareInIngestResult(2, 2), result)
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun oversizedTextItemIsReportedWithoutDroppingOtherItems() {
        val app = RuntimeEnvironment.getApplication()
        val inbox = tempInbox()
        try {
            val intent = Intent(Intent.ACTION_SEND_MULTIPLE).apply {
                type = "text/plain"
                putStringArrayListExtra(
                    Intent.EXTRA_TEXT,
                    arrayListOf("kept note", "x".repeat(ShareInboxWriter.MAX_TEXT_BYTES + 1)),
                )
            }

            val result = ShareInReceiverActivity.ingestResult(app, intent, inboxDir = inbox)

            assertEquals(1, result.written)
            assertEquals(1, result.failed)
            val items = inbox.listFiles()?.filter { it.isDirectory }.orEmpty()
            assertEquals(1, items.size)
            assertEquals("kept note", File(items.single(), ShareInboxWriter.PAYLOAD_FILE).readText())
        } finally {
            inbox.deleteRecursively()
        }
    }

    @Test
    fun sweepsAbandonedStagingDirectoriesOlderThan24HoursAndIgnoresStagingAsPending() {
        val inbox = tempInbox()
        try {
            val now = 1_796_000_000_000L
            val staleStaging = File(inbox, ".staging-old").apply {
                mkdirs()
                File(this, ShareInboxWriter.MANIFEST_FILE).writeText("""{"v":1}""")
                setLastModified(now - ShareInboxWriter.ABANDONED_STAGING_AGE_MS - 1_000L)
            }
            val recentStaging = File(inbox, ".staging-recent").apply {
                mkdirs()
                File(this, ShareInboxWriter.MANIFEST_FILE).writeText("""{"v":1}""")
                setLastModified(now - ShareInboxWriter.ABANDONED_STAGING_AGE_MS + 60_000L)
            }

            assertFalse(ShareInboxWriter.hasPendingItems(inbox, nowMs = now))
            assertFalse(staleStaging.exists())
            assertTrue(recentStaging.exists())

            val committed = ShareInboxWriter.writeText(inbox, "hello", receivedAtMs = now)
            committed.setLastModified(now - ShareInboxWriter.ABANDONED_STAGING_AGE_MS - 1_000L)
            assertEquals(0, ShareInboxWriter.sweepAbandonedStaging(inbox, nowMs = now))
            assertTrue(committed.exists())
            assertTrue(ShareInboxWriter.hasPendingItems(inbox, nowMs = now))
        } finally {
            inbox.deleteRecursively()
        }
    }

    private fun isUuidV7(id: String): Boolean {
        if (id.length != 36) return false
        return id.indices.all { index ->
            val ch = id[index]
            when (index) {
                8, 13, 18, 23 -> ch == '-'
                14 -> ch == '7'
                19 -> ch in listOf('8', '9', 'a', 'b')
                else -> ch in '0'..'9' || ch in 'a'..'f'
            }
        }
    }
}
