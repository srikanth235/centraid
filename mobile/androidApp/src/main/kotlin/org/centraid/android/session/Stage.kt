package org.centraid.android.session

import centraid.core.v1.Envelope
import centraid.core.v1.ErrorCode
import centraid.core.v1.Request
import centraid.core.v1.StageAbort
import centraid.core.v1.StageBegin
import centraid.core.v1.StageChunk
import centraid.core.v1.StageEnd
import centraid.core.v1.StageFailure
import centraid.core.v1.StageHandle
import centraid.core.v1.StageRequest
import centraid.core.v1.StageSource
import org.centraid.core.CentraidCore
import org.centraid.core.CoreFailure
import org.centraid.core.CoreOutcome
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import okio.ByteString
import okio.ByteString.Companion.decodeHex
import okio.ByteString.Companion.toByteString

internal object Stage {
    /** A finished stage, or the core's own sentence for why not (empty when it gave none). */
    sealed interface Outcome {
        data class Staged(val handle: StageHandle) : Outcome

        data class Refused(val sentence: String, val full: Boolean = false) : Outcome
    }

    /**
     * Stream into [core]. [read] answers the next slice of at most `max` bytes, empty at the end:
     * a callback, so a 900 MB video never exists in memory at once.
     */
    suspend fun stage(
        core: CentraidCore,
        mediaType: String,
        byteSize: Long,
        osLibrary: Boolean = false,
        osRef: String = "",
        sourceKey: String = "",
        versionToken: String = "",
        pairedRole: String = "",
        resumeOffset: Long = 0,
        resumeFirst64k: ByteString = ByteString.EMPTY,
        resumeBoundary64k: ByteString = ByteString.EMPTY,
        seek: ((Long) -> Unit)? = null,
        captureOffsetMinutes: Int? = null,
        captureLatitude: Double? = null,
        captureLongitude: Double? = null,
        ownerVaultId: String = "",
        hashOnly: Boolean = false,
        forHash: String = "",
        tier: String = "",
        archiveJobId: String = "",
        archivePhotoId: String = "",
        archiveHash: String = "",
        heldHash: String = "",
        read: suspend (max: Int) -> ByteArray,
    ): Outcome = stage(
        sendStage = { request -> core.send(request.copy(owner_vault_id = ownerVaultId)) },
        mediaType = mediaType,
        byteSize = byteSize,
        osLibrary = osLibrary,
        osRef = osRef,
        sourceKey = sourceKey,
        versionToken = versionToken,
        pairedRole = pairedRole,
        resumeOffset = resumeOffset,
        resumeFirst64k = resumeFirst64k,
        resumeBoundary64k = resumeBoundary64k,
        seek = seek,
        captureOffsetMinutes = captureOffsetMinutes,
        captureLatitude = captureLatitude,
        captureLongitude = captureLongitude,
        hashOnly = hashOnly,
        forHash = forHash,
        tier = tier,
        archiveJobId = archiveJobId,
        archivePhotoId = archivePhotoId,
        archiveHash = archiveHash,
        heldHash = heldHash,
        read = read,
    )

    /** Inject the stage door for deterministic protocol and cancellation tests. */
    internal suspend fun stage(
        sendStage: suspend (StageRequest) -> CoreOutcome<Envelope>,
        mediaType: String,
        byteSize: Long,
        osLibrary: Boolean = false,
        osRef: String = "",
        sourceKey: String = "",
        versionToken: String = "",
        pairedRole: String = "",
        resumeOffset: Long = 0,
        resumeFirst64k: ByteString = ByteString.EMPTY,
        resumeBoundary64k: ByteString = ByteString.EMPTY,
        seek: ((Long) -> Unit)? = null,
        captureOffsetMinutes: Int? = null,
        captureLatitude: Double? = null,
        captureLongitude: Double? = null,
        hashOnly: Boolean = false,
        forHash: String = "",
        tier: String = "",
        archiveJobId: String = "",
        archivePhotoId: String = "",
        archiveHash: String = "",
        heldHash: String = "",
        read: suspend (max: Int) -> ByteArray,
    ): Outcome {
        val archive = archiveJobId.isNotEmpty()
        val archiveMetadataPresent = archiveJobId.isNotEmpty() || archivePhotoId.isNotEmpty() || archiveHash.isNotEmpty()
        if (archiveMetadataPresent &&
            (archiveJobId.isBlank() || archivePhotoId.isBlank() || raw(archiveHash).size != 32)
        ) {
            return Outcome.Refused("")
        }
        val begin = StageBegin(
            media_type = mediaType,
            byte_size = byteSize.coerceAtLeast(0L),
            source = when {
                archive -> StageSource.STAGE_SOURCE_EXPORT_ARCHIVE
                hashOnly -> StageSource.STAGE_SOURCE_HASH_ONLY
                osLibrary -> StageSource.STAGE_SOURCE_OS_LIBRARY
                else -> StageSource.STAGE_SOURCE_OWNED
            },
            os_ref = osRef,
            source_key = sourceKey,
            version_token = versionToken,
            paired_role = pairedRole,
            resume_offset = resumeOffset,
            resume_prefix = resumeFirst64k,
            resume_boundary = resumeBoundary64k,
            capture_offset_min = captureOffsetMinutes,
            capture_latitude = captureLatitude,
            capture_longitude = captureLongitude,
            for_hash = raw(forHash),
            tier = tier,
            export_job_id = archiveJobId,
            export_photo_id = archivePhotoId,
            export_hash = raw(archiveHash),
            held_hash = raw(heldHash),
        )
        val begun = when (val answer = sendStage(StageRequest(begin = begin))) {
            is CoreOutcome.Failed -> return Outcome.Refused(answer.failure.sentence, answer.failure.diskFull())
            is CoreOutcome.Answered -> {
                val held = answer.value.response?.stage?.handle
                if (held != null && raw(heldHash).size == 32) return Outcome.Staged(held)
                answer.value.response?.stage?.begun
            }
        } ?: return Outcome.Refused("")
        val chunkBytes = begun.chunk_bytes.toInt().coerceIn(1, StageCursor.SLICE_BYTES)
        var finished = false
        try {
            require(begun.resume_offset >= 0 && begun.resume_offset <= byteSize)
            if (begun.resume_offset > 0 && seek == null) return Outcome.Refused("")
            seek?.invoke(begun.resume_offset)
            var seq = 0L
            while (true) {
                val slice = read(chunkBytes)
                currentCoroutineContext().ensureActive()
                if (slice.isEmpty()) break
                val chunk = StageChunk(staging_id = begun.staging_id, seq = seq, payload = slice.toByteString())
                when (val answer = sendStage(StageRequest(chunk = chunk))) {
                    is CoreOutcome.Failed -> return Outcome.Refused(answer.failure.sentence, answer.failure.diskFull())
                    is CoreOutcome.Answered -> Unit
                }
                seq += 1
            }
            currentCoroutineContext().ensureActive()
            val handle = when (val answer = sendStage(StageRequest(end = StageEnd(staging_id = begun.staging_id)))) {
                is CoreOutcome.Failed -> return Outcome.Refused(answer.failure.sentence, answer.failure.diskFull())
                is CoreOutcome.Answered -> answer.value.response?.stage?.handle
            } ?: return Outcome.Refused("")
            currentCoroutineContext().ensureActive()
            // Treat a missing/failed end response as not closed: abort is idempotent on the core,
            // and also covers a request interrupted before its end reached Rust.
            finished = true
            return Outcome.Staged(handle)
        } finally {
            // A read that threw, a cancelled coroutine or a refused chunk leaves the session open on the
            // core's side: drop it (the core forgives an id it already closed). `end` closes its own.
            if (!finished) {
                withContext(NonCancellable) {
                    sendStage(StageRequest(abort = StageAbort(staging_id = begun.staging_id)))
                }
            }
        }
    }

