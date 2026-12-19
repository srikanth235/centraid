# Shared behaviour and native effects

Rust decides what a member sees and what a tap means. SwiftUI and Compose draw those decisions and perform OS work. Keep one implementation of business behaviour.

## Trace the interaction

Read the nearest [room builder](../../../crates/screens/src/room/), [domain declaration](../../../crates/domain/src/apps/) and [event handling](../../../crates/core/src/rooms.rs) together. Backup has its own [screen path](../../../crates/screens/src/backup/). Reuse a common block, form or gesture before adding a new one. A platform-specific control can preserve native interaction without creating a separate app flow.

A control sends its assigned selector back to the owning instance. Keep identifiers unique and stable for tests and accessibility. Ignore stale events and late results after navigation, relock or replacement. An OS request needs a real success, cancellation and failure path. Never infer permission, success or deletion from silence.

## When the wire changes

Read the [room protocol](../../../crates/api-proto/proto/centraid/core/v1/room.proto) and [FFI contract](../../../crates/core-ffi/CONTRACT.md). Keep protocol changes additive. Reserve removed numbers. Preserve ownership, lifetimes, cancellation and bounded transfer across languages. Pass large media through the existing file boundary. Rust determines content identity.

Trace the rendered control through the [mobile bindings and both shells](../../../mobile/README.md) back to a real action. Check the [screen tests](../../../crates/screens/tests/) and the matching native interactions. A Rust snapshot cannot prove that a gesture or a system prompt works.
