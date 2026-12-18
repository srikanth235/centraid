# Testing Kotlin and Compose

Reproduce the problem in the smallest test that observes the contract. Check that it fails for the expected reason before the fix. Exercise each affected platform through [mobile verification](../../../land/mobile.md). Keep shared tests portable across their declared targets.

## Coroutines

Use [Android’s coroutine testing guide](https://developer.android.com/kotlin/coroutines/test) for dispatcher and scheduler behavior. Ensure test dispatchers use the same scheduler. When `Dispatchers.Main` is already set to a test dispatcher, new test dispatchers can inherit its scheduler. Check construction order and pass the scheduler explicitly when needed.

Verify the imported API. Original Compose JUnit4 rules use an eager `UnconfinedTestDispatcher` by default. The v2 entry points use `StandardTestDispatcher` and queue work. Establish collectors and advance the scheduler that owns the work before assertions. Synchronize on visible results. Avoid sleeps.

## UI

Use [Compose testing](https://developer.android.com/develop/ui/compose/testing) to check the semantics users interact with. Render known state, perform the action and verify the callback and payload. Use tags where semantics cannot identify an element reliably. Check the real shell for lifecycle, navigation and platform integration.

Drive animation with the Compose test clock. Wait separately for external work. For visual changes use deterministic data and inspect the relevant themes, font sizes and keyboard states. Keep test-only dependencies within the project’s approved set.
