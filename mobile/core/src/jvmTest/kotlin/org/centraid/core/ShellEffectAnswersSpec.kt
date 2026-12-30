package org.centraid.core

import centraid.core.v1.FollowRequest
import centraid.core.v1.FollowVerb
import centraid.core.v1.ShellCurrentLocation
import centraid.core.v1.ShellDone
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult
import centraid.core.v1.ShellOwnerCheck
import centraid.core.v1.ShellPosition
import centraid.core.v1.ShellPreviewClosed
import centraid.core.v1.ShellPreviewFile
import centraid.core.v1.ShellScanCode
import centraid.core.v1.ShellScanned
import centraid.core.v1.ShellShowSealedFile
import centraid.core.v1.ShellStoreRead
import io.kotest.assertions.throwables.shouldThrow
import io.kotest.core.spec.style.StringSpec
import io.kotest.matchers.shouldBe

class ShellEffectAnswersSpec : StringSpec({
    "a room effect carries one result naming that effect" {
        val event = ShellEffectAnswers.roomResult(
            ShellEffect(effect_id = 7, open_settings = centraid.core.v1.ShellOpenSettings(system = "photos")),
            ShellEffectResult(effect_id = 7, done = ShellDone()),
        )
        event.effect_result!!.effect_id shouldBe 7L
        event.effect_result!!.done shouldBe ShellDone()
    }

    "only direct document playback returns a details choice" {
        val result = ShellEffectResult(effect_id = 9, preview_closed = ShellPreviewClosed(open_details = true))
        val direct = ShellEffect(effect_id = 9, preview_file = ShellPreviewFile(play_on_open = true))
        ShellEffectAnswers.roomResult(direct, result).effect_result shouldBe result
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.roomResult(direct.copy(preview_file = ShellPreviewFile()), result)
        }
    }

    "a sealed file closes and leads nowhere else" {
        val sealed = ShellEffect(effect_id = 16, show_sealed_file = ShellShowSealedFile())
        val closed = ShellEffectResult(effect_id = 16, preview_closed = ShellPreviewClosed())
        ShellEffectAnswers.roomResult(sealed, closed).effect_result shouldBe closed
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.roomResult(sealed, closed.copy(preview_closed = ShellPreviewClosed(open_details = true)))
        }
    }

    "a result for another effect is refused" {
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.roomResult(
                ShellEffect(effect_id = 7, owner_check = ShellOwnerCheck()),
                ShellEffectResult(effect_id = 8, done = ShellDone()),
            )
        }
    }

    "a position may answer only a location read and never the permission prompt" {
        val result = ShellEffectResult(effect_id = 14, position = ShellPosition(latitude = 12.5, longitude = -9.0))
        val read = ShellEffect(effect_id = 14, current_location = ShellCurrentLocation())
        ShellEffectAnswers.roomResult(read, result).effect_result shouldBe result
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.roomResult(read.copy(current_location = ShellCurrentLocation(ask_permission = true)), result)
        }
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.roomResult(ShellEffect(effect_id = 14, owner_check = ShellOwnerCheck()), result)
        }
    }

    "what was scanned answers only a scan" {
        val result = ShellEffectResult(effect_id = 15, scanned = ShellScanned(type_instead = true))
        val scan = ShellEffect(effect_id = 15, scan_code = ShellScanCode())
        ShellEffectAnswers.roomResult(scan, result).effect_result shouldBe result
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.roomResult(ShellEffect(effect_id = 15, owner_check = ShellOwnerCheck()), result)
        }
    }

    "a missing outcome is refused" {
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.roomResult(
                ShellEffect(effect_id = 7, owner_check = ShellOwnerCheck()),
                ShellEffectResult(effect_id = 7),
            )
        }
    }

    "a followed store answer names the effect ask and system" {
        val effect = ShellEffect(effect_id = 9, store_read = ShellStoreRead(system = "calendar"))
        val answer = ShellEffectAnswers.coreAnswer(
            effect,
            FollowRequest(verb = FollowVerb.FOLLOW_VERB_PASS, system = "calendar", ask_id = 9),
        )
        answer.ask_id shouldBe 9L
        answer.system shouldBe "calendar"
    }

    "a followed store answer for another ask is refused" {
        shouldThrow<IllegalArgumentException> {
            ShellEffectAnswers.coreAnswer(
                ShellEffect(effect_id = 9, store_read = ShellStoreRead(system = "calendar")),
                FollowRequest(verb = FollowVerb.FOLLOW_VERB_PASS, system = "calendar", ask_id = 8),
            )
        }
    }
})
