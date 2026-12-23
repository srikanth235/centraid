package dev.centraid.core

import centraid.core.v1.Envelope
import centraid.core.v1.Request
import centraid.core.v1.StageChunk
import centraid.core.v1.StageRequest
import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.shouldBe
import okio.ByteString.Companion.toByteString

class StageFrameSpec : StringSpec({
    "a frame decodes to the request it stands for, whatever the read answered" {
        for (owner in listOf("", "a".repeat(32), "b".repeat(200))) {
            val frame = StageFrame(owner, "stage-7", 512 * 1024)
            for ((sequence, count) in listOf(0L to 1, 1L to 127, 127L to 128, 128L to 16_384, 70_000L to 512 * 1024)) {
                val payload = ByteArray(count) { (it * 31 + sequence).toByte() }
                frame.fill(sequence, 512 * 1024) { buffer, offset, _ ->
                    payload.copyInto(buffer, offset)
                    count
                } shouldBe count
                Envelope.ADAPTER.decode(frame.bytes.copyOf(frame.length)) shouldBe Envelope(
                    request = Request(
                        stage = StageRequest(
                            owner_vault_id = owner,
                            chunk = StageChunk(staging_id = "stage-7", seq = sequence, payload = payload.toByteString()),
                        ),
                    ),
                )
            }
        }
    }
})
