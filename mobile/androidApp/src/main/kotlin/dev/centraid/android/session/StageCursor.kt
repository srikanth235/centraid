package dev.centraid.android.session

import centraid.core.v1.Envelope
import centraid.core.v1.StageAbort
import centraid.core.v1.StageBegin
import centraid.core.v1.StageChunk
import centraid.core.v1.StageEnd
import centraid.core.v1.StageHandle
import centraid.core.v1.StageRequest
import dev.centraid.core.CoreOutcome
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okio.ByteString.Companion.toByteString
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

internal class StageCursor private constructor(
    private val send: suspend (StageRequest) -> CoreOutcome<Envelope>,
    private val read: suspend (Int) -> ByteArray,
    private val closeSource: () -> Unit,
    private val current: () -> Boolean,
    private val yieldStage: suspend (String) -> Boolean,
    private val stagingId: String,
    private val chunkBytes: Int,
    private var offset: Long,
) {
    sealed interface Step {
        data class Paused(val bytes: Long) : Step
        data class Finished(val handle: StageHandle, val bytes: Long) : Step
        data class Refused(val sentence: String = "") : Step
    }

    private val lock = Mutex()
    private var sequence = 0L
    private var closed = false
    private val readerClosed = AtomicBoolean(false)

    suspend fun advance(quantumBytes: Long): Step = lock.withLock {
        if (closed) return@withLock Step.Refused()
        var progressed = 0L
        try {
            require(quantumBytes == 0L || quantumBytes > 0 && quantumBytes % CHUNK_BYTES == 0L)
            if (!current()) return@withLock refuse()
            while (!closed) {
                currentCoroutineContext().ensureActive()
                if (quantumBytes > 0 && progressed >= quantumBytes) {
                    check(offset % CHUNK_BYTES == 0L)
                    if (!yieldStage(stagingId)) return@withLock refuse()
                    return@withLock Step.Paused(progressed)
                }
                val limit = if (quantumBytes == 0L) chunkBytes else minOf(chunkBytes.toLong(), quantumBytes - progressed).toInt()
                val bytes = read(limit)
                currentCoroutineContext().ensureActive()
                require(bytes.size <= limit)
                if (bytes.isEmpty()) return@withLock finish(progressed)
                val response = send(StageRequest(chunk = StageChunk(
                    staging_id = stagingId, seq = sequence, payload = bytes.toByteString(),
                )))
                if (response is CoreOutcome.Failed) return@withLock refuse(response.failure.sentence)
                sequence += 1
                offset += bytes.size
                progressed += bytes.size
            }
            Step.Refused()
        } catch (cancelled: CancellationException) {
            abortLocked()
            throw cancelled
        } catch (_: Exception) {
            refuse()
        }
    }

    suspend fun isValid(): Boolean = lock.withLock {
        if (closed) return@withLock false
        val valid = try {
            val answer = send(StageRequest(pause = centraid.core.v1.StagePause(staging_id = stagingId)))
            (answer as? CoreOutcome.Answered)?.value?.response?.stage?.chunked != null
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            false
        }
        if (!valid) abortLocked()
        valid
    }

    suspend fun close() = lock.withLock { abortLocked() }

    fun closeReader() {
        if (readerClosed.compareAndSet(false, true)) runCatching(closeSource)
    }

    private suspend fun finish(bytes: Long): Step {
        if (!current()) return refuse()
        val response = send(StageRequest(end = StageEnd(staging_id = stagingId)))
        currentCoroutineContext().ensureActive()
        val handle = (response as? CoreOutcome.Answered)?.value?.response?.stage?.handle
            ?: return refuse((response as? CoreOutcome.Failed)?.failure?.sentence.orEmpty())
        closed = true
        closeReader()
        return Step.Finished(handle, bytes)
    }

    private suspend fun refuse(sentence: String = ""): Step.Refused {
        abortLocked()
        return Step.Refused(sentence)
    }

    private suspend fun abortLocked() {
        if (closed) return
        closed = true
        closeReader()
        withContext(NonCancellable) {
            send(StageRequest(abort = StageAbort(staging_id = stagingId)))
        }
    }

    companion object {
        const val CHUNK_BYTES = 4L * 1024 * 1024
        const val SLICE_BYTES = 256 * 1024

        suspend fun open(
            send: suspend (StageRequest) -> CoreOutcome<Envelope>,
            begin: StageBegin,
            read: suspend (Int) -> ByteArray,
            closeSource: () -> Unit,
            current: () -> Boolean = { true },
            seek: ((Long) -> Unit)? = null,
            yieldStage: suspend (String) -> Boolean,
        ): StageCursor? {
            val answer = send(StageRequest(begin = begin))
            val begun = (answer as? CoreOutcome.Answered)?.value?.response?.stage?.begun
            if (begun == null) {
                runCatching(closeSource)
                return null
            }
            val cursor = StageCursor(send, read, closeSource, current, yieldStage, begun.staging_id,
                begun.chunk_bytes.toInt().coerceIn(1, SLICE_BYTES), begun.resume_offset)
            try {
                require(begun.resume_offset >= 0 && begun.resume_offset <= begin.byte_size)
                require(begun.resume_offset == 0L || seek != null)
                seek?.invoke(begun.resume_offset)
            } catch (_: Exception) {
                cursor.close()
                return null
            }
            return cursor
        }
    }
}

internal class LibraryCursors {
    data class Key(val owner: String, val source: String, val version: String, val role: String)

    private val lock = Mutex()
    private val readers = ConcurrentHashMap<Key, StageCursor>()

    val retainedCount: Int get() = readers.size

    suspend fun advance(
        lane: Int,
        key: Key,
        quantumBytes: Long,
        open: suspend () -> StageCursor?,
    ): StageCursor.Step = lock.withLock {
        if (lane !in 0..2 || quantumBytes <= 0 || quantumBytes % StageCursor.CHUNK_BYTES != 0L) {
            return@withLock StageCursor.Step.Refused()
        }
        for ((prior, cursor) in readers.entries.toList()) {
            if (!cursor.isValid()) readers.remove(prior)
        }
        readers.keys.filter { it.owner == key.owner && it.source == key.source && it.version != key.version }.forEach { prior ->
            readers.remove(prior)?.close()
        }
        var cursor = readers[key]
        if (cursor == null) {
            if (readers.size >= 3) return@withLock StageCursor.Step.Refused()
            cursor = open() ?: return@withLock StageCursor.Step.Refused()
            readers[key] = cursor
        }
        try {
            val result = cursor.advance(quantumBytes)
            if (result !is StageCursor.Step.Paused) readers.remove(key)
            result
        } catch (cancelled: CancellationException) {
            readers.remove(key)
            throw cancelled
        }
    }

    suspend fun invalidate(key: Key, allRoles: Boolean) = lock.withLock {
        val failed = readers.keys.filter {
            it.owner == key.owner && it.source == key.source && it.version == key.version &&
                (allRoles || it.role == key.role)
        }
        failed.forEach { readers.remove(it)?.close() }
    }

    fun closeReaders() {
        readers.values.forEach { it.closeReader() }
    }

    suspend fun close() = lock.withLock { closeLocked() }

    private suspend fun closeLocked() {
        val prior = readers.values.toList()
        readers.clear()
        prior.forEach { it.close() }
    }
    companion object {
        fun key(owner: String, source: String, ref: String, version: String, role: String, expectedHash: String): Key =
            Key(owner, source.ifEmpty { "os:$expectedHash:$ref" }, version, role)
    }

}
