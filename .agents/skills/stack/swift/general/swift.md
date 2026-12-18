# Swift 6

Follow the [Swift API Design Guidelines](https://www.swift.org/documentation/api-design-guidelines/). Name operations for clarity at the call site. Use value types for snapshots, make mutation explicit and handle recoverable errors where the caller can act. Prefer localized Foundation format styles for display. Preserve fixed encodings for interchange and shared rules for search and ordering.

## Isolation and cancellation

Apply [Swift concurrency](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/concurrency/) and the [data race safety guide](https://www.swift.org/migration/documentation/swift-6-concurrency-migration-guide/dataracesafety/). Check the target’s actual concurrency settings. Keep Swift 6 checking enabled.

- Isolate UI state on `@MainActor`. Pass immutable, `Sendable` values across isolation boundaries. For shared mutable state, identify the actor or synchronization that protects it.
- After an `await`, recheck assumptions about selection, lifetime and cancellation before publishing a result. Another operation can enter the actor while the first is suspended.
- Prefer structured tasks. Tie unstructured work to an owner that cancels it. Propagate cancellation through callback bridges and resume checked continuations exactly once, including when completion races cancellation.
- `async` alone does not move blocking calls off the main actor or the cooperative executor. Preserve the dedicated queues in [Core](../../../../../mobile/iosApp/Sources/Core.swift) for synchronous Rust calls. Check serialization, callback lifetime and close ordering before changing them. An `@unchecked Sendable` assertion needs a safety argument for every access.

Use [mobile verification](../../../land/mobile.md) to check the generated app and tests. Report Apple compilation and simulator checks as unrun if unavailable.
