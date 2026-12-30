package org.centraid.android.session

import kotlin.math.roundToInt
import android.Manifest
import android.content.ContentResolver
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.database.Cursor
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.util.Base64
import org.json.JSONObject
import centraid.core.v1.Envelope
import centraid.core.v1.LibraryAssetsRequest
import centraid.core.v1.LibraryDerivatives
import centraid.core.v1.LibraryStage
import centraid.core.v1.Request
import centraid.core.v1.RollPage
import org.centraid.android.backup.LibraryRefs
import org.centraid.core.CentraidCore
import org.centraid.core.CoreOutcome
import java.io.ByteArrayOutputStream
import java.io.ByteArrayInputStream
import java.io.FileInputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.time.Instant
import java.time.ZoneId
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import okio.ByteString
import okio.ByteString.Companion.toByteString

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
    val mediaType: String = "",
    val versionToken: String = "",
    val starred: Boolean = false,
    val albums: List<String> = emptyList(),
    val caption: String = "",
    val burstId: String? = null,
    val exif: JSONObject? = null,
    val hasMotion: Boolean = false,
    val motionByteSize: Long = 0L,
    val motionDurationSeconds: Double = 0.0,
    val companionRef: String? = null,
    val companionMediaType: String? = null,
    val companionByteSize: Long = 0L,
    val relativePath: String = "",
    val hasOffset: Boolean = false,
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
    val yielded: Boolean = false,
    val progressedBytes: Long = 0L,
)

internal data class LibraryHashOutcome(
    val ready: Boolean,
    val contentHash: String = "",
    val byteSize: Long = 0L,
)

internal object LibraryRoll {
    fun previewsOwed(sourceKey: String, pairedRole: String, held: List<String>): Boolean =
        sourceKey.isNotEmpty() && pairedRole == "original" && !held.containsAll(listOf("thumb", "preview"))

    fun page(context: Context, ask: RollPage): RollPageResult = page(context, ask.cursor, ask.limit)

    internal data class VolumeSnapshot(val name: String, val version: String, val generation: Long)

