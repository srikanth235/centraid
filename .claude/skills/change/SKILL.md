---
name: change
description: >-
  Use when adding or changing a screen, app, field, command, query, setting, notification or phone store. Follow a task from vault to both shells, including generated contracts, Chat, FFI and verification.
---

# Change

Rust decides and the shells draw. Follow the row matching the intent. Read [architecture](architecture.md) for layer boundaries or [the reference index](app-plane.md) for an existing type. Reuse registered reads and actions. Every new field and control needs a producer and a consumer.

| Task | Start here |
| --- | --- |
| Add a first-party app | [App](recipes/add-app.md) |
| Add a room, block, canvas or gesture | [Screen](recipes/add-screen.md) |
| Change the vault schema, kind or relation | [Field](recipes/add-field.md) and [vault model](vault-model.md) |
| Add a command, Undo or multi-select | [Action](recipes/add-action.md) |
| Read, filter, search or page | [Query](recipes/add-query.md) |
| Persist a preference or device key | [Setting](recipes/add-setting.md) |
| Schedule or respond to a reminder | [Notification](recipes/add-notification.md) |
| Connect a phone store | [Phone store](recipes/add-phone-store.md) |
| Make a kind support trash, history, export or share | [Kind registry](reference/kinds.md) |
| Change or diagnose the ABI | [Wire](ffi.md), [bindings](ffi-bindings.md), [diagnostics](ffi-diagnostics.md) |

Tool inputs, outputs, kinds, fields or verbs also affect [training data](../assistant/data.md). Run `cargo xtask assist-drift` and report its status. [Verify](../land/verification.md) each affected layer.
