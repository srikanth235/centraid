# Static sites

Keep the [landing site](../../../../scripts/home-site/) and [docs](../../../../scripts/docs-site/) static. Follow the [site scripts](../../../../package.json) for builds. Avoid JavaScript tooling dependencies. Put shared generators, checks and release automation in [xtask](../../../../crates/xtask/).

Use the same [design roles](../../design/mockups.md) as the phones. Generate the stylesheet from the tokens. Respect the system theme unless the member explicitly chose a theme. Keep the shared typeface, reserve code type for literals and use the named spacing roles. Inspect the built site in both themes. [Language references](general/) do not determine the project toolchain.
