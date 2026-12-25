package org.centraid.core

/**
 * One `StageChunk` request, encoded around a payload the reader writes in place, so a file's bytes
 * are not copied between the read and the call. The frame is reused for every chunk of a stage.
 */
public class StageFrame(ownerVaultId: String, stagingId: String, private val chunkBytes: Int) {
    private val owner = ownerVaultId.encodeToByteArray()
    private val staging = stagingId.encodeToByteArray()

    public val bytes: ByteArray = ByteArray(HEADER_ROOM + owner.size + staging.size + chunkBytes)
    public var length: Int = 0
        private set

    public suspend fun fill(sequence: Long, max: Int, read: suspend (ByteArray, Int, Int) -> Int): Int {
        require(max in 1..chunkBytes)
        val planned = header(sequence, max, write = false)
        val count = read(bytes, planned, max)
        require(count in 0..max)
        if (count == 0) return 0
        val start = header(sequence, count, write = false)
        if (start != planned) bytes.copyInto(bytes, start, planned, planned + count)
        header(sequence, count, write = true)
        length = start + count
        return count
    }

    private fun header(sequence: Long, payload: Int, write: Boolean): Int {
        val sequenceSize = if (sequence == 0L) 0 else 1 + varintSize(sequence)
        val chunk = field(staging.size) + sequenceSize + field(payload)
        val stage = (if (owner.isEmpty()) 0 else field(owner.size)) + field(chunk)
        val request = field(stage)
        val start = field(request) - payload
        if (!write) return start
        var at = tagged(0, ENVELOPE_REQUEST, request)
        at = tagged(at, REQUEST_STAGE, stage)
        if (owner.isNotEmpty()) at = put(tagged(at, STAGE_OWNER, owner.size), owner)
        at = tagged(at, STAGE_CHUNK, chunk)
        at = put(tagged(at, CHUNK_STAGING, staging.size), staging)
        if (sequence != 0L) at = tagged(at, CHUNK_SEQUENCE, sequence)
        at = tagged(at, CHUNK_PAYLOAD, payload)
        check(at == start)
        return start
    }

    private fun field(size: Int): Int = 1 + varintSize(size.toLong()) + size

    private fun tagged(at: Int, tag: Int, value: Int): Int = tagged(at, tag, value.toLong())

    private fun tagged(at: Int, tag: Int, value: Long): Int {
        bytes[at] = tag.toByte()
        var next = at + 1
        var rest = value
        while (rest >= 0x80) {
            bytes[next++] = (rest and 0x7f or 0x80).toByte()
            rest = rest ushr 7
        }
        bytes[next++] = rest.toByte()
        return next
    }

    private fun put(at: Int, text: ByteArray): Int {
        text.copyInto(bytes, at)
        return at + text.size
    }

    private fun varintSize(value: Long): Int {
        var size = 1
        var rest = value ushr 7
        while (rest != 0L) {
            size += 1
            rest = rest ushr 7
        }
        return size
    }

    private companion object {
        const val HEADER_ROOM = 64
        const val DELIMITED = 2
        const val ENVELOPE_REQUEST = 2 shl 3 or DELIMITED
        const val REQUEST_STAGE = 13 shl 3 or DELIMITED
        const val STAGE_OWNER = 5 shl 3 or DELIMITED
        const val STAGE_CHUNK = 2 shl 3 or DELIMITED
        const val CHUNK_STAGING = 1 shl 3 or DELIMITED
        const val CHUNK_SEQUENCE = 2 shl 3
        const val CHUNK_PAYLOAD = 3 shl 3 or DELIMITED
    }
}
