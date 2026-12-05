# Static sites in Centraid

Repository tooling is written in Rust (`crates/xtask`), not TypeScript or Bun; see [../toolchain.md](../toolchain.md). No TypeScript source or TypeScript test project remains. The landing site is static HTML and CSS under `scripts/home-site`. The blank docs route under `scripts/docs-site` is copied and bundled with Node built-ins. There are no JavaScript package dependencies.

## Workflow and done criteria

```sh
bun install --frozen-lockfile
bun run docs:build
bun run docs:smoke
cargo xtask design --check
```

The gate's `sites` step runs `bun install --frozen-lockfile && bun run docs:build && bun run docs:smoke` in `nightly`, and in `pr` whenever `docs/**`, `contracts/schema/**`, or `scripts/*-site/**` changed.

## Site constraints

- **Tokens have one source: `design/tokens.toml`.** Hardcoded hex or `rgb()`, a parallel CSS variable, or a literal `font-family` override in a site's CSS all cause drift across the shells and the landing site. Use `var(--...)` from the `centraid-tokens.css` sheet `cargo xtask design` generates. After a token edit run `cargo xtask design` and commit the regenerated files; `cargo xtask design --check` lints the landing site's authored files for font CDNs, literal `font-family`, retired `paper`/`night` theme names, and unresolved `var()` references.
- **Themes are `light` and `dark`.** The landing site keys on `[data-theme='dark']` (no attribute follows the system). Write an inline theme override only when the member chose one and remove it otherwise.
- **One page and one face.** The landing site and the shells share `--bg` / `colors.bg`. Every role is Instrument Sans; `--t-mono` is tabular figures, not monospace; `--font-code` is only for code, an inline literal, or a path.
- **No tooling packages.** `package.json` holds script aliases and runtime pins only. Do not add `oxfmt`, `oxlint`, `vitest`, or `typescript`.
- **Sub-4px spacing uses only the named roles.** Use `--sp-hair`, `--sp-gutter`, or `--sp-chip` from the generated token sheet; do not add one-off tiny spacing literals. The site linter does not validate spacing or radii, so review those values against `design/tokens.toml`.
