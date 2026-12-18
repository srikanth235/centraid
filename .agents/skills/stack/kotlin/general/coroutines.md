# Coroutine ownership

Use [structured concurrency](https://kotlinlang.org/docs/coroutines-basics.html) to make the owner and lifetime of work visible. Prefer a suspending function for a single operation and a [Flow](flows.md) for a stream. Let the caller choose the scope. Bind UI work to a [Compose effect](compose.md) or the existing shell owner. Use a longer-lived owner only when the operation should survive the screen.

- Make suspending APIs safe to call from the main thread. Move blocking work to the appropriate dispatcher at the boundary. Keep dispatchers replaceable for tests. Keep JVM and Android APIs out of shared code.
- Use `coroutineScope` when sibling results are required together. Use supervision only when failures are independent and each has an explicit handler. Observe every `async` result. A global exception handler cannot recover a failed operation.
- Preserve [cancellation](https://kotlinlang.org/docs/cancellation-and-timeouts.html). Catch expected exceptions narrowly, rethrow `CancellationException` and check cancellation in CPU loops. Plain `runCatching` can capture cancellation.
- Release resources in `finally`. If cleanup must suspend after cancellation, keep the non-cancellable region small and bounded. Do not assume coroutine cancellation interrupts an in-flight native call.
- [Test](testing.md) cancellation before completion, failure of a child and late callbacks after the owner closes. Verify cleanup and absence of stale UI updates.
