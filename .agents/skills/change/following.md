# Following a phone store

Start with the [member’s choice](../product/rulings/arrive-take-out.md). Following brings phone facts into the vault. It never pushes corrections back.

Keep source identity durable across reads, installs and reconnects. Native adapters report what the OS allowed them to observe. [Core](../../../crates/core/src/follow/) coordinates the pass and the [vault](../../../crates/vault/tests/common/follow.rs) owns merging. Preserve what the source stated alongside each member correction.

- A read position cannot move ahead of its data. Commit both together. Restart an interrupted pass without duplicates. A missing or unusable position, including one from another installation, requires a complete read (#1183).
- Prove refusal, partial access, implausible loss, genuine removal, disconnect and reconnect. A missing result with uncertain access cannot delete anything. Respect app-specific exceptions and prior trash.
- Recheck native consent after restore. Distinguish [simulator and unit checks in #1215](https://github.com/srikanth235/centraid/pull/1215) from physical-device evidence for permissions, background delivery and pickers [in scope for #1214](https://github.com/srikanth235/centraid/issues/1214).
- A calendar is read over a window, so absence proves nothing there. The phone asks its store by id for the followed events the read did not list and sends the ones it no longer holds as `gone`. A calendar that is missing or unsynced, or a failed read, proves nothing (#1301).
