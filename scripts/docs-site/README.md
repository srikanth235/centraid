# Public docs route

The public docs site is blank by the owner's decision. `index.html` has an empty body and no UI, content, scripts, styles, search or third-party assets.

`bun run docs:build` replaces `dist/docs-site` with that one page. `bun run docs:bundle` builds it and assembles the unchanged landing site from `scripts/home-site/public` at `dist/site`, with the blank page at `/docs/`. Cloudflare's Git integration continues to run `bun run docs:bundle` and then `wrangler deploy` against `wrangler.json`.

`bun run docs:smoke` checks that only the blank route is emitted, that the body is empty, and that the landing page has no links to removed docs chapters. When `dist/site` exists, it also checks the bundled blank route and preserved landing page. `bun run docs:serve` serves the blank page locally.

The scripts use Node built-ins and have no package dependencies. The landing site's generated tokens and fonts remain owned by `cargo xtask design`.
