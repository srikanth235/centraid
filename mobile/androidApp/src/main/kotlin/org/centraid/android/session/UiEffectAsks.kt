package org.centraid.android.session

import android.net.Uri
import androidx.activity.result.ActivityResult
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.PickVisualMediaRequest
import org.centraid.android.kit.DocumentPreviewDoor
import org.centraid.android.kit.ScanNextPageDoor
import org.centraid.android.screens.words.CodeScanDoor

internal class UiEffectAsks {
    val codeScan = CodeScanDoor()
    val preview = DocumentPreviewDoor()
    val scanNextPage = ScanNextPageDoor()
    val permission = PendingUiAsk<String, Boolean>()
    val permissions = PendingUiAsk<Array<String>, Map<String, Boolean>>()
    val file = PendingUiAsk<Array<String>, Uri?>()
    val files = PendingUiAsk<Array<String>, List<Uri>>()
    val photos = PendingUiAsk<PickVisualMediaRequest, List<Uri>>()
    val photo = PendingUiAsk<PickVisualMediaRequest, Uri?>()
    val delete = PendingUiAsk<IntentSenderRequest, ActivityResult>()
    val folder = PendingUiAsk<Uri?, Uri?>()
    val scan = PendingUiAsk<Uri, Boolean>()
    val health = PendingUiAsk<Set<String>, Set<String>>()
    val save = PendingUiAsk<String, Uri?>()
}
