# App plane reference

[Who owns what](architecture.md) · [Task recipes](SKILL.md) · [Vault changes](vault-model.md) · [ABI](ffi.md)

The [wire schema](../../../crates/api-proto/proto/centraid/core/v1/room.proto) owns field names. The sections below explain the corresponding behaviour.

| Area | Reference |
| --- | --- |
| Query | [Read registry](reference/read-registry.md), [timeline](reference/timeline.md) |
| Write | [Action catalogue](reference/action-catalogue.md), [kinds](reference/kinds.md), [Chat](reference/chat.md) |
| Render | [Rooms and slots](reference/rooms.md), [blocks](reference/blocks.md), [native controls and canvases](reference/native.md), [gestures](reference/gestures.md) |
| Persist | [Device store and incoming shares](reference/device-store.md), [Money mapping](reference/money-import.md) |
| Phone | [Notifications](reference/notifications.md), [store adapters](following.md), [follow protocol](reference/follow-wire.md), [shell effects](reference/effects.md) |
| Constraints | [Cross-layer decisions](reference/decisions.md), [verification](../land/verification.md) |
