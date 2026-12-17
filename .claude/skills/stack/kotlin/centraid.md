# Kotlin and Compose ownership

Keep common code platform-free. Compose renders shared decisions. Keep transient state with its nearest owner and run effects with an explicit lifetime. Preserve cancellation and model expected failures visibly. Avoid introducing ViewModels or a dependency injection layer into the shell.

Distinguish current state, transient events and durable outcomes. Inspect [Flow behaviour](general/flows.md), replay and subscriber lifetimes before changing delivery. A replay-zero SharedFlow retains nothing for future subscribers. Persist an important outcome until acknowledged. Test leaving and returning to the screen.

Check the [version catalogue](../../../../mobile/gradle/libs.versions.toml) and [mobile guide](../../../../mobile/README.md) for current configuration and platform checks.
