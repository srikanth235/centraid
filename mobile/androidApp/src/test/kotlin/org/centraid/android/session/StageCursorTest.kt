package org.centraid.android.session

import centraid.core.v1.Envelope
import centraid.core.v1.Response
import centraid.core.v1.StageAborted
import centraid.core.v1.StageBegin
import centraid.core.v1.StageBegun
import centraid.core.v1.StageChunked
import centraid.core.v1.StageHandle
import centraid.core.v1.StageRequest
import centraid.core.v1.StageResponse
import org.centraid.core.CoreOutcome
import kotlinx.coroutines.test.runTest
import java.io.InputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class StageCursorTest {
    @Test
    fun anInvalidLaneOrQuantumDoesNotOpenOrReadTheProvider() = runTest {
        val cursors = LibraryCursors()
        val source = Source("invalid", MIB)
        for ((lane, quantum) in listOf(-1 to 4 * MIB, 3 to 4 * MIB, 1 to 0L, 1 to (4 * MIB - 1))) {
            val step = cursors.advance(lane, LibraryCursors.Key("vault", source.id, "v1", "original"), quantum) {
                source.open()
            }
            assertTrue(step is StageCursor.Step.Refused)
        }
        assertEquals(0, source.opens)
        assertEquals(0L, source.bytesRead)
    }

    @Test
    fun priorityLaneZeroPausesAndResumesTheSameReaderAtFourMiB() = runTest {
        val cursors = LibraryCursors()
        val source = Source("priority-document", 5 * MIB)
        val key = LibraryCursors.Key("vault", source.id, "v1", "original")
        assertEquals(StageCursor.Step.Paused(4 * MIB), cursors.advance(0, key, 4 * MIB) { source.open() })
        assertEquals(4 * MIB, source.bytesRead)
        assertEquals(0, source.ends)
        assertTrue(cursors.advance(0, key, 4 * MIB) { source.open() } is StageCursor.Step.Finished)
        assertEquals(1, source.opens)
        assertEquals(source.size, source.bytesRead)
        assertEquals(1, source.ends)
        assertEquals(0, source.aborts)
        assertEquals(0, cursors.retainedCount)
    }

    @Test
    fun rustCancelledSessionsAreProbedAndReleasedBeforeCapacityAdmission() = runTest {
        for (cancelled in listOf(setOf(0), setOf(0, 1, 2))) {
            val cursors = LibraryCursors()
            val sources = (0..2).map { Source("prior-$it", 12 * MIB) }
            for (source in sources) {
                cursors.advance(1, LibraryCursors.Key("vault", source.id, "v1", "original"), 4 * MIB) { source.open() }
            }
            val beforeProbes = sources.sumOf { it.pauses }
            cancelled.forEach { sources[it].sidValid = false }
            val replacement = Source("new-after-cancel", MIB)
            val result = cursors.advance(0, LibraryCursors.Key("vault", replacement.id, "v1", "original"), 4 * MIB) {
                replacement.open()
            }
            assertTrue(result is StageCursor.Step.Finished)
            assertEquals(1, replacement.opens)
            assertEquals(MIB, replacement.bytesRead)
            assertEquals(3, sources.sumOf { it.pauses } - beforeProbes)
            sources.forEachIndexed { index, source ->
                assertEquals(1, source.opens)
                assertEquals(4 * MIB, source.bytesRead)
                assertEquals(if (index in cancelled) 1 else 0, source.aborts)
                assertEquals(if (index in cancelled) 1 else 0, source.closes)
            }
            assertEquals(3 - cancelled.size, cursors.retainedCount)
            cursors.close()
        }
    }

    @Test
    fun twoReadersPauseAtTheirQuantaAndResumeTheSameStageWithOneFileRead() = runTest {
        val cursors = LibraryCursors()
        val newest = Source("new", 68 * MIB + 17, unknownSize = true)
        val oldest = Source("old", 20 * MIB + 3)
        suspend fun advance(lane: Int, source: Source, quantum: Long): StageCursor.Step = cursors.advance(
            lane, LibraryCursors.Key("vault", source.id, "v1", "original"), quantum,
        ) { source.open() }

        assertEquals(StageCursor.Step.Paused(64 * MIB), advance(1, newest, 64 * MIB))
        assertEquals(64 * MIB, newest.bytesRead)
        assertEquals(0, newest.ends)
        assertEquals(StageCursor.Step.Paused(16 * MIB), advance(2, oldest, 16 * MIB))
        assertEquals(2, cursors.retainedCount)
        assertEquals(16 * MIB, oldest.bytesRead)
        assertTrue(advance(1, newest, 64 * MIB) is StageCursor.Step.Finished)
        assertEquals(1, cursors.retainedCount)
        assertTrue(advance(2, oldest, 16 * MIB) is StageCursor.Step.Finished)
        assertEquals(0, cursors.retainedCount)

        for (source in listOf(newest, oldest)) {
            assertEquals(1, source.opens)
            assertEquals(source.size, source.bytesRead)
            assertEquals(1, source.ends)
            assertEquals(0, source.aborts)
            assertEquals(1, source.closes)
            assertTrue(source.maxRead <= StageCursor.SLICE_BYTES)
        }
        assertEquals(listOf(64 * MIB), newest.yields)
        assertEquals(listOf(16 * MIB), oldest.yields)
    }

    @Test
    fun closingPausedReadersAbortsThemWithoutReopeningOrReadingTheirSuffix() = runTest {
        val cursors = LibraryCursors()
        val source = Source("paused", 20 * MIB)
        val step = cursors.advance(1, LibraryCursors.Key("vault", source.id, "v1", "original"), 4 * MIB) {
            source.open()
        }
        assertTrue(step is StageCursor.Step.Paused)
        cursors.close()
        assertEquals(4 * MIB, source.bytesRead)
        assertEquals(1, source.opens)
        assertEquals(1, source.aborts)
        assertEquals(1, source.closes)
        assertEquals(0, source.ends)
        assertEquals(0, cursors.retainedCount)
    }

    @Test
    fun aNewSmallPhotoFinishesBeforeTheVideoResumesInTheOldestLane() = runTest {
        val cursors = LibraryCursors()
        val video = Source("video", 20 * MIB)
        val photo = Source("new-photo", MIB)
        val videoKey = LibraryCursors.Key("vault", video.id, "v1", "original")
        assertTrue(cursors.advance(1, videoKey, 4 * MIB) { video.open() } is StageCursor.Step.Paused)
        assertTrue(cursors.advance(1, LibraryCursors.Key("vault", photo.id, "v1", "original"), 4 * MIB) {
            photo.open()
        } is StageCursor.Step.Finished)
        assertEquals(4 * MIB, video.bytesRead)
        assertEquals(MIB, photo.bytesRead)
        assertTrue(cursors.advance(2, videoKey, 64 * MIB) { video.open() } is StageCursor.Step.Finished)
        assertEquals(1, video.opens)
        assertEquals(video.size, video.bytesRead)
        assertEquals(0, video.aborts)
        assertEquals(0, cursors.retainedCount)
    }

    @Test
    fun aThirdSmallReaderPreemptsTwoPausedVideosAndNoFourthReaderIsOpened() = runTest {
        val cursors = LibraryCursors()
        val first = Source("first", 12 * MIB)
        val second = Source("second", 12 * MIB)
        val small = Source("small", MIB, unknownSize = true)
        val transient = Source("transient", 5 * MIB, unknownSize = true)
        val fourth = Source("fourth", MIB)
        var peak = 0
        listOf(first, second, small, transient).forEach { source ->
            source.onRead = { peak = maxOf(peak, cursors.retainedCount) }
        }
        suspend fun advance(source: Source, lane: Int): StageCursor.Step = cursors.advance(
            lane, LibraryCursors.Key("vault", source.id, "v1", "original"), 4 * MIB,
        ) { source.open() }
        assertTrue(advance(first, 1) is StageCursor.Step.Paused)
        assertTrue(advance(second, 2) is StageCursor.Step.Paused)
        assertTrue(advance(small, 1) is StageCursor.Step.Finished)
        assertEquals(4 * MIB, first.bytesRead)
        assertEquals(4 * MIB, second.bytesRead)
        assertEquals(MIB, small.bytesRead)
        assertEquals(1, small.opens)
        assertEquals(2, cursors.retainedCount)

        assertTrue(advance(transient, 1) is StageCursor.Step.Paused)
        assertEquals(3, cursors.retainedCount)
        assertTrue(advance(fourth, 1) is StageCursor.Step.Refused)
        assertEquals(0, fourth.opens)
        assertTrue(advance(transient, 1) is StageCursor.Step.Finished)
        assertEquals(1, transient.opens)
        assertEquals(transient.size, transient.bytesRead)
        assertEquals(3, peak)
        cursors.close()
    }

    @Test
    fun aChangedGenerationClosesTheOldStageBeforeOpeningTheReplacement() = runTest {
        val cursors = LibraryCursors()
        val original = Source("asset", 20 * MIB)
        val motion = Source("motion", 20 * MIB)
        val replacement = Source("asset-v2", MIB)
        cursors.advance(1, LibraryCursors.Key("vault", "asset", "v1", "original"), 4 * MIB) { original.open() }
        cursors.advance(2, LibraryCursors.Key("vault", "asset", "v1", "motion"), 4 * MIB) { motion.open() }
        assertTrue(cursors.advance(1, LibraryCursors.Key("vault", "asset", "v2", "original"), 4 * MIB) {
            replacement.open()
        } is StageCursor.Step.Finished)
        assertEquals(4 * MIB, original.bytesRead)
        assertEquals(1, original.aborts)
        assertEquals(1, original.closes)
        assertEquals(4 * MIB, motion.bytesRead)
        assertEquals(1, motion.aborts)
        assertEquals(1, motion.closes)
        assertEquals(MIB, replacement.bytesRead)
        assertEquals(1, replacement.opens)
    }

    @Test
    fun aProviderFailureClosesEveryPairedRoleWithoutClosingAnotherSource() = runTest {
        val cursors = LibraryCursors()
        val still = Source("still", 12 * MIB)
        val motion = Source("motion", 12 * MIB)
        val other = Source("other", 12 * MIB)
        val stillKey = LibraryCursors.Key("vault", "capture", "v1", "original")
        val motionKey = LibraryCursors.Key("vault", "capture", "v1", "motion")
        val otherKey = LibraryCursors.Key("vault", "other", "v1", "original")
        cursors.advance(1, stillKey, 4 * MIB) { still.open() }
        cursors.advance(2, motionKey, 4 * MIB) { motion.open() }
        cursors.advance(1, otherKey, 4 * MIB) { other.open() }
        cursors.invalidate(stillKey, allRoles = true)
        assertEquals(1, still.aborts)
        assertEquals(1, motion.aborts)
        assertEquals(0, other.aborts)
        assertEquals(1, cursors.retainedCount)
        assertTrue(cursors.advance(2, otherKey, 64 * MIB) { other.open() } is StageCursor.Step.Finished)
        assertEquals(1, other.opens)
        assertEquals(other.size, other.bytesRead)
    }

    @Test
    fun aKnownHashFailureDoesNotCloseAnotherHashAtTheSameLocator() = runTest {
        val cursors = LibraryCursors()
        val first = Source("known-a", 12 * MIB)
        val second = Source("known-b", 12 * MIB)
        val firstKey = LibraryCursors.key("vault", "", "same-ref", "", "", "ab".repeat(32))
        val secondKey = LibraryCursors.key("vault", "", "same-ref", "", "", "cd".repeat(32))
        cursors.advance(1, firstKey, 4 * MIB) { first.open() }
        cursors.advance(2, secondKey, 4 * MIB) { second.open() }
        assertEquals(2, cursors.retainedCount)
        cursors.invalidate(firstKey, allRoles = false)
        assertEquals(1, first.aborts)
        assertEquals(0, second.aborts)
        assertEquals(1, cursors.retainedCount)
        assertTrue(cursors.advance(1, secondKey, 64 * MIB) { second.open() } is StageCursor.Step.Finished)
        assertEquals(1, second.opens)
        assertEquals(second.size, second.bytesRead)
    }

    @Test
    fun theThreeReaderLimitIsSharedAcrossOwnersWithoutAbortingAnotherOwnersReaders() = runTest {
        val cursors = LibraryCursors()
        val sources = listOf(Source("shared", 12 * MIB), Source("two", 12 * MIB), Source("three", 12 * MIB))
        for (source in sources) {
            cursors.advance(1, LibraryCursors.Key("owner-a", source.id, "v1", "original"), 4 * MIB) { source.open() }
        }
        val otherOwner = Source("owner-b", MIB)
        val rejected = cursors.advance(2, LibraryCursors.Key("owner-b", "shared", "v2", "original"), 4 * MIB) {
            otherOwner.open()
        }
        assertTrue(rejected is StageCursor.Step.Refused)
        assertEquals(0, otherOwner.opens)
        assertEquals(3, cursors.retainedCount)
        for (source in sources) {
            assertEquals(0, source.aborts)
            assertEquals(4 * MIB, source.bytesRead)
        }
        cursors.close()
    }

    private class Source(val id: String, val size: Long, private val unknownSize: Boolean = false) {
        var opens = 0
        var bytesRead = 0L
        var maxRead = 0
        var closes = 0
        var ends = 0
        var aborts = 0
        var onRead: () -> Unit = {}
        var sidValid = true
        var pauses = 0
        val yields = mutableListOf<Long>()
        private var sequence = 0L
        private val input = object : InputStream() {
            override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
                onRead()
                maxRead = maxOf(maxRead, length)
                val count = minOf(length.toLong(), size - bytesRead).toInt()
                if (count == 0) return -1
                buffer.fill(37, offset, offset + count)
                bytesRead += count
                return count
            }

            override fun read(): Int {
                val buffer = ByteArray(1)
                return if (read(buffer, 0, 1) < 0) -1 else buffer[0].toInt()
            }

            override fun close() { closes += 1 }
        }

        suspend fun open(): StageCursor? {
            opens += 1
            return StageCursor.open(
                send = { request -> send(request) },
                begin = StageBegin(byte_size = if (unknownSize) 0 else size),
                sendFrame = { frame ->
                    send(Envelope.ADAPTER.decode(frame.bytes.copyOf(frame.length)).request!!.stage!!)
                },
                read = { buffer, offset, max -> Stage.readInto(input, buffer, offset, max) },
                closeSource = { input.close() },
                yieldStage = {
                    assertEquals(id, it)
                    Stage.pause({ request -> send(request) }, it).also { paused ->
                        if (paused) yields += bytesRead
                    }
                },
            )
        }

        private fun send(request: StageRequest): CoreOutcome<Envelope> {
            val response = when {
                request.begin != null -> StageResponse(begun = StageBegun(staging_id = id, chunk_bytes = StageCursor.SLICE_BYTES.toLong()))
                request.chunk != null -> {
                    assertEquals(id, request.chunk!!.staging_id)
                    assertEquals(sequence++, request.chunk!!.seq)
                    StageResponse(chunked = StageChunked())
                }
                request.pause != null -> {
                    pauses += 1
                    assertEquals(id, request.pause!!.staging_id)
                    if (!sidValid) return CoreOutcome.Answered(Envelope(response = Response(stage = StageResponse())))
                    StageResponse(chunked = StageChunked(received = bytesRead))
                }
                request.end != null -> {
                    ends += 1
                    StageResponse(handle = StageHandle(content_hash = "ab".repeat(32), byte_size = size))
                }
                request.abort != null -> {
                    aborts += 1
                    StageResponse(aborted = StageAborted())
                }
                else -> error("unexpected frame")
            }
            return CoreOutcome.Answered(Envelope(response = Response(stage = response)))
        }
    }

    companion object { private const val MIB = 1024L * 1024 }
}
