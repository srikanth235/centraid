package dev.centraid.android.session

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
import dev.centraid.android.backup.LibraryRefs
import dev.centraid.core.CentraidCore
import dev.centraid.core.CoreOutcome
import java.io.ByteArrayOutputStream
import java.io.ByteArrayInputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.time.Instant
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
                assets += assetOf(version, cursor, cursorOf(version, next), changed = !position.initial, volume = volume)
            }
        }
        if (!more) {
            next = Position(Long.MAX_VALUE, if (position.initial) position.modified else ceiling, initial = false, ceiling = 0)
        }
        return RollPageResult(assets, cursorOf(version, next), exhausted = !more)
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
                assets += assetOf(version, cursor, cursorOf(version, next), changed = cursor.getLong(0) <= position.added, volume = volume)
            }
        }
        if (!more) {
            next = Position(0, (ceiling - 1).coerceAtLeast(0), false, 0, maxOf(position.added, next.id))
        }
        return RollPageResult(assets, cursorOf(version, next), exhausted = !more)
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
                    assetOf(version, cursor, after = "", changed = true, volume = key.volume)
                } else null
            }
        }
    }

    private fun assetOf(version: String, cursor: Cursor, after: String, changed: Boolean, volume: String): RollAssetRecord {
        val id = cursor.getLong(0)
        val video = cursor.getInt(1) == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
        val taken = cursor.getLong(3).takeIf { it > 0L } ?: (cursor.getLong(4) * 1_000L)
        val ref = LibraryRefs.of(video, id, volume)
        return RollAssetRecord(
            after = after,
            video = video,
            byteSize = cursor.getLong(2).coerceAtLeast(0L),
            title = if (cursor.isNull(9)) "" else cursor.getString(9).orEmpty(),
            capturedAt = Instant.ofEpochMilli(taken).toString(),
            offsetMinutes = 0,
            captureGroup = if (changed) ref else "",
            changedInPlace = changed,
            ref = ref,
            width = cursor.getInt(6).coerceAtLeast(0),
            height = cursor.getInt(7).coerceAtLeast(0),
            durationSeconds = if (video) cursor.getLong(8).coerceAtLeast(0L) / 1_000.0 else 0.0,
            latitude = null,
            longitude = null,
            mediaType = cursor.getString(10).orEmpty(),
            versionToken = "$version:${cursor.getLong(5)}:${cursor.getLong(2)}",
        )
    }

    private data class ExifFacts(val latitude: Double?, val longitude: Double?, val offsetMinutes: Int?)

    private fun exifMetadata(prefix: ByteArray, allowLocation: Boolean): ExifFacts? {
        if (prefix.isEmpty()) return null
        return try {
            val exif = android.media.ExifInterface(ByteArrayInputStream(prefix))
            val location = FloatArray(2)
            val located = allowLocation && exif.getLatLong(location)
            ExifFacts(
                if (located) location[0].toDouble() else null,
                if (located) location[1].toDouble() else null,
                exif.getAttribute(android.media.ExifInterface.TAG_OFFSET_TIME_ORIGINAL)?.let(::offsetMinutes),
            )
        } catch (_: IOException) { null }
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
                val proof = if (ask.resume_offset > 0 && ask.resume_offset <= size) {
                    resumeProof(input.channel, ask.resume_offset)
                } else null
                val prefix = if (proof == null && type.startsWith("image/")) Stage.slices(input)(64 * 1024) else ByteArray(0)
                val facts = exifMetadata(proof?.first?.toByteArray() ?: prefix, keepsLocation(context))
                var prefixOffset = 0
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
                        } else {
                            slices(max).also { bytes ->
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
        if (!current()) return null
        val uri = uriOf(ask.ref) ?: return null
        val resolver = context.contentResolver
        val type = ask.media_type.ifEmpty { resolver.getType(uri) ?: OCTET_STREAM }
        val readable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && keepsLocation(context)) MediaStore.setRequireOriginal(uri) else uri
        val descriptor = try { resolver.openFileDescriptor(readable, "r") } catch (_: Exception) { null } ?: return null
        val input = ParcelFileDescriptor.AutoCloseInputStream(descriptor)
        try {
            val size = if (ask.byte_size > 0) ask.byte_size else descriptor.statSize.coerceAtLeast(0L)
            val proof = if (ask.resume_offset > 0 && ask.resume_offset <= size) resumeProof(input.channel, ask.resume_offset) else null
            var prefix = if (proof == null && type.startsWith("image/")) Stage.slices(input)(64 * 1024) else ByteArray(0)
            val facts = exifMetadata(proof?.first?.toByteArray() ?: prefix, keepsLocation(context))
            var prefixOffset = 0
            val slices = Stage.slices(input)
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
                read = { max ->
                    if (prefixOffset < prefix.size) {
                        val end = minOf(prefixOffset + max, prefix.size)
                        val bytes = prefix.copyOfRange(prefixOffset, end)
                        prefixOffset = end
                        if (prefixOffset == prefix.size) prefix = ByteArray(0)
                        bytes
                    } else slices(max)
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
        if (!current()) return false
        return derivatives(
            tiers = ask.tiers,
            render = { tier -> TIER_EDGES[tier]?.let { edge -> render(context, uri, edge) } },
            stage = { tier, jpeg ->
                if (!current()) return@derivatives Stage.Outcome.Refused("")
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

    private val MODIFIED_COLUMN: String get() =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) MediaStore.MediaColumns.GENERATION_MODIFIED
        else MediaStore.MediaColumns.DATE_MODIFIED

    private const val VOLUME_CURSOR = "volumes4:"
    private val PROJECTION get() = arrayOf(
        MediaStore.Files.FileColumns._ID,
        MediaStore.Files.FileColumns.MEDIA_TYPE,
        MediaStore.MediaColumns.SIZE,
        "datetaken",
        MediaStore.MediaColumns.DATE_ADDED,
        MODIFIED_COLUMN,
        MediaStore.MediaColumns.WIDTH,
        MediaStore.MediaColumns.HEIGHT,
        "duration",
        MediaStore.MediaColumns.DISPLAY_NAME,
        MediaStore.MediaColumns.MIME_TYPE,
    )
    private val TYPED = "${MediaStore.Files.FileColumns.MEDIA_TYPE} IN " +
        "(${MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE}, ${MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO})"
    private const val VERSIONED = "g4"
    private const val OCTET_STREAM = "application/octet-stream"
    private const val JPEG = "image/jpeg"
    private const val JPEG_QUALITY = 80
    internal const val MAX_DERIVATIVE_BYTES = 32 * 1024 * 1024
    private val TIER_EDGES = mapOf("thumb" to 360, "preview" to 2048)
}
