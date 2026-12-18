# Rust boundaries

Follow the [Rust practices](general/general-practices.md) and [Google Rust guide](general/google-rust-style-guide.md). Use the [Rust API checklist](general/rust-api-guidelines.md) for public interfaces. Apply [Microsoft’s guidance](general/microsoft-rust-guidelines.md) where it fits the API and workspace. Use [design tradeoffs](general/rust-design-patterns.md) for ownership and abstraction choices.

Check both the minimum Rust version and the pinned compiler. Use the [workspace manifests](../../../../Cargo.toml), [toolchain](../../../../rust-toolchain.toml) and neighboring crate for current language and library choices. Prefer typed library errors and actionable context at application boundaries. Avoid unchecked unwraps in product code. An assertion must identify the invariant.

Follow the [Rust Reference](https://doc.rust-lang.org/reference/behavior-considered-undefined.html) for safety. Keep unsafe work confined to the FFI and inference integration boundaries. Read the [ABI contract](../../../../crates/core-ffi/CONTRACT.md) before changing ownership, borrowing or cancellation. Keep blocking SQLite work off async tasks. Bound reads independently of vault size.

## Pitfalls

Give each worktree its own Cargo target directory. Shared outputs can silently bind a different revision. Never base identity or ordering on printed JSON. Feature unification can change map ordering. Synchronize tests on observable completion and measure work in counts, never elapsed-time assertions (2026-11-04).

Review against [Google](https://github.com/google/styleguide/blob/c0dac57f2c52b7ddd228d5ffdf4040436f4d8880/rustguide.md), [Rust API Guidelines](https://github.com/rust-lang/api-guidelines/blob/97a0969cb07fe4cabb0eed8a56234053f47d83dc/src/checklist.md) and [Microsoft](https://github.com/microsoft/rust-guidelines/tree/28f83063c12243ff21247bf19f7d746328b5c293/). Adapted from [BeautifulRust](https://github.com/morganlinton/BeautifulRust/blob/355776404b0a115df476401f86e3cbe2bc9cd15d/skills/rust-best-practices/SKILL.md) ([MIT](../licenses/BeautifulRust-LICENSE)) and [Bama](https://github.com/daveebbelaar/bama/blob/22dc792ea040a35270c219c669f626594267aa1f/skills/code/performance/SKILL.md) ([MIT](../licenses/Bama-LICENSE)).
