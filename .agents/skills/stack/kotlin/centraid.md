# Kotlin and Compose ownership

Apply [coroutine practices](general/coroutines.md) to asynchronous work, [Flow semantics](general/flows.md) to delivery and [Compose guidance](general/compose.md) to UI changes. Use the [testing guide](general/testing.md) to choose the smallest test that exercises the behavior and [diagnostics](general/diagnostics.md) for failures.

Keep common code platform-free. Compose renders shared decisions. Keep transient state with its nearest owner and run effects with an explicit lifetime. Preserve cancellation and model expected failures visibly. Avoid introducing ViewModels or a dependency injection layer into the shell.

Distinguish current state, transient events and durable outcomes. Inspect [Flow behaviour](general/flows.md), replay and subscriber lifetimes before changing delivery. A replay-zero SharedFlow retains nothing for future subscribers. Persist an important outcome until acknowledged. Test leaving and returning to the screen.

Check the [version catalogue](../../../../mobile/gradle/libs.versions.toml) and [mobile guide](../../../../mobile/README.md) for current configuration and platform checks.

Adapted from [Android Skills](https://github.com/rcosteira79/android-skills/tree/fa39ae26f224fac45b32280f66ac839ae57b4c64/plugins/android-skills/skills) ([MIT](../licenses/rcosteira79-android-skills-LICENSE)) and [Bama](https://github.com/daveebbelaar/bama/tree/22dc792ea040a35270c219c669f626594267aa1f/) ([MIT](../licenses/Bama-LICENSE)).
