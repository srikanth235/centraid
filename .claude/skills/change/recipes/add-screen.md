# Add or change a screen

Start with the [light board](../../design/mockups.md), [room](../../design/patterns/navigation.md) and [interaction](../../design/behaviour.md). A screen should expose an existing intent through a native view.

## Change path

1. Choose a [room and slots](../reference/rooms.md) and build from [blocks](../reference/blocks.md) in [Rust](../../../../crates/screens/src/room). Use [registered reads](add-query.md) and [actions](add-action.md). Rust supplies finished [words](../../design/wording.md), state and stable selectors.
2. For a new block, author the part board, extend the RoomBlock wire arm and fields additively through the [binding path](../ffi.md), update the reference and implement the [native views](../reference/native.md). Keep one selector ID per control on both platforms.
3. Regenerate affected catalogues and words. Use [shell effects](../reference/effects.md) for OS work. Preserve scroll, search and selection on return.

## Proof

Add room-tree snapshots and a golden per new block state. Exercise loading, ready, failure, empty, accessibility and back navigation. Run `cargo xtask design --check` and compare light and dark builds with the boards. See [verification by layer](../../land/verification.md) for gates and device evidence.
