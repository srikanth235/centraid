package dev.centraid.android.session

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.database.Cursor
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import centraid.core.v1.Envelope
import centraid.core.v1.LibraryAssetsRequest
import centraid.core.v1.LibraryDerivatives
import centraid.core.v1.LibraryStage
import centraid.core.v1.Request
import centraid.core.v1.RollPage
import dev.centraid.android.backup.LibraryRefs
import dev.centraid.core.CentraidCore
import dev.centraid.core.CoreOutcome
import java.io.ByteArrayOutputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.time.Instant

internal data class RollAssetRecord(
    val after: String,
    val video: Boolean,
    val byteSize: Long,
    val title: String,
    val capturedAt: String,
    val offsetMinutes: Int,
    val captureGroup: String,
    val changedInPlace: Boolean,
    val ref: String,
    val width: Int,
    val height: Int,
    val durationSeconds: Double,
    val latitude: Double?,
    val longitude: Double?,
)

internal data class RollPageResult(
    val assets: List<RollAssetRecord>,
    val nextCursor: String,
    val exhausted: Boolean,
)

internal data class LibraryStageOutcome(
    val ready: Boolean,
    val gone: Boolean = false,
    val sentence: String = "",
    val mediaType: String = "",
    val contentHash: String = "",
    val byteSize: Long = 0L,
    val alreadyHeld: Boolean = false,
    val derivativesHeld: List<String> = emptyList(),
    val priorAssetId: String = "",
    val priorContentHash: String = "",
)

internal data class LibraryHashOutcome(
    val ready: Boolean,
    val contentHash: String = "",
    val byteSize: Long = 0L,
)

internal object LibraryRoll {
    fun page(context: Context, ask: RollPage): RollPageResult = page(context, ask.cursor, ask.limit)

    fun page(context: Context, after: String, limit: Int): RollPageResult {
        val version = storeVersion(context)
        val position = positionOf(after, version)
        val assets = mutableListOf<RollAssetRecord>()
        var more = false
        var keysetId = position.id
        var newest = position.modified
        val resolver = context.contentResolver
        resolver.query(
            FILES,
            PROJECTION,
            "$TYPED AND ${MediaStore.Files.FileColumns._ID} > ?",
            arrayOf(position.id.toString()),
            "${MediaStore.Files.FileColumns._ID} ASC",
        ).requireStoreRead().use { cursor ->
            while (cursor.moveToNext()) {
                if (assets.size == limit) {
                    more = true
                    break
                }
                keysetId = cursor.getLong(0)
                newest = maxOf(newest, cursor.getLong(5))
                assets += assetOf(context, cursor, cursorOf(version, keysetId, newest, 0L), changed = false)
            }
        }
        if (!more && assets.size < limit) {
            resolver.query(
                FILES,
                PROJECTION,
                "$TYPED AND ${MediaStore.Files.FileColumns._ID} <= ? AND " +
                    "(${MediaStore.MediaColumns.DATE_MODIFIED} > ? OR " +
                    "(${MediaStore.MediaColumns.DATE_MODIFIED} = ? AND ${MediaStore.Files.FileColumns._ID} > ?))",
                arrayOf(keysetId.toString(), newest.toString(), newest.toString(), position.modifiedId.toString()),
                "${MediaStore.MediaColumns.DATE_MODIFIED} ASC, ${MediaStore.Files.FileColumns._ID} ASC",
            ).requireStoreRead().use { cursor ->
                while (cursor.moveToNext()) {
                    if (assets.size == limit) {
                        more = true
                        break
                    }
                    val mark = cursorOf(version, keysetId, cursor.getLong(5), cursor.getLong(0))
                    assets += assetOf(context, cursor, mark, changed = true)
                }
            }
        }
        return RollPageResult(
            assets = assets,
            nextCursor = assets.lastOrNull()?.after ?: cursorOf(version, keysetId, newest, position.modifiedId),
            exhausted = !more,
        )
    }

