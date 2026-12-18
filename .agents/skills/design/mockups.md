# Mockups first

Start every visual or interaction change in the [boards](../../../design/mockups/). Use the closest state as a reference and change a shared part once. Add a separate Android board only for a real difference. Keep navigation between affected states reviewable. Use realistic content that exposes overflow and ambiguity.

Author light boards and the [board index](../../../design/mockups/boards.json). Change shared values in [tokens](../../../design/tokens.toml) and shapes in [icons](../../../design/icons.toml). Generate the native, site and viewer outputs together. Dark rendering follows the roles. Never hand-edit generated output or maintain a second dark board.

Follow the [design tool](../../../crates/xtask/README.md) and [board checks](../../../crates/xtask/src/design_boards.rs) for generation and validation. Inspect the render in both themes, then compare [both native shells](../land/mobile.md) at ordinary and large text. A valid board alone cannot prove touch, navigation or accessibility.
