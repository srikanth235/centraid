# Kotlin Flow delivery

Choose the semantics at the producer. Expose a read-only interface and keep mutation with one owner.

| Need | Behavior to check |
| --- | --- |
| Latest state | [StateFlow](https://kotlinlang.org/api/kotlinx.coroutines/kotlinx-coroutines-core/kotlinx.coroutines.flow/-state-flow/) has a current value. Equal updates are suppressed and a slow collector can skip intermediate states. Use immutable snapshots. |
| Broadcast to active collectors | [SharedFlow](https://kotlinlang.org/api/kotlinx.coroutines/kotlinx-coroutines-core/kotlinx.coroutines.flow/-shared-flow/) keeps only the replay cache without subscribers. With replay zero, `emit` returns and `tryEmit` can succeed while the value is lost. Extra buffer capacity helps slow subscribers only. |
| Single consumer per item | [receiveAsFlow](https://kotlinlang.org/api/kotlinx.coroutines/kotlinx-coroutines-core/kotlinx.coroutines.flow/receive-as-flow.html) fans a channel out among collectors. A send can complete before processing. Cancellation after receipt can still lose work. |
| Required outcome | Keep pending work in its owner until acknowledged. Persist it if it must survive process death. Make retries safe and test duplicate delivery. |

## Collection and cancellation

- Tie collection to the consumer’s lifetime. Check startup, replay and restart behavior of `shareIn` or `stateIn` against [screen visibility](compose.md).
- Keep `map` and `combine` pure. Collect effects where the lifecycle is clear. Use latest-only cancellation only when abandoning the previous action is correct.
- Bridge a single callback with `suspendCancellableCoroutine` and unregister on cancellation. For repeated callbacks, use `callbackFlow` with `awaitClose` and handle failed sends. Registration and cleanup can race.
- `catch` handles upstream failures. Handle collector errors at the collector and propagate cancellation. Restrict retries to transient, repeatable operations with a finite bound.
- [Test](testing.md) an absent collector, a slow one, resubscription and cancellation during delivery. Establish the subscription before emitting when that is the behavior under test.