    fun page(context: Context, after: String, limit: Int): RollPageResult {
        val volumes = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            MediaStore.getExternalVolumeNames(context).sorted().map { volume ->
                VolumeSnapshot(volume, MediaStore.getVersion(context, volume), MediaStore.getGeneration(context, volume))
            }
        } else listOf(VolumeSnapshot("external", storeVersion(context), System.currentTimeMillis() / 1_000L))
        return metadataVolumesPage(context, after, limit, volumes)
    }

    internal fun metadataVolumesPage(context: Context, after: String, limit: Int, volumes: List<VolumeSnapshot>): RollPageResult {
        if (volumes.isEmpty()) return RollPageResult(emptyList(), "", exhausted = true)
        val envelope = if (after.startsWith(VOLUME_CURSOR)) {
            JSONObject(String(Base64.decode(after.removePrefix(VOLUME_CURSOR), Base64.URL_SAFE or Base64.NO_WRAP), Charsets.UTF_8))
        } else JSONObject()
        val positions = envelope.optJSONObject("positions") ?: JSONObject()
        val ordered = volumes.sortedBy { it.name }
        val at = ordered.indexOfFirst { it.name == envelope.optString("active") }.coerceAtLeast(0)
        val volume = ordered[at]
        val page = metadataPage(context, positions.optString(volume.name), limit, volume.version, volume.generation, volume.name)
        positions.put(volume.name, page.nextCursor)
        positions.keys().asSequence().toList().filter { known -> volumes.none { it.name == known } }.forEach { positions.remove(it) }
        val finished = page.exhausted && at == ordered.lastIndex
        val active = if (page.exhausted) ordered.getOrNull(at + 1)?.name.orEmpty() else volume.name
        val next = JSONObject().put("positions", positions).put("active", active).toString()
        val cursor = VOLUME_CURSOR + Base64.encodeToString(next.toByteArray(), Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
        require(cursor.length <= 4_096)
        return page.copy(nextCursor = cursor, exhausted = finished)
    }

    internal fun metadataPage(context: Context, after: String, limit: Int, version: String, generation: Long, volume: String = "external"): RollPageResult {
        require(limit in 1..CameraRollFollowReader.PAGE_SIZE)
        val position = positionOf(after, version, generation)
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            return legacyMetadataPage(context, position, limit, version, generation, volume)
        }
        val ceiling = position.ceiling.takeIf { it > 0 } ?: generation
        val selection: String
        val args: Array<String>
        val order: String
        if (position.initial) {
            selection = "$TYPED AND ${MediaStore.Files.FileColumns._ID} > ?"
            args = arrayOf(position.id.toString())
            order = "${MediaStore.Files.FileColumns._ID} ASC"
        } else {
            selection = "$TYPED AND $MODIFIED_COLUMN <= ? AND " +
                "($MODIFIED_COLUMN > ? OR ($MODIFIED_COLUMN = ? AND ${MediaStore.Files.FileColumns._ID} > ?))"
            args = arrayOf(ceiling.toString(), position.modified.toString(), position.modified.toString(), position.id.toString())
            order = "$MODIFIED_COLUMN ASC, ${MediaStore.Files.FileColumns._ID} ASC"
        }
        val query = Bundle().apply {
            putString(ContentResolver.QUERY_ARG_SQL_SELECTION, selection)
            putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, args)
            putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, order)
            putInt(ContentResolver.QUERY_ARG_LIMIT, limit + 1)
        }
        val assets = mutableListOf<RollAssetRecord>()
        var more = false
        var next = position
        val files = MediaStore.Files.getContentUri(volume)
        val read = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            context.contentResolver.query(files, PROJECTION, query, null)
        } else context.contentResolver.query(files, PROJECTION, selection, args, order)
        read.requireStoreRead().use { cursor ->
            while (cursor.moveToNext()) {
                if (assets.size == limit) {
                    more = true
                    break
                }
                next = if (position.initial) {
                    Position(cursor.getLong(0), position.modified, initial = true, ceiling = position.ceiling)
                } else {
                    Position(cursor.getLong(0), cursor.getLong(5), initial = false, ceiling = ceiling)
                }
                assets += assetOf(context, version, cursor, cursorOf(version, next), changed = !position.initial, volume = volume)
            }
        }
        if (!more) {
            next = Position(Long.MAX_VALUE, if (position.initial) position.modified else ceiling, initial = false, ceiling = 0)
        }
        return RollPageResult(pairRawCompanions(assets), cursorOf(version, next), exhausted = !more)
    }

    private fun legacyMetadataPage(context: Context, position: Position, limit: Int, version: String, now: Long, volume: String): RollPageResult {
        val ceiling = position.ceiling.takeIf { it > 0 } ?: now
        val scanId = if (position.initial) position.id else 0
        val query = Bundle().apply {
            putString(ContentResolver.QUERY_ARG_SQL_SELECTION,
                "$TYPED AND ${MediaStore.Files.FileColumns._ID} > ? AND " +
                    "(${MediaStore.Files.FileColumns._ID} > ? OR ($MODIFIED_COLUMN >= ? AND $MODIFIED_COLUMN <= ?))")
            putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS,
                arrayOf(scanId.toString(), position.added.toString(), position.modified.toString(), ceiling.toString()))
            putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, "${MediaStore.Files.FileColumns._ID} ASC")
            putInt(ContentResolver.QUERY_ARG_LIMIT, limit + 1)
        }
        val assets = mutableListOf<RollAssetRecord>()
        var more = false
        var next = position
        val files = MediaStore.Files.getContentUri(volume)
        val read = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            context.contentResolver.query(files, PROJECTION, query, null)
        } else {
            context.contentResolver.query(files, PROJECTION,
                query.getString(ContentResolver.QUERY_ARG_SQL_SELECTION),
                query.getStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS),
                "${query.getString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER)} LIMIT ${limit + 1}")
        }
        read.requireStoreRead().use { cursor ->
            while (cursor.moveToNext()) {
                if (assets.size == limit) { more = true; break }
                next = Position(cursor.getLong(0), position.modified, true, ceiling, position.added)
                assets += assetOf(context, version, cursor, cursorOf(version, next), changed = cursor.getLong(0) <= position.added, volume = volume)
            }
        }
        if (!more) {
            next = Position(0, (ceiling - 1).coerceAtLeast(0), false, 0, maxOf(position.added, next.id))
        }
        return RollPageResult(pairRawCompanions(assets), cursorOf(version, next), exhausted = !more)
    }

    /** Re-reads metadata for deferred assets without changing the MediaStore scan cursor. */
    fun assetsForRefs(context: Context, refs: List<String>): List<RollAssetRecord> {
        val resolver = context.contentResolver
        return refs.mapNotNull { ref ->
            val key = LibraryRefs.row(ref) ?: return@mapNotNull null
            val assetUri = ContentUris.withAppendedId(MediaStore.Files.getContentUri(key.volume), key.id)
            resolver.query(
                assetUri,
                PROJECTION,
                "${MediaStore.Files.FileColumns._ID} = ? AND $TYPED",
                arrayOf(key.id.toString()),
                null,
            ).requireStoreRead().use { cursor ->
                if (cursor.moveToFirst()) {
                    val version = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && key.volume != "external") {
                        MediaStore.getVersion(context, key.volume)
                    } else storeVersion(context)
                    assetOf(context, version, cursor, after = "", changed = true, volume = key.volume)
                } else null
            }
        }
    }

    private fun assetOf(
        context: Context,
        version: String,
        cursor: Cursor,
        after: String,
        changed: Boolean,
        volume: String,
    ): RollAssetRecord {
        val id = cursor.getLong(0)
        val video = cursor.getInt(1) == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
        val taken = cursor.getLong(3).takeIf { it > 0L } ?: (cursor.getLong(4) * 1_000L)
        val ref = LibraryRefs.of(video, id, volume)
        val title = if (cursor.isNull(9)) "" else cursor.getString(9).orEmpty()
        val mediaType = cursor.getString(10).orEmpty()
        val width = cursor.getInt(6).coerceAtLeast(0)
        val height = cursor.getInt(7).coerceAtLeast(0)
        val offsetMinutes = if (taken > 0L) {
            ZoneId.systemDefault().rules.getOffset(Instant.ofEpochMilli(taken)).totalSeconds / 60
        } else 0
        val bucket = cursor.optionalString("bucket_display_name")?.trim()?.takeIf { it.isNotEmpty() }
        val orientation = cursor.optionalInt("orientation")
        val caption = cursor.optionalString("description")?.trim().orEmpty()
        val starred = (cursor.optionalInt("is_favorite") ?: 0) != 0
        val relativePath = cursor.optionalString("relative_path").orEmpty()
        val motion = if (video) null else motionOf(cursor.optionalBlob("xmp"), title, cursor.getLong(2)) {
            runCatching {
                val uri = ContentUris.withAppendedId(MediaStore.Files.getContentUri(volume), id)
                context.contentResolver.openFileDescriptor(uri, "r")?.use { file ->
                    FileInputStream(file.fileDescriptor).use { motionInChannel(it.channel) }
                }
            }.getOrNull()
        }
        val exif = JSONObject().apply {
            if (width > 0) put("ImageWidth", width)
            if (height > 0) put("ImageLength", height)
            if (orientation != null && orientation != 0) put("Orientation", orientation)
            if (taken > 0L) put("DateTimeOriginal", Instant.ofEpochMilli(taken).toString())
        }.takeIf { it.length() > 0 }
        return RollAssetRecord(
            after = after,
            video = video,
            byteSize = cursor.getLong(2).coerceAtLeast(0L),
            title = title,
            capturedAt = Instant.ofEpochMilli(taken).toString(),
            offsetMinutes = offsetMinutes,
            captureGroup = if (changed) ref else "",
            changedInPlace = changed,
            ref = ref,
            width = width,
            height = height,
            durationSeconds = if (video) cursor.getLong(8).coerceAtLeast(0L) / 1_000.0 else 0.0,
            latitude = null,
            longitude = null,
            mediaType = mediaType,
            versionToken = "$version:${cursor.getLong(5)}:${cursor.getLong(2)}",
            starred = starred,
            albums = listOfNotNull(bucket),
            caption = caption,
            burstId = extractBurstId(title),
            exif = exif,
            hasMotion = motion != null,
            motionByteSize = motion?.lengthBytes ?: 0L,
            motionDurationSeconds = motion?.durationSeconds ?: 0.0,
            relativePath = relativePath,
            hasOffset = taken > 0L,
        )
    }

    private data class ExifFacts(val latitude: Double?, val longitude: Double?, val offsetMinutes: Int?)

    internal data class MotionXmpInfo(
        val lengthBytes: Long,
        val presentationTimestampUs: Long? = null,
        val durationSeconds: Double? = null,
    )

    private fun exifMetadata(prefix: ByteArray, allowLocation: Boolean): ExifFacts? {
        if (prefix.isEmpty()) return null
        return try {
            val exif = android.media.ExifInterface(ByteArrayInputStream(prefix))
            val location = FloatArray(2)
            val located = allowLocation && exif.getLatLong(location)
            val rawOffset = exif.getAttribute(android.media.ExifInterface.TAG_OFFSET_TIME_ORIGINAL)
                ?.trim { it.isWhitespace() || it == '\u0000' }
                ?.takeIf { it.isNotEmpty() }
            ExifFacts(
                if (located) location[0].toDouble() else null,
                if (located) location[1].toDouble() else null,
                rawOffset?.let(::offsetMinutes),
            )
        } catch (_: IOException) { null }
    }

    internal fun exifJson(prefix: ByteArray, allowLocation: Boolean): JSONObject? {
        if (prefix.isEmpty()) return null
        return try {
            val exif = android.media.ExifInterface(ByteArrayInputStream(prefix))
            val obj = JSONObject()
            for (tag in EXIF_STRING_TAGS) {
                exif.getAttribute(tag)?.trim { it.isWhitespace() || it == '\u0000' }
                    ?.takeIf { it.isNotEmpty() }
                    ?.let { obj.put(tag, it) }
            }
            if (allowLocation) {
                val latLon = FloatArray(2)
                if (exif.getLatLong(latLon)) {
                    obj.put("GPSLatitude", latLon[0].toDouble())
                    obj.put("GPSLongitude", latLon[1].toDouble())
                }
            }
            obj.takeIf { it.length() > 0 }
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
        if (ask.version_token.isNotEmpty() && assetsForRefs(context, listOf(ask.ref)).singleOrNull()?.versionToken != ask.version_token) {
            return LibraryStageOutcome(ready = false)
        }
        val uri = uriOf(ask.ref) ?: return LibraryStageOutcome(ready = false, gone = true)
        val resolver = context.contentResolver
        val isMotionRole = ask.paired_role == "motion"
        val type = if (isMotionRole) "video/mp4" else ask.media_type.ifEmpty { resolver.getType(uri) ?: OCTET_STREAM }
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
        val outcome = try {
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { input ->
                val motionRange = if (isMotionRole) {
                    motionRangeInChannel(input.channel) ?: return LibraryStageOutcome(ready = false)
                } else null
                val size = motionRange?.length ?: if (ask.byte_size > 0) ask.byte_size else descriptor.statSize.coerceAtLeast(0L)
                if (motionRange != null) {
                    input.channel.position(motionRange.startOffset)
                }
                val proof = if (!isMotionRole && ask.resume_offset > 0 && ask.resume_offset <= size) {
                    resumeProof(input.channel, ask.resume_offset)
                } else null
                val prefix = if (!isMotionRole && proof == null && type.startsWith("image/")) Stage.slices(input)(64 * 1024) else ByteArray(0)
                val facts = if (!isMotionRole) exifMetadata(proof?.first?.toByteArray() ?: prefix, keepsLocation(context)) else null
                var prefixOffset = 0
                var motionRemaining = motionRange?.length ?: Long.MAX_VALUE
                val slices = Stage.slices(input)
                Stage.stage(
                    core, type, size, osLibrary = true, osRef = ask.ref, ownerVaultId = ownerVaultId,
                    sourceKey = ask.source_key, versionToken = ask.version_token, pairedRole = ask.paired_role,
                    resumeOffset = if (proof != null) ask.resume_offset else 0,
                    resumeFirst64k = proof?.first ?: ByteString.EMPTY,
                    resumeBoundary64k = proof?.second ?: ByteString.EMPTY,
                    seek = if (proof != null) { offset -> input.channel.position(offset) } else null,
                    captureOffsetMinutes = facts?.offsetMinutes,
                    captureLatitude = facts?.latitude, captureLongitude = facts?.longitude,
                    read = { max ->
                        if (prefixOffset < prefix.size) {
                            val end = minOf(prefixOffset + max, prefix.size)
                            prefix.copyOfRange(prefixOffset, end).also { prefixOffset = end }
                        } else if (motionRemaining <= 0L) {
                            ByteArray(0)
                        } else {
                            val askMax = minOf(max.toLong(), motionRemaining).toInt()
                            slices(askMax).also { bytes ->
                                if (motionRange != null) motionRemaining -= bytes.size
                                if (bytes.isEmpty() && ask.version_token.isNotEmpty() &&
                                    assetsForRefs(context, listOf(ask.ref)).singleOrNull()?.versionToken != ask.version_token
                                ) throw IOException("The library item changed while it was read")
                            }
                        }
                    },
                )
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

    suspend fun retainedStage(
        context: Context,
        core: CentraidCore,
        ask: LibraryStage,
        ownerVaultId: String,
        expectedHash: String,
        cursors: LibraryCursors,
    ): LibraryStageOutcome {
        val step = cursors.advance(ask.stream_lane,
            LibraryCursors.key(ownerVaultId, ask.source_key, ask.ref, ask.version_token, ask.paired_role, expectedHash),
            ask.quantum_bytes,
        ) {
            retainedCursor(context, core, ask, ownerVaultId)
        }
        return when (step) {
            is StageCursor.Step.Paused -> LibraryStageOutcome(ready = false, yielded = true, progressedBytes = step.bytes)
            is StageCursor.Step.Refused -> LibraryStageOutcome(ready = false, sentence = step.sentence)
            is StageCursor.Step.Finished -> LibraryStageOutcome(
                ready = true, mediaType = ask.media_type, contentHash = step.handle.content_hash,
                byteSize = step.handle.byte_size, alreadyHeld = step.handle.already_held,
                derivativesHeld = step.handle.derivatives_held, progressedBytes = step.bytes,
            )
        }
    }

    private suspend fun retainedCursor(
        context: Context,
        core: CentraidCore,
        ask: LibraryStage,
        ownerVaultId: String,
    ): StageCursor? {
        fun current() = ask.version_token.isEmpty() || assetsForRefs(context, listOf(ask.ref)).singleOrNull()?.versionToken == ask.version_token
        val uri = uriOf(ask.ref) ?: return null
        val resolver = context.contentResolver
        val isMotionRole = ask.paired_role == "motion"
        val type = if (isMotionRole) "video/mp4" else ask.media_type.ifEmpty { resolver.getType(uri) ?: OCTET_STREAM }
        val readable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && keepsLocation(context)) MediaStore.setRequireOriginal(uri) else uri
        val descriptor = try { resolver.openFileDescriptor(readable, "r") } catch (_: Exception) { null } ?: return null
        val input = ParcelFileDescriptor.AutoCloseInputStream(descriptor)
        try {
            val motionRange = if (isMotionRole) {
                motionRangeInChannel(input.channel) ?: run {
                    input.close()
                    return null
                }
            } else null
            val size = motionRange?.length ?: if (ask.byte_size > 0) ask.byte_size else descriptor.statSize.coerceAtLeast(0L)
            if (motionRange != null) {
                input.channel.position(motionRange.startOffset)
            }
            val proof = if (!isMotionRole && ask.resume_offset > 0 && ask.resume_offset <= size) resumeProof(input.channel, ask.resume_offset) else null
            var prefix = if (!isMotionRole && proof == null && type.startsWith("image/")) Stage.slices(input)(64 * 1024) else ByteArray(0)
            val facts = if (!isMotionRole) exifMetadata(proof?.first?.toByteArray() ?: prefix, keepsLocation(context)) else null
            var prefixOffset = 0
            var motionRemaining = motionRange?.length ?: Long.MAX_VALUE
            return StageCursor.open(
                send = { request -> core.call(Envelope(request = Request(stage = request.copy(owner_vault_id = ownerVaultId)))) },
                begin = centraid.core.v1.StageBegin(
                    media_type = type, byte_size = size, source = centraid.core.v1.StageSource.STAGE_SOURCE_OS_LIBRARY,
                    os_ref = ask.ref, source_key = ask.source_key, version_token = ask.version_token, paired_role = ask.paired_role,
                    quantum_bytes = ask.quantum_bytes, stream_lane = ask.stream_lane,
                    resume_offset = if (proof != null) ask.resume_offset else 0,
                    resume_prefix = proof?.first ?: ByteString.EMPTY, resume_boundary = proof?.second ?: ByteString.EMPTY,
                    capture_offset_min = facts?.offsetMinutes, capture_latitude = facts?.latitude, capture_longitude = facts?.longitude,
                ),
                ownerVaultId = ownerVaultId,
                sendFrame = { frame -> core.call(frame) },
                read = { buffer, offset, max ->
                    val held = minOf(prefix.size - prefixOffset, max)
                    if (held > 0) {
                        prefix.copyInto(buffer, offset, prefixOffset, prefixOffset + held)
                        prefixOffset += held
                        if (prefixOffset == prefix.size) {
                            prefix = ByteArray(0)
                            prefixOffset = 0
                        }
                    }
                    val askMax = minOf((max - held).toLong(), motionRemaining).toInt()
                    if (askMax <= 0) {
                        held
                    } else {
                        val count = Stage.readInto(input, buffer, offset + held, askMax)
                        if (motionRange != null) motionRemaining -= count
                        held + count
                    }
                },
                closeSource = { input.close() }, current = ::current,
                seek = if (proof != null) { offset -> input.channel.position(offset) } else null,
                yieldStage = { stagingId -> Stage.pause(core, ownerVaultId, stagingId) },
            )
        } catch (failure: Exception) {
            input.close()
            if (failure is kotlinx.coroutines.CancellationException) throw failure
            return null
        }
    }

    internal fun resumeProof(channel: FileChannel, offset: Long): Pair<ByteString, ByteString>? {
        if (offset < 4L * 1024 * 1024 || offset % (4L * 1024 * 1024) != 0L) return null
        fun readAt(at: Long): ByteString? {
            val buffer = ByteBuffer.allocate(64 * 1024)
            var position = at
            while (buffer.hasRemaining()) {
                val count = channel.read(buffer, position)
                if (count <= 0) return null
                position += count
            }
            return buffer.array().toByteString()
        }
        return try {
            val first = readAt(0) ?: return null
            val boundary = readAt(offset - 64 * 1024) ?: return null
            first to boundary
        } catch (_: IOException) {
            null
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

    suspend fun derivatives(
        context: Context,
        core: CentraidCore,
        ask: LibraryDerivatives,
        ownerVaultId: String = "",
        version: String = "",
    ): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return false
        val uri = uriOf(ask.ref) ?: return false
        fun current() = version.isEmpty() || assetsForRefs(context, listOf(ask.ref)).singleOrNull()?.versionToken == version
        val unchanged by lazy(LazyThreadSafetyMode.NONE) { current() }
        return derivatives(
            tiers = ask.tiers,
            render = tierRenderer(ask.tiers) { edge -> draw(context, uri, edge) },
            stage = { tier, jpeg ->
                if (!unchanged) return@derivatives Stage.Outcome.Refused("")
                Stage.stage(core, JPEG, jpeg.size.toLong(), ownerVaultId = ownerVaultId, forHash = ask.for_hash, tier = tier, read = Stage.slices(jpeg.inputStream()))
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

    /**
     * Each asked tier's JPEG, the original decoded once: the thumbnail is scaled from the preview,
     * unless the preview cannot be drawn or is smaller than a thumbnail.
     */
    internal fun tierRenderer(tiers: List<String>, draw: (edge: Int) -> Bitmap?): (String) -> ByteArray? {
        val made by lazy {
            val thumb = TIER_EDGES.getValue("thumb")
            val jpegs = mutableMapOf<String, ByteArray?>()
            if ("thumb" in tiers && "preview" in tiers) {
                val large = TIER_EDGES.getValue("preview")
                val preview = draw(large)
                if (preview != null && maxOf(preview.width, preview.height) >= thumb) {
                    val small = fit(preview, thumb, Double::roundToInt)
                    jpegs["thumb"] = jpeg(small)
                    if (small !== preview) small.recycle()
                } else {
                    jpegs["thumb"] = draw(thumb)?.let { encodeThumbnail(it, thumb) }
                }
                jpegs["preview"] = preview?.let { encodeThumbnail(it, large) }
            } else {
                for (tier in tiers) {
                    val edge = TIER_EDGES[tier] ?: continue
                    jpegs[tier] = draw(edge)?.let { encodeThumbnail(it, edge) }
                }
            }
            jpegs
        }
        return { made[it] }
    }

    private fun draw(context: Context, uri: Uri, edge: Int): Bitmap? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return null
        return try {
            context.contentResolver.loadThumbnail(uri, android.util.Size(edge, edge), null)
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        }
    }

    private fun fit(drawn: Bitmap, edge: Int, pixels: (Double) -> Int = Double::toInt): Bitmap {
        val longest = maxOf(drawn.width, drawn.height)
        if (longest <= edge) return drawn
        val scale = edge.toDouble() / longest
        return Bitmap.createScaledBitmap(
            drawn,
            pixels(drawn.width * scale).coerceAtLeast(1),
            pixels(drawn.height * scale).coerceAtLeast(1),
            true,
        )
    }

    private fun jpeg(bitmap: Bitmap): ByteArray = ByteArrayOutputStream().also { output ->
        check(bitmap.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, output)) { "thumbnail encode failed" }
    }.toByteArray()

    internal fun encodeThumbnail(drawn: Bitmap, edge: Int): ByteArray? {
        require(edge > 0)
        val fitted = try {
            fit(drawn, edge)
        } catch (failure: Throwable) {
            drawn.recycle()
            throw failure
        }
        return try {
            jpeg(fitted)
        } finally {
            fitted.recycle()
            if (fitted !== drawn) drawn.recycle()
        }
    }

    fun uriOf(ref: String): Uri? {
        val row = LibraryRefs.row(ref) ?: return null
        val base = if (row.video) MediaStore.Video.Media.getContentUri(row.volume) else MediaStore.Images.Media.getContentUri(row.volume)
        return ContentUris.withAppendedId(base, row.id)
    }

    private fun keepsLocation(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.ACCESS_MEDIA_LOCATION) == PackageManager.PERMISSION_GRANTED

    private fun storeVersion(context: Context): String =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) MediaStore.getVersion(context) else ""

    private fun cursorOf(version: String, position: Position): String =
        "$VERSIONED|$version|${if (position.initial) 0 else 1}|${position.id}|${position.modified}|${position.ceiling}|${position.added}"

    private data class Position(val id: Long, val modified: Long, val initial: Boolean, val ceiling: Long, val added: Long = 0)

    private fun positionOf(cursor: String, version: String, current: Long): Position {
        val parts = cursor.split('|')
        if (parts.size != 7 || parts[0] != VERSIONED || parts[1] != version) {
            return Position(0, current, initial = true, ceiling = current)
        }
        val id = parts[3].toLongOrNull() ?: error("invalid camera roll row cursor")
        val modified = parts[4].toLongOrNull() ?: error("invalid camera roll generation cursor")
        val ceiling = parts[5].toLongOrNull() ?: error("invalid camera roll generation boundary")
        val added = parts[6].toLongOrNull() ?: error("invalid camera roll insertion cursor")
        require(id >= 0 && modified >= 0 && ceiling >= 0 && added >= 0)
        return Position(id, modified, parts[2] == "0", ceiling, added)
    }

    internal data class MotionRange(val startOffset: Long, val length: Long)

    internal fun motionOf(xmp: ByteArray?, title: String, size: Long, inFile: () -> MotionXmpInfo?): MotionXmpInfo? = when {
        xmp != null -> parseMotionXmp(xmp)
        isMotionFilename(title) -> inFile()
        else -> null
    }?.takeIf { it.lengthBytes < size }

    internal fun motionRangeInChannel(channel: FileChannel): MotionRange? =
        motionInChannel(channel)?.let { MotionRange(channel.size() - it.lengthBytes, it.lengthBytes) }

    private fun motionInChannel(channel: FileChannel): MotionXmpInfo? {
        val totalSize = runCatching { channel.size() }.getOrNull()?.takeIf { it > 0L } ?: return null
        val savedPosition = runCatching { channel.position() }.getOrDefault(0L)
        return try {
            val headerLen = minOf(256 * 1024L, totalSize).toInt()
            val buf = ByteBuffer.allocate(headerLen)
            var pos = 0L
            while (buf.hasRemaining()) {
                val n = channel.read(buf, pos)
                if (n <= 0) break
                pos += n
            }
            parseMotionXmp(buf.array().copyOf(pos.toInt()))?.takeIf { it.lengthBytes < totalSize }
        } finally {
            runCatching { channel.position(savedPosition) }
        }
    }

    internal fun parseMotionXmp(xmpBytes: ByteArray): MotionXmpInfo? {
        if (xmpBytes.isEmpty()) return null
        val text = String(xmpBytes, Charsets.UTF_8)
        val isMotionPhoto = MOTION_PHOTO_FLAG_REGEX.containsMatchIn(text)
        val isMicroVideo = MICRO_VIDEO_FLAG_REGEX.containsMatchIn(text)
        if (!isMotionPhoto && !isMicroVideo) return null
        val length = ITEM_MOTION_LENGTH_REGEX.find(text)?.groupValues?.getOrNull(1)?.toLongOrNull()
            ?: ITEM_MOTION_LENGTH_ALT_REGEX.find(text)?.groupValues?.getOrNull(1)?.toLongOrNull()
            ?: MICRO_VIDEO_OFFSET_REGEX.find(text)?.groupValues?.getOrNull(1)?.toLongOrNull()
            ?: return null
        if (length <= 0L) return null
        val ptsUs = PRESENTATION_TS_REGEX.find(text)?.groupValues?.getOrNull(1)?.toLongOrNull()
        val durationS = MOTION_DURATION_REGEX.find(text)?.groupValues?.getOrNull(1)?.toDoubleOrNull()
        return MotionXmpInfo(length, ptsUs, durationS)
    }

    internal fun extractBurstId(displayName: String): String? {
        val name = displayName.trim()
        if (name.isEmpty()) return null
        val match = BURST_NAME_REGEX.find(name) ?: return null
        return match.groupValues[1].trim('.', '_', '-').takeIf { it.isNotEmpty() }
    }

    private fun isMotionFilename(displayName: String): Boolean {
        val upper = displayName.uppercase()
        return upper.startsWith("MVIMG_") || upper.contains(".MP.")
    }

    internal fun pairRawCompanions(assets: List<RollAssetRecord>): List<RollAssetRecord> {
        if (assets.size < 2) return assets
        fun stemOf(asset: RollAssetRecord): String {
            val dot = asset.title.lastIndexOf('.')
            val stem = if (dot > 0) asset.title.substring(0, dot) else asset.title
            val folder = asset.relativePath.ifBlank { asset.albums.firstOrNull().orEmpty() }
            return "${folder.lowercase()}/${stem.lowercase()}"
        }
        fun isRaw(asset: RollAssetRecord): Boolean {
            if (asset.video) return false
            val lower = asset.title.lowercase()
            val mime = asset.mediaType.lowercase()
            return mime == "image/x-adobe-dng" || RAW_EXTENSIONS.any { lower.endsWith(it) }
        }
        fun isRaster(asset: RollAssetRecord): Boolean = !asset.video && !isRaw(asset)
        val rawByStem = linkedMapOf<String, RollAssetRecord>()
        for (asset in assets) {
            if (isRaw(asset)) {
                rawByStem.putIfAbsent(stemOf(asset), asset)
            }
        }
        if (rawByStem.isEmpty()) return assets
        val pairedRawRefs = mutableSetOf<String>()
        val updated = assets.map { asset ->
            if (!isRaster(asset)) {
                asset
            } else {
                val raw = rawByStem[stemOf(asset)]
                if (raw == null) asset else {
                    pairedRawRefs += raw.ref
                    val companionType = raw.mediaType.ifBlank { "image/x-adobe-dng" }
                    asset.copy(
                        companionRef = raw.ref,
                        companionMediaType = companionType,
                        companionByteSize = raw.byteSize,
                    )
                }
            }
        }
        return updated.filter { it.ref !in pairedRawRefs }
    }

    private fun Cursor.optionalString(column: String): String? {
        val idx = getColumnIndex(column)
        return if (idx >= 0 && !isNull(idx)) getString(idx) else null
    }

    private fun Cursor.optionalInt(column: String): Int? {
        val idx = getColumnIndex(column)
        return if (idx >= 0 && !isNull(idx)) getInt(idx) else null
    }

    private fun Cursor.optionalBlob(column: String): ByteArray? {
        val idx = getColumnIndex(column)
        return if (idx >= 0 && !isNull(idx)) getBlob(idx) else null
    }

    private val MODIFIED_COLUMN: String get() =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) MediaStore.MediaColumns.GENERATION_MODIFIED
        else MediaStore.MediaColumns.DATE_MODIFIED

    private const val VOLUME_CURSOR = "volumes4:"
    private val PROJECTION get() = buildList {
        add(MediaStore.Files.FileColumns._ID)
        add(MediaStore.Files.FileColumns.MEDIA_TYPE)
        add(MediaStore.MediaColumns.SIZE)
        add("datetaken")
        add(MediaStore.MediaColumns.DATE_ADDED)
        add(MODIFIED_COLUMN)
        add(MediaStore.MediaColumns.WIDTH)
        add(MediaStore.MediaColumns.HEIGHT)
        add("duration")
        add(MediaStore.MediaColumns.DISPLAY_NAME)
        add(MediaStore.MediaColumns.MIME_TYPE)
        add("bucket_display_name")
        add("orientation")
        // The provider rejects the whole query on a column it does not expose.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) add("description")
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            add(MediaStore.MediaColumns.IS_FAVORITE)
            add(MediaStore.MediaColumns.XMP)
            add(MediaStore.MediaColumns.RELATIVE_PATH)
        }
    }.toTypedArray()
    private val EXIF_STRING_TAGS = listOf(
        android.media.ExifInterface.TAG_MAKE,
        android.media.ExifInterface.TAG_MODEL,
        android.media.ExifInterface.TAG_SOFTWARE,
        android.media.ExifInterface.TAG_F_NUMBER,
        android.media.ExifInterface.TAG_EXPOSURE_TIME,
        android.media.ExifInterface.TAG_ISO_SPEED_RATINGS,
        android.media.ExifInterface.TAG_FOCAL_LENGTH,
        android.media.ExifInterface.TAG_FOCAL_LENGTH_IN_35MM_FILM,
        android.media.ExifInterface.TAG_FLASH,
        android.media.ExifInterface.TAG_WHITE_BALANCE,
        android.media.ExifInterface.TAG_ORIENTATION,
        android.media.ExifInterface.TAG_DATETIME_ORIGINAL,
        android.media.ExifInterface.TAG_OFFSET_TIME_ORIGINAL,
        android.media.ExifInterface.TAG_COLOR_SPACE,
        android.media.ExifInterface.TAG_IMAGE_WIDTH,
        android.media.ExifInterface.TAG_IMAGE_LENGTH,
        "LensMake",
        "LensModel",
    )
    private val MOTION_PHOTO_FLAG_REGEX = Regex("""Camera:MotionPhoto\s*=\s*["']1["']""")
    private val MICRO_VIDEO_FLAG_REGEX = Regex("""GCamera:MicroVideo\s*=\s*["']1["']""")
    private val ITEM_MOTION_LENGTH_REGEX = Regex("""Item:Semantic\s*=\s*["']MotionPhoto["'][^>]*Item:Length\s*=\s*["'](\d+)["']""")
    private val ITEM_MOTION_LENGTH_ALT_REGEX = Regex("""Item:Length\s*=\s*["'](\d+)["'][^>]*Item:Semantic\s*=\s*["']MotionPhoto["']""")
    private val MICRO_VIDEO_OFFSET_REGEX = Regex("""GCamera:MicroVideoOffset\s*=\s*["'](\d+)["']""")
    private val PRESENTATION_TS_REGEX = Regex("""(?:Camera:MotionPhoto|GCamera:MicroVideo)PresentationTimestampUs\s*=\s*["'](-?\d+)["']""")
    private val MOTION_DURATION_REGEX = Regex("""MotionDurationSeconds\s*=\s*["']([0-9]+(?:\.[0-9]+)?)["']""")
    private val BURST_NAME_REGEX = Regex("""^(.+?)[._]BURST[-_]?[A-Za-z0-9-]+""", RegexOption.IGNORE_CASE)
    private val RAW_EXTENSIONS = setOf(".dng", ".cr2", ".cr3", ".nef", ".arw", ".orf", ".rw2", ".raf")
    private val TYPED = "${MediaStore.Files.FileColumns.MEDIA_TYPE} IN " +
        "(${MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE}, ${MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO})"
    private const val VERSIONED = "g4"
    private const val OCTET_STREAM = "application/octet-stream"
    private const val JPEG = "image/jpeg"
    private const val JPEG_QUALITY = 80
    internal const val MAX_DERIVATIVE_BYTES = 32 * 1024 * 1024
    private val TIER_EDGES = mapOf("thumb" to 360, "preview" to 2048)
}