    /** Re-reads metadata for deferred assets without changing the MediaStore scan cursor. */
    fun assetsForRefs(context: Context, refs: List<String>): List<RollAssetRecord> {
        val resolver = context.contentResolver
        return refs.mapNotNull { ref ->
            val key = LibraryRefs.row(ref) ?: return@mapNotNull null
            val assetUri = ContentUris.withAppendedId(FILES, key.id)
            resolver.query(
                assetUri,
                PROJECTION,
                "${MediaStore.Files.FileColumns._ID} = ? AND $TYPED",
                arrayOf(key.id.toString()),
                null,
            ).requireStoreRead().use { cursor ->
                if (cursor.moveToFirst()) assetOf(context, cursor, after = "", changed = true) else null
            }
        }
    }

    private fun assetOf(context: Context, cursor: Cursor, after: String, changed: Boolean): RollAssetRecord {
        val id = cursor.getLong(0)
        val video = cursor.getInt(1) == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
        val taken = cursor.getLong(3).takeIf { it > 0L } ?: (cursor.getLong(4) * 1_000L)
        val ref = LibraryRefs.of(video, id)
        val exif = if (video) null else exifMetadata(context, id)
        return RollAssetRecord(
            after = after,
            video = video,
            byteSize = cursor.getLong(2).coerceAtLeast(0L),
            title = if (cursor.isNull(9)) "" else cursor.getString(9).orEmpty(),
            capturedAt = Instant.ofEpochMilli(taken).toString(),
            offsetMinutes = exif?.offsetMinutes ?: 0,
            captureGroup = if (changed) ref else "",
            changedInPlace = changed,
            ref = ref,
            width = cursor.getInt(6).coerceAtLeast(0),
            height = cursor.getInt(7).coerceAtLeast(0),
            durationSeconds = if (video) cursor.getLong(8).coerceAtLeast(0L) / 1_000.0 else 0.0,
            latitude = exif?.latitude,
            longitude = exif?.longitude,
        )
    }

    private data class ExifFacts(val latitude: Double?, val longitude: Double?, val offsetMinutes: Int)

