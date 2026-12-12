# Public docs deployment

The public docs route is deliberately blank by the owner's decision. [smoke.mjs](smoke.mjs) is the executable check.

Cloudflare Git integration runs `bun run docs:bundle`, then `wrangler deploy` using [wrangler.json](../../wrangler.json). Git integration configuration lives outside this repository; changing the package entrypoint also requires updating that configuration.
