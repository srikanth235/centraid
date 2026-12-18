package dev.centraid.android.session

import android.net.Uri
import dev.centraid.android.kit.DocumentPreviewDoor
import dev.centraid.android.kit.ScanNextPageDoor
import dev.centraid.android.screens.words.CodeScanDoor
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** Activity-result rendezvous owned by the process session, not by an Activity composition. */
internal class PendingUiAsk<T> {
    private val serial = Mutex()
    private val lock = Any()
    private var waiting: CompletableDeferred<T>? = null

    suspend fun ask(launch: () -> Unit): T = serial.withLock {
        val answer = CompletableDeferred<T>()
        synchronized(lock) { waiting = answer }
        try {
            launch()
            answer.await()
        } finally {
            synchronized(lock) {
                if (waiting === answer) waiting = null
            }
        }
    }

    fun answer(value: T) {
        synchronized(lock) {
            waiting?.complete(value)
            waiting = null
        }
    }
}

internal class UiEffectAsks {
    val codeScan = CodeScanDoor()
    val preview = DocumentPreviewDoor()
    val scanNextPage = ScanNextPageDoor()
    val permission = PendingUiAsk<Boolean>()
    val media = PendingUiAsk<Unit>()
    val file = PendingUiAsk<Uri?>()
    val files = PendingUiAsk<List<Uri>>()
    val photos = PendingUiAsk<List<Uri>>()
    val photo = PendingUiAsk<Uri?>()
    val delete = PendingUiAsk<Int>()
    val folder = PendingUiAsk<Uri?>()
    val scan = PendingUiAsk<Boolean>()
    var launchScanPage: ((Uri) -> Unit)? = null
    val health = PendingUiAsk<Set<String>>()
}
