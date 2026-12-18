# SwiftUI state and identity

Use [SwiftUI model data](https://developer.apple.com/documentation/swiftui/model-data) to decide which view owns each value. The shared core owns product state. Keep view-only state private and close to its use. Hoist a value to the nearest common owner when siblings edit it. Keep initial values cheap and initialize each property once.

Observation tracks reads. It does not provide isolation. Keep observable UI models on the main actor, use `@State` for view-owned state and `@Bindable` when an observable input needs writable projections. Avoid storing a second copy of a parent’s changing input in local state.

## Bindings

Prefer a projected binding for direct edits. Keep a custom `Binding(get:set:)` when it translates values or dispatches required effects. Read current state in the getter. A constant captures a snapshot and discards writes.

A custom setter can run on every write through the binding, including equal assignments. `onChange` observes changes, including programmatic ones, and can skip equal writes. Test both paths, cancellation and a return to the screen before moving logic between them.

## Collection identity

Give rows a stable key from the underlying item. Positions, editable fields and UUIDs generated in `body` can lose focus, selection and local state during insertions, filtering or reordering. Verify identity with an edit while the visible list changes.
