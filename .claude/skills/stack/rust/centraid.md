# Rust boundaries

Use the [workspace manifests](../../../../Cargo.toml), [toolchain](../../../../rust-toolchain.toml) and neighboring crate for current language and library choices. Prefer typed library errors and actionable context at application boundaries. Avoid unchecked unwraps in product code. An assertion must identify the invariant.

Keep unsafe work confined to the FFI and inference integration boundaries. Read the [ABI contract](../../../../crates/core-ffi/CONTRACT.md) before changing ownership, borrowing or cancellation. Keep blocking SQLite work off async tasks. Bound reads independently of vault size.

## Pitfalls

Give each worktree its own Cargo target directory. Shared outputs can silently bind a different revision. Never base identity or ordering on printed JSON. Feature unification can change map ordering. Synchronize tests on observable completion and measure work in counts, never elapsed-time assertions (2026-11-04).

See [Rust references](general/) for language questions and [Land](../../land/SKILL.md) for verification.
