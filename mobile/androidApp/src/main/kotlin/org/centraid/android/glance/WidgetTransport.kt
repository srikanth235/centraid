package org.centraid.android.glance

import centraid.core.v1.Envelope
import centraid.core.v1.MemberWidgetRequest
import centraid.core.v1.MemberWidgetResult
import centraid.core.v1.Request
import centraid.core.v1.RoomRequest
import org.centraid.core.CentraidCore
import org.centraid.core.CoreOutcome
import java.util.TimeZone

internal suspend fun CentraidCore.widgetRequest(request: MemberWidgetRequest): MemberWidgetResult? {
    val message = request.copy(time_zone = TimeZone.getDefault().id, platform = "android")
    val response = call(Envelope(request_id = 0, request = Request(room = RoomRequest(member_widgets = message))))
    return (response as? CoreOutcome.Answered)?.value?.response?.room?.member_widgets
}
