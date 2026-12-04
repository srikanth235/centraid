#!/usr/bin/env node
import assert from "node:assert/strict";
import { access, readFile, readdir } from "node:fs/promises";
import path from "node:path";

const repoRoot = path.join(import.meta.dirname, "..", "..");
const outDir = path.join(repoRoot, "dist", "docs-site");
const siteDir = path.join(repoRoot, "dist", "site");

async function checkBlank(dir) {
  assert.deepEqual(await readdir(dir), ["index.html"], `${dir}: only the blank route may be emitted`);
  const html = await readFile(path.join(dir, "index.html"), "utf8");
  assert.match(html, /<body>\s*<\/body>/u, `${dir}: body must remain empty`);
  assert.doesNotMatch(html, /<(?:script|style|link|iframe|img|object)\b/iu, `${dir}: no content or UI assets`);
  assert.match(html, /<meta name="robots" content="noindex">/u, `${dir}: blank route must not be indexed`);
  return html;
}

const blank = await checkBlank(outDir);
const homePath = path.join(repoRoot, "scripts", "home-site", "public", "index.html");
const home = await readFile(homePath, "utf8");
for (const match of home.matchAll(/href="(?<url>\/docs(?:\/[^"#?]*)?)/gu)) {
  assert.ok(["/docs", "/docs/"].includes(match.groups.url), `landing page links to removed docs: ${match.groups.url}`);
}

try {
  await access(siteDir);
} catch (error) {
  if (error.code !== "ENOENT") throw error;
  console.log("docs-site smoke: blank route and landing links OK");
  process.exit(0);
}
assert.equal(await checkBlank(path.join(siteDir, "docs")), blank, "bundled docs must match the blank route");
assert.equal(await readFile(path.join(siteDir, "index.html"), "utf8"), home, "landing page must be preserved");
await access(path.join(siteDir, "_headers"));
console.log("docs-site smoke: blank route, bundle and landing links OK");
