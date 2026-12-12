# Board authoring traps

Start a visible change in its light board or `Part<Block>.dc.html`, and change token values at their source before running `cargo xtask design`. Dark is designed: choose each role's dark value in `design/tokens.toml`, rather than deriving it from light or editing a generated dark board.

A photograph or third-party mark is not a palette role; `data-keep` exempts that element and its children. Keep the exemption that narrow. A generated part region is not an authoring surface: edit the source variant. Whitespace inside a `pre-wrap` variant is visible content; flattening it changes the result.

`cargo xtask design --check` owns generated drift and board structure through [design_boards](../../../crates/xtask/src/design_boards.rs). [design_boards_tests](../../../crates/xtask/src/design_boards_tests.rs) covers raw colors, part markers, board links, vocabulary and dark twins; [design_checks](../../../crates/xtask/src/design_checks.rs) covers native roles, geometry and icon bounds. These checks replace the former prose grammar.

A passing generator proves no native layout. Use `mobile/scripts/verify-boards.sh` for board/app pairs and `cargo xtask design --check --render` for the headless board audit. Neither establishes a physical device's OS prompts, text-size behavior or screen-reader speech.
