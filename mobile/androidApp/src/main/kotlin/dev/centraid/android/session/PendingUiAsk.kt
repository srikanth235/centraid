package dev.centraid.android.session

import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** Retain the request across host recreation. Only its own launcher can answer it. */
internal class PendingUiAsk<I, O> {
    private val serial = Mutex()
    private val pending = MutableStateFlow<Request<I, O>?>(null)
    val current = pending.asStateFlow()

    suspend fun ask(input: I): O = serial.withLock {
        currentCoroutineContext().ensureActive()
        val result = CompletableDeferred<O>()
        pending.value = Request(input, result)
        try {
            result.await()
        } finally {
            result.cancel()
            pending.value = null
        }
    }

    class Request<I, O>(private val input: I, private val result: CompletableDeferred<O>) {
        private val launched = AtomicBoolean(false)

        fun launch(start: (I) -> Unit) {
            if (!result.isActive || !launched.compareAndSet(false, true)) return
            try {
                start(input)
            } catch (cancelled: CancellationException) {
                result.cancel(cancelled)
                throw cancelled
            } catch (failure: Exception) {
                result.completeExceptionally(failure)
            }
        }

        fun answer(value: O) {
            result.complete(value)
        }
    }
}