    /** Location and offset are read from one original stream per image row. */
    private fun exifMetadata(context: Context, id: Long): ExifFacts? {
        val uri = ContentUris.withAppendedId(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, id)
        return try {
            val original = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && keepsLocation(context)) {
                MediaStore.setRequireOriginal(uri)
            } else {
                uri
            }
            context.contentResolver.openInputStream(original)?.use { stream ->
                val exif = android.media.ExifInterface(stream)
                val found = FloatArray(2)
                val hasLocation = keepsLocation(context) && exif.getLatLong(found)
                ExifFacts(
                    latitude = if (hasLocation) found[0].toDouble() else null,
                    longitude = if (hasLocation) found[1].toDouble() else null,
                    offsetMinutes = offsetMinutes(exif.getAttribute(android.media.ExifInterface.TAG_OFFSET_TIME_ORIGINAL)),
                )
            }
        } catch (_: SecurityException) {
            null
        } catch (_: UnsupportedOperationException) {
            null
        } catch (_: IOException) {
            null
        }
    }

    internal fun offsetMinutes(tag: String?): Int {
        val text = tag?.trim { it.isWhitespace() || it == '\u0000' }?.takeIf { it.isNotEmpty() } ?: return 0
        if (text == "Z" || text == "z") return 0
        val sign = when (text[0]) {
            '+' -> 1
            '-' -> -1
            else -> return 0
        }
        val digits = text.substring(1)
        val (hours, minutes) = when {
            digits.length == 5 && digits[2] == ':' -> digits.substring(0, 2) to digits.substring(3)
            digits.length == 4 -> digits.substring(0, 2) to digits.substring(2)
            digits.length == 2 -> digits to "00"
            else -> return 0
        }
        if (!(hours + minutes).all { it in '0'..'9' }) return 0
        if (minutes.toInt() > 59) return 0
        val total = sign * (hours.toInt() * 60 + minutes.toInt())
        return if (total in -1080..1080) total else 0
    }

    suspend fun stage(context: Context, core: CentraidCore, ask: LibraryStage, ownerVaultId: String = ""): LibraryStageOutcome {
        val prior = if (ask.changed_in_place) priorOf(core, ask.ref) else null
        val uri = uriOf(ask.ref) ?: return LibraryStageOutcome(ready = false, gone = true)
        val resolver = context.contentResolver
        val type = ask.media_type.ifEmpty { resolver.getType(uri) ?: OCTET_STREAM }
        val readable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && keepsLocation(context)) {
            MediaStore.setRequireOriginal(uri)
        } else {
            uri
        }
        val descriptor = try {
            resolver.openFileDescriptor(readable, "r")
        } catch (_: SecurityException) {
            null
        } catch (_: UnsupportedOperationException) {
            null
        } catch (_: FileNotFoundException) {
            null
        } catch (_: IOException) {
            null
        } ?: return LibraryStageOutcome(ready = false, gone = true)
        val size = if (ask.byte_size > 0) ask.byte_size else descriptor.statSize.coerceAtLeast(0L)
        val outcome = try {
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { input ->
                Stage.stage(core, type, size, osLibrary = true, osRef = ask.ref, ownerVaultId = ownerVaultId, read = Stage.slices(input))
            }
        } catch (_: IOException) {
            Stage.Outcome.Refused("")
        }
        return when (outcome) {
            is Stage.Outcome.Refused -> LibraryStageOutcome(ready = false, sentence = outcome.sentence)
            is Stage.Outcome.Staged -> LibraryStageOutcome(
                ready = true,
                mediaType = type,
                contentHash = outcome.handle.content_hash,
                byteSize = outcome.handle.byte_size,
                alreadyHeld = outcome.handle.already_held,
                derivativesHeld = outcome.handle.derivatives_held,
                priorAssetId = prior?.first.orEmpty(),
                priorContentHash = prior?.second.orEmpty(),
            )
        }
    }

    /** Hash the current OS-library bytes in Rust without registering or importing the item. */
    suspend fun hashOnly(
        context: Context,
        core: CentraidCore,
        ref: String,
        expectedSize: Long,
    ): LibraryHashOutcome {
        if (ref.isBlank() || expectedSize <= 0L) return LibraryHashOutcome(ready = false)
        val uri = uriOf(ref) ?: return LibraryHashOutcome(ready = false)
        val resolver = context.contentResolver
        val type = try {
            resolver.getType(uri) ?: OCTET_STREAM
        } catch (_: SecurityException) {
            return LibraryHashOutcome(ready = false)
        }
        val descriptor = try {
            resolver.openFileDescriptor(uri, "r")
        } catch (_: SecurityException) {
            null
        } catch (_: UnsupportedOperationException) {
            null
        } catch (_: FileNotFoundException) {
            null
        } catch (_: IOException) {
            null
        } ?: return LibraryHashOutcome(ready = false)
        return try {
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { input ->
                when (
                    val result = Stage.stage(
                        core,
                        type,
                        expectedSize,
                        hashOnly = true,
                        read = Stage.slices(input),
                    )
                ) {
                    is Stage.Outcome.Refused -> LibraryHashOutcome(ready = false)
                    is Stage.Outcome.Staged -> LibraryHashOutcome(
                        ready = true,
                        contentHash = result.handle.content_hash,
                        byteSize = result.handle.byte_size,
                    )
                }
            }
        } catch (_: IOException) {
            LibraryHashOutcome(ready = false)
        }
    }

    private suspend fun priorOf(core: CentraidCore, ref: String): Pair<String, String>? {
        val answer = core.call(Envelope(request = Request(library_assets = LibraryAssetsRequest(os_ref = listOf(ref)))))
        val items = (answer as? CoreOutcome.Answered)?.value?.response?.library_assets?.items ?: return null
        val found = items.firstOrNull { it.os_ref == ref } ?: return null
        return found.asset_id to Stage.hex(found.content_hash)
    }

    suspend fun derivatives(context: Context, core: CentraidCore, ask: LibraryDerivatives): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return false
        val uri = uriOf(ask.ref) ?: return false
        return derivatives(
            tiers = ask.tiers,
            render = { tier -> TIER_EDGES[tier]?.let { edge -> render(context, uri, edge) } },
            stage = { tier, jpeg ->
                Stage.stage(core, JPEG, jpeg.size.toLong(), forHash = ask.for_hash, tier = tier, read = Stage.slices(jpeg.inputStream()))
            },
        )
    }

    internal suspend fun derivatives(
        tiers: List<String>,
        render: (String) -> ByteArray?,
        stage: suspend (String, ByteArray) -> Stage.Outcome,
    ): Boolean {
        for (tier in tiers) {
            if (tier !in TIER_EDGES) return false
            val jpeg = render(tier) ?: return false
            if (jpeg.size > MAX_DERIVATIVE_BYTES) return false
            if (stage(tier, jpeg) !is Stage.Outcome.Staged) return false
        }
        return true
    }

    private fun render(context: Context, uri: Uri, edge: Int): ByteArray? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return null
        val drawn = try {
            context.contentResolver.loadThumbnail(uri, android.util.Size(edge, edge), null)
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        } ?: return null
        return encodeThumbnail(drawn, edge)
    }

    internal fun encodeThumbnail(drawn: Bitmap, edge: Int): ByteArray? {
        require(edge > 0)
        val longest = maxOf(drawn.width, drawn.height)
        val fitted = try {
            if (longest <= edge) drawn else {
                val scale = edge.toDouble() / longest
                Bitmap.createScaledBitmap(
                    drawn,
                    (drawn.width * scale).toInt().coerceAtLeast(1),
                    (drawn.height * scale).toInt().coerceAtLeast(1),
                    true,
                )
            }
        } catch (failure: Throwable) {
            drawn.recycle()
            throw failure
        }
        return try {
            ByteArrayOutputStream().also { output ->
                check(fitted.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, output)) { "thumbnail encode failed" }
            }.toByteArray()
        } finally {
            fitted.recycle()
            if (fitted !== drawn) drawn.recycle()
        }
    }

    fun uriOf(ref: String): Uri? {
        val row = LibraryRefs.row(ref) ?: return null
        val base = if (row.video) MediaStore.Video.Media.EXTERNAL_CONTENT_URI else MediaStore.Images.Media.EXTERNAL_CONTENT_URI
        return ContentUris.withAppendedId(base, row.id)
    }

    private fun keepsLocation(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.ACCESS_MEDIA_LOCATION) == PackageManager.PERMISSION_GRANTED

    private fun storeVersion(context: Context): String =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) MediaStore.getVersion(context) else ""

    private fun cursorOf(version: String, id: Long, modified: Long, modifiedId: Long): String =
        "$VERSIONED|$version|$id|$modified|$modifiedId"

    private class Position(val id: Long, val modified: Long, val modifiedId: Long)

    private fun positionOf(cursor: String, version: String): Position {
        val parts = cursor.takeIf { it.startsWith("$VERSIONED|") }?.split('|') ?: return Position(0L, 0L, 0L)
        if (parts.size < 3 || parts[1] != version) return Position(0L, 0L, 0L)
        return Position(
            id = parts[2].toLongOrNull() ?: 0L,
            modified = parts.getOrNull(3)?.toLongOrNull() ?: 0L,
            modifiedId = parts.getOrNull(4)?.toLongOrNull() ?: 0L,
        )
    }

    private val FILES: Uri get() = MediaStore.Files.getContentUri("external")
    private val PROJECTION = arrayOf(
        MediaStore.Files.FileColumns._ID,
        MediaStore.Files.FileColumns.MEDIA_TYPE,
        MediaStore.MediaColumns.SIZE,
        "datetaken",
        MediaStore.MediaColumns.DATE_ADDED,
        MediaStore.MediaColumns.DATE_MODIFIED,
        MediaStore.MediaColumns.WIDTH,
        MediaStore.MediaColumns.HEIGHT,
        "duration",
        MediaStore.MediaColumns.DISPLAY_NAME,
    )
    private val TYPED = "${MediaStore.Files.FileColumns.MEDIA_TYPE} IN " +
        "(${MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE}, ${MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO})"
    private const val VERSIONED = "v"
    private const val OCTET_STREAM = "application/octet-stream"
    private const val JPEG = "image/jpeg"
    private const val JPEG_QUALITY = 80
    internal const val MAX_DERIVATIVE_BYTES = 32 * 1024 * 1024
    private val TIER_EDGES = mapOf("thumb" to 360, "preview" to 2048)
}