    suspend fun pause(core: CentraidCore, ownerVaultId: String, stagingId: String): Boolean =
        pause({ request -> core.send(request.copy(owner_vault_id = ownerVaultId)) }, stagingId)

    internal suspend fun pause(sendStage: suspend (StageRequest) -> CoreOutcome<Envelope>, stagingId: String): Boolean =
        when (val answer = sendStage(StageRequest(pause = centraid.core.v1.StagePause(staging_id = stagingId)))) {
            is CoreOutcome.Answered -> answer.value.response?.stage?.chunked != null
            is CoreOutcome.Failed -> false
        }

    suspend fun failed(
        core: CentraidCore,
        ownerVaultId: String,
        sourceKey: String,
        versionToken: String,
        pairedRole: String,
        contentHash: String,
    ) {
        if (sourceKey.isEmpty() && raw(contentHash).size != 32) return
        core.send(StageRequest(owner_vault_id = ownerVaultId, failure = StageFailure(
            source_key = sourceKey, version_token = versionToken, paired_role = pairedRole,
            reason = StageFailure.Reason.REASON_UNAVAILABLE,
            content_hash = raw(contentHash),
        )))
    }

    /** Read a stream to its end in slices: `read` may short-read without being at the end. */
    fun slices(input: java.io.InputStream): suspend (Int) -> ByteArray = { max -> readSlice(input, max) }

    private suspend fun readSlice(input: java.io.InputStream, max: Int): ByteArray {
        val buffer = ByteArray(max.coerceAtLeast(1))
        val filled = readInto(input, buffer, 0, buffer.size)
        return if (filled == buffer.size) buffer else buffer.copyOf(filled)
    }

    /** Run one bounded blocking read off-thread, closing its source if the stage is cancelled. */
    suspend fun readInto(input: java.io.InputStream, buffer: ByteArray, offset: Int, max: Int): Int =
        suspendCancellableCoroutine { continuation ->
            val worker = CoroutineScope(continuation.context + Dispatchers.IO).launch {
                try {
                    var filled = 0
                    while (filled < max) {
                        val count = input.read(buffer, offset + filled, max - filled)
                        if (count < 0) break
                        if (count == 0) {
                            val next = input.read()
                            if (next < 0) break
                            buffer[offset + filled++] = next.toByte()
                        } else {
                            filled += count
                        }
                    }
                    continuation.resumeWith(Result.success(filled))
                } catch (failure: Throwable) {
                    continuation.resumeWith(Result.failure(failure))
                }
            }
            continuation.invokeOnCancellation {
                runCatching { input.close() }
                worker.cancel()
            }
        }

    /** 64 hex characters as the 32 raw bytes the wire carries; empty for anything else. */
    fun raw(hex: String): ByteString =
        if (hex.length == 64 && hex.all { it in "0123456789abcdefABCDEF" }) hex.lowercase().decodeHex() else ByteString.EMPTY

    /** 32 raw bytes as lowercase hex; empty for anything else. */
    fun hex(raw: ByteString): String = if (raw.size == 32) raw.hex() else ""

    private suspend fun CentraidCore.send(request: StageRequest) = call(Envelope(request = Request(stage = request)))
}

/** The core refused because the phone is full (`ERROR_CODE_DISK_FULL`): a fact the shell passes on, worded by Rust. */
private fun CoreFailure.diskFull(): Boolean = (this as? CoreFailure.Refused)?.code == ErrorCode.ERROR_CODE_DISK_FULL.value
