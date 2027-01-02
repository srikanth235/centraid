package org.centraid.android.share

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import androidx.core.content.IntentCompat
import org.centraid.android.MainActivity
import java.io.File
import java.util.concurrent.Executors

public class ShareInReceiverActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val incoming = intent
        val fromApp = referrer?.host.orEmpty()
        val appContext = applicationContext
        ioExecutor.execute {
            val result = runCatching { ingestResult(appContext, incoming, fromApp) }
                .onFailure { Log.w("Centraid", "share-in failed: ${it.message}") }
                .getOrDefault(ShareInIngestResult(0, 1))
            runOnUiThread {
                if ((result.written > 0 || result.failed > 0) && !isFinishing) {
                    val launch = Intent(this, MainActivity::class.java)
                        .setAction(SHARE_READY)
                        .addFlags(
                            Intent.FLAG_ACTIVITY_NEW_TASK or
                                Intent.FLAG_ACTIVITY_SINGLE_TOP or
                                Intent.FLAG_ACTIVITY_CLEAR_TOP,
                        )
                    if (result.failed > 0) launch.putExtra(EXTRA_FAILED_ITEMS, result.failed)
                    startActivity(launch)
                }
                finish()
            }
        }
    }

    internal companion object {
        const val SHARE_READY: String = "org.centraid.SHARE_READY"
        const val EXTRA_FAILED_ITEMS: String = "org.centraid.SHARE_IN_FAILED_ITEMS"
        private val ioExecutor = Executors.newSingleThreadExecutor { task ->
            Thread(task, "centraid-share-in").apply { isDaemon = true }
        }

        fun ingest(
            context: Context,
            intent: Intent?,
            fromApp: String = "",
            inboxDir: File = ShareInboxWriter.inboxDir(context),
        ): Int = ingestResult(context, intent, fromApp, inboxDir).written

        fun ingestResult(
            context: Context,
            intent: Intent?,
            fromApp: String = "",
            inboxDir: File = ShareInboxWriter.inboxDir(context),
        ): ShareInIngestResult {
            if (intent == null) return ShareInIngestResult(0, 0)
            return when (intent.action) {
                Intent.ACTION_SEND -> ingestSingle(context, intent, fromApp, inboxDir)
                Intent.ACTION_SEND_MULTIPLE -> ingestMultiple(context, intent, fromApp, inboxDir)
                else -> ShareInIngestResult(0, 0)
            }
        }

        private fun ingestSingle(context: Context, intent: Intent, fromApp: String, inboxDir: File): ShareInIngestResult {
            val stream = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
            if (stream != null) {
                return if (runCatching { writeStream(context, stream, intent.type.orEmpty(), fromApp, inboxDir, ShareInboxWriter.MAX_FILE_BYTES) }.getOrNull() != null) {
                    ShareInIngestResult(1, 0)
                } else {
                    ShareInIngestResult(0, 1)
                }
            }
            val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
                ?: intent.getStringExtra(Intent.EXTRA_TEXT)
                ?: return ShareInIngestResult(0, 0)
            if (text.isBlank()) return ShareInIngestResult(0, 1)
            val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT).orEmpty()
            return runCatching {
                ShareInboxWriter.writeTextOrUrl(
                    inboxDir = inboxDir,
                    text = text,
                    fromApp = fromApp,
                    name = subject,
                    mime = intent.type.orEmpty(),
                )
                ShareInIngestResult(1, 0)
            }.getOrElse { ShareInIngestResult(0, 1) }
        }

        fun ingestMultiple(
            context: Context,
            intent: Intent,
            fromApp: String,
            inboxDir: File,
            byteLimit: Long = ShareInboxWriter.MAX_FILE_BYTES,
        ): ShareInIngestResult {
            val streams = IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
            if (!streams.isNullOrEmpty()) {
                return ingestItems(streams, byteLimit, oncePerSource = true) { uri, remaining ->
                    writeStream(context, uri, intent.type.orEmpty(), fromApp, inboxDir, remaining)
                }
            }
            val texts = intent.getStringArrayListExtra(Intent.EXTRA_TEXT)
                ?: intent.getCharSequenceArrayListExtra(Intent.EXTRA_TEXT)?.map(CharSequence::toString)
                ?: listOfNotNull(intent.getStringExtra(Intent.EXTRA_TEXT))
            val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT).orEmpty()
            return ingestItems(texts, byteLimit) { text, remaining ->
                if (text.isBlank()) return@ingestItems null
                ShareInboxWriter.writeTextOrUrl(
                    inboxDir = inboxDir,
                    text = text,
                    fromApp = fromApp,
                    name = subject,
                    mime = intent.type.orEmpty(),
                    maxBytes = remaining,
                )
            }
        }

        private fun <T> ingestItems(
            items: List<T>,
            byteLimit: Long,
            oncePerSource: Boolean = false,
            write: (T, Long) -> File?,
        ): ShareInIngestResult {
            val batch = items.take(MAX_SHARE_ITEMS)
            val savedSources = if (oncePerSource) mutableSetOf<T>() else null
            var remaining = byteLimit.coerceIn(0L, ShareInboxWriter.MAX_FILE_BYTES)
            var written = 0
            for (item in batch) {
                if (remaining == 0L) break
                if (savedSources?.contains(item) == true) continue
                val saved = runCatching { write(item, remaining) }.getOrNull() ?: continue
                savedSources?.add(item)
                remaining -= File(saved, ShareInboxWriter.PAYLOAD_FILE).length()
                written += 1
            }
            val requested = if (oncePerSource) batch.toSet().size else batch.size
            val overLimit = items.size - batch.size
            return ShareInIngestResult(written, requested - written + overLimit)
        }

        private fun writeStream(
            context: Context,
            uri: Uri,
            fallbackMime: String,
            fromApp: String,
            inboxDir: File,
            maxBytes: Long,
        ): File? {
            // Shares arrive through content grants. A file URI could point into our own private
            // cache and must never be treated as an externally granted import.
            if (!uri.scheme.equals("content", ignoreCase = true)) return null
            val resolver = context.contentResolver
            val mime = resolver.getType(uri)?.takeIf { it.isNotBlank() } ?: fallbackMime
            val name = queryDisplayName(context, uri)
            val stream = resolver.openInputStream(uri) ?: return null
            return stream.use { input ->
                ShareInboxWriter.writeFile(
                    inboxDir = inboxDir,
                    source = input,
                    mime = mime,
                    name = name,
                    fromApp = fromApp,
                    maxBytes = maxBytes,
                )
            }
        }

        private fun queryDisplayName(context: Context, uri: Uri): String {
            runCatching {
                context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val column = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                        if (column >= 0) {
                            val name = cursor.getString(column)
                            if (!name.isNullOrBlank()) return name
                        }
                    }
                }
            }
            return uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "shared"
        }

        private const val MAX_SHARE_ITEMS = 64
    }
}

internal data class ShareInIngestResult(val written: Int, val failed: Int)
