# `centraid-core`

The Android and iOS apps share this Rust core. It opens the member’s vault, runs requests, and tells the apps when their views need refreshing. Start with [`Core` and `Handle`](src/handle.rs), the [message schema](../api-proto/README.md) and the [native binding contract](../core-ffi/CONTRACT.md).

## Following a request

Open a handle with `Core::open`. Run synchronous calls off the UI thread. Use `call_with_id` when the caller needs to identify a request for cancellation. The core can refuse cancellation of a bounded read. Close the handle when finished to release resources and wake event listeners.

| To trace | Start with |
| --- | --- |
| Screen data and actions | [Screens](src/screens.rs), [loads](src/load.rs) and [actions](src/act.rs) |
| App-specific reads and changes to records | [App queries](src/app_query.rs) and [vault commands](../vault/src/commands) |
| Live views and device integration | [Rooms](src/rooms.rs), [device data](src/device), [follows](src/follow) and [notifications](src/notify) |
| On-device Chat | [Assistant integration](src/assist) and [proposal rules](../assist/README.md) |
| Vault selection, backup and recovery | [Vaults](src/vaults.rs), [phone operations](src/phone) and [recovery words](src/words.rs) |

## Event delivery

Drain `next_event` independently of the UI. A timeout returns `Ok(None)`. The [bounded queue](src/events.rs) combines pending changes for the same table. A full queue applies backpressure so a slow consumer can catch up. Re-read affected state when notified.

## One mutex over the vault (D-1020-D2-9)

Concurrent callers can share a handle. Access to its open `Vault` is serialized because the vault’s commit guard has mutable state. Keep SQLite work in the [vault](../vault/README.md) and release the guard before waiting on external work.

Run `cargo test --locked -p centraid-core` from the repository root.
