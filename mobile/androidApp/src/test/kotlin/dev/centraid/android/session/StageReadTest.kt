package dev.centraid.android.session

import java.io.IOException
import java.io.InputStream
import java.util.concurrent.CountDownLatch
import centraid.core.v1.Envelope
import centraid.core.v1.Response
import centraid.core.v1.StageAborted
import centraid.core.v1.StageBegun
import centraid.core.v1.StageRequest
import centraid.core.v1.StageResponse
import centraid.core.v1.StageHandle
import centraid.core.v1.StageSource
import dev.centraid.core.CoreFailure
import dev.centraid.core.CoreOutcome
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class StageReadTest {
    @Test
    fun cancellingABlockedSliceClosesTheOriginalStream() = runTest {
        val input = ClosingReadStream()
        val read = async { Stage.slices(input)(64) }
        input.readStarted.await()

        read.cancelAndJoin()

        assertTrue(input.closed)
    }

    @Test
    fun cancellingAStageWhileItsFirstSliceIsBlockedClosesTheSourceAndAbortsTheSession() = runTest {
        val input = ClosingReadStream()
        val requests = mutableListOf<StageRequest>()
        val stage = async {
            Stage.stage(
                sendStage = { request ->
                    requests += request
                    when {
                        request.begin != null -> answered(StageResponse(begun = StageBegun(staging_id = STAGE_ID, chunk_bytes = 64)))
                        request.abort != null -> answered(StageResponse(aborted = StageAborted()))
                        else -> error("the cancelled stage should not send a chunk or end")
                    }
                },
                mediaType = "image/jpeg",
                byteSize = 10,
                read = Stage.slices(input),
            )
        }
        input.readStarted.await()

        stage.cancelAndJoin()

        assertTrue(input.closed)
        assertEquals(listOf("begin", "abort"), requests.map(::requestKind))
    }

    @Test
    fun anUnacknowledgedOrMalformedEndStillAbortsItsOpenSession() = runTest {
        val unacknowledged = stageWithEndAnswer(CoreOutcome.Failed(CoreFailure.Closed))
        val malformed = stageWithEndAnswer(answered(StageResponse()))

        assertTrue(unacknowledged.first is Stage.Outcome.Refused)
        assertEquals(listOf("begin", "end", "abort"), unacknowledged.second)
        assertTrue(malformed.first is Stage.Outcome.Refused)
        assertEquals(listOf("begin", "end", "abort"), malformed.second)
    }

    @Test
    fun anIncompleteArchiveDescriptorNeverFallsThroughToAnOwnedStage() = runTest {
        val requests = mutableListOf<StageRequest>()

        val outcome = Stage.stage(
            sendStage = { request ->
                requests += request
                answered(StageResponse())
            },
            mediaType = "image/jpeg",
            byteSize = 10,
            archivePhotoId = "photo-fixture",
            archiveHash = "a".repeat(64),
            read = { ByteArray(0) },
        )

        assertTrue(outcome is Stage.Outcome.Refused)
        assertTrue(requests.isEmpty())
    }

    @Test
    fun hashOnlyStageStreamsToRustWithoutAnOsLibraryReference() = runTest {
        val requests = mutableListOf<StageRequest>()
        val hash = "42".repeat(32)
        var sent = false
        val result = Stage.stage(
            sendStage = { request ->
                requests += request
                when {
                    request.begin != null -> {
                        assertEquals(StageSource.STAGE_SOURCE_HASH_ONLY, request.begin!!.source)
                        assertEquals("", request.begin!!.os_ref)
                        answered(StageResponse(begun = StageBegun(staging_id = STAGE_ID, chunk_bytes = 64)))
                    }
                    request.chunk != null -> answered(StageResponse(chunked = centraid.core.v1.StageChunked()))
                    request.end != null -> answered(
                        StageResponse(handle = StageHandle(content_hash = hash, byte_size = 3)),
                    )
                    else -> error("hash-only stream should begin, chunk, and end")
                }
            },
            mediaType = "image/jpeg",
            byteSize = 3,
            hashOnly = true,
            read = {
                if (sent) ByteArray(0) else {
                    sent = true
                    byteArrayOf(1, 2, 3)
                }
            },
        )

        assertTrue(result is Stage.Outcome.Staged)
        assertEquals(hash, (result as Stage.Outcome.Staged).handle.content_hash)
        assertEquals(listOf("begin", "chunk", "end"), requests.map(::requestKind))
    }

    @Test
    fun candidateIdentityAndBoundedOriginalBytesCrossTheStageDoorOnce() = runTest {
        val size = 9 * 1024 * 1024 + 17
        var supplied = 0
        var received = 0
        var chunks = 0
        val outcome = Stage.stage(
            sendStage = { request ->
                when {
                    request.begin != null -> {
                        val begin = requireNotNull(request.begin)
                        assertEquals("candidate-1", begin.source_key)
                        assertEquals("generation-12", begin.version_token)
                        assertEquals("motion", begin.paired_role)
                        assertEquals(StageSource.STAGE_SOURCE_OS_LIBRARY, begin.source)
                        answered(StageResponse(begun = StageBegun(staging_id = STAGE_ID, chunk_bytes = 512 * 1024)))
                    }
                    request.chunk != null -> {
                        val chunk = requireNotNull(request.chunk)
                        assertEquals(chunks.toLong(), chunk.seq)
                        assertTrue(chunk.payload.size <= StageCursor.SLICE_BYTES)
                        received += chunk.payload.size
                        chunks += 1
                        answered(StageResponse(chunked = centraid.core.v1.StageChunked()))
                    }
                    request.end != null -> answered(StageResponse(handle = StageHandle(content_hash = "ab".repeat(32), byte_size = size.toLong())))
                    else -> error("unexpected abort")
                }
            },
            mediaType = "video/quicktime", byteSize = size.toLong(), osLibrary = true,
            osRef = "capture::motion", sourceKey = "candidate-1", versionToken = "generation-12", pairedRole = "motion",
            read = { max ->
                val next = minOf(max, size - supplied)
                supplied += next
                ByteArray(next)
            },
        )
        assertTrue(outcome is Stage.Outcome.Staged)
        assertEquals(size, supplied)
        assertEquals(size, received)
        assertEquals(19, chunks)
    }

    @Test
    fun seekableResumeUsesOnlyTheOffsetTheCoreAcceptedAndRestartsChunkSequence() = runTest {
        val requested = 4L * 1024 * 1024
        for (accepted in listOf(requested, 0L)) {
            val size = requested + 3
            var position = 0L
            var transferred = 0L
            var sequence = 0L
            val seeks = mutableListOf<Long>()
            val outcome = Stage.stage(
                sendStage = { request ->
                    when {
                        request.begin != null -> {
                            assertEquals(requested, request.begin!!.resume_offset)
                            answered(StageResponse(begun = StageBegun(staging_id = STAGE_ID, chunk_bytes = 512 * 1024, resume_offset = accepted)))
                        }
                        request.chunk != null -> {
                            assertEquals(sequence++, request.chunk!!.seq)
                            transferred += request.chunk!!.payload.size
                            answered(StageResponse(chunked = centraid.core.v1.StageChunked()))
                        }
                        request.end != null -> answered(StageResponse(handle = StageHandle(content_hash = "ab".repeat(32), byte_size = size)))
                        else -> error("unexpected abort")
                    }
                },
                mediaType = "image/jpeg", byteSize = size, osLibrary = true,
                resumeOffset = requested,
                seek = { offset -> seeks += offset; position = offset },
                read = { max ->
                    val count = minOf(max.toLong(), size - position).toInt()
                    position += count
                    ByteArray(count)
                },
            )
            assertTrue(outcome is Stage.Outcome.Staged)
            assertEquals(listOf(accepted), seeks)
            assertEquals(size - accepted, transferred)
            assertEquals(size, position)
        }
    }

    private suspend fun stageWithEndAnswer(
        endAnswer: CoreOutcome<Envelope>,
    ): Pair<Stage.Outcome, List<String>> {
        val requests = mutableListOf<StageRequest>()

        val outcome = Stage.stage(
            sendStage = { request ->
                requests += request
                when {
                    request.begin != null -> answered(StageResponse(begun = StageBegun(staging_id = STAGE_ID, chunk_bytes = 64)))
                    request.end != null -> endAnswer
                    request.abort != null -> answered(StageResponse(aborted = StageAborted()))
                    else -> error("the empty stream should send only begin, end, and abort")
                }
            },
            mediaType = "image/jpeg",
            byteSize = 0,
            read = { ByteArray(0) },
        )

        return outcome to requests.map(::requestKind)
    }

    private fun answered(stage: StageResponse): CoreOutcome<Envelope> =
        CoreOutcome.Answered(Envelope(response = Response(stage = stage)))

    private fun requestKind(request: StageRequest): String = when {
        request.begin != null -> "begin"
        request.chunk != null -> "chunk"
        request.end != null -> "end"
        request.abort != null -> "abort"
        else -> "empty"
    }

    private class ClosingReadStream : InputStream() {
        val readStarted = CompletableDeferred<Unit>()
        private val releaseRead = CountDownLatch(1)

        @Volatile var closed = false
            private set

        override fun read(): Int {
            readStarted.complete(Unit)
            releaseRead.await()
            throw IOException("closed during read")
        }

        override fun close() {
            closed = true
            releaseRead.countDown()
        }
    }

    private companion object {
        const val STAGE_ID = "stage-fixture"
    }
}
