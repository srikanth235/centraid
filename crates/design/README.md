# `centraid-design`

This crate reads the [design tokens](../../design/tokens.toml) and computes shared values such as initials and identity colors. The phone apps use the same role names and choose values for the active theme.

## Changing a role

Edit the token source and provide both light and dark values. The [token checks](src/tokens.rs) validate role coverage, color syntax and contrast. App and state text must reach 4.5∶1 on the relevant backgrounds. List colors must reach 3∶1. The [font mapping](../../design/fonts/README.md) explains how native and web weights differ.

Run from the repository root. Review generated changes alongside the [boards](../../design/mockups/README.md).

```sh
cargo test --locked -p centraid-design
cargo xtask design
cargo xtask design --check
```

## Identity colors and initials

Use the [shared helpers](src/lib.rs) for party colors, list colors and initials. Initials use UTF-16 code units. An initial outside the basic multilingual plane can therefore produce a replacement character in the displayed string. Keep this behavior consistent across platforms when changing name handling.
