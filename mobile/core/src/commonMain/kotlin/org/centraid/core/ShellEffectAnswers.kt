package org.centraid.core

import centraid.core.v1.FollowRequest
import centraid.core.v1.RoomEvent
import centraid.core.v1.ShellEffect
import centraid.core.v1.ShellEffectResult

object ShellEffectAnswers {
    fun roomResult(effect: ShellEffect, result: ShellEffectResult): RoomEvent {
        require(result.effect_id == effect.effect_id)
        require(
            result.preview_closed == null || effect.preview_file?.play_on_open == true ||
                (effect.show_sealed_file != null && result.preview_closed?.open_details == false),
        )
        require(result.position == null || effect.current_location?.ask_permission == false)
        require(result.scanned == null || effect.scan_code != null)
        require(
            listOf(
                result.done, result.failed, result.picked, result.grant,
                result.owner, result.photo_deleted, result.preview_closed, result.position,
                result.scanned,
            ).count { it != null } == 1,
        )
        return RoomEvent(effect_result = result)
    }

    fun coreAnswer(effect: ShellEffect, answer: FollowRequest): FollowRequest {
        val read = requireNotNull(effect.store_read)
        require(answer.ask_id == effect.effect_id)
        require(answer.system == read.system)
        return answer
    }
}
