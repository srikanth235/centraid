# Public docs route

The public `/docs/` route intentionally serves a [blank page](index.html) marked `noindex`. The [landing page](../home-site/public/index.html) lives separately.

Run from the repository root with the tools declared in [`package.json`](../../package.json).

```sh
bun run docs:bundle
bun run docs:smoke
```

[Build](build.mjs) replaces `dist/docs-site` with the blank page. [Assembly](assemble.mjs) recreates `dist/site` with the landing site, the blank route under `/docs/` and the generated headers. The [smoke test](smoke.mjs) requires the assembled bundle. It checks the blank route, landing links, local assets and response headers against the files that will be deployed.

To serve just the blank page locally, run `bun run docs:build` and then `bun run docs:serve`. The server uses Python 3 on [localhost port 4173](http://127.0.0.1:4173/). Change landing-page tokens and fonts through [the design generator](../../crates/design/README.md).
