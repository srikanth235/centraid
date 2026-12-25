#!/usr/bin/env node
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import { headers } from "./assemble.mjs";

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
assert.equal(await checkBlank(path.join(siteDir, "docs")), blank, "bundled docs must match the blank route");
assert.equal(await readFile(path.join(siteDir, "_headers"), "utf8"), headers, "deployment headers must match");

const publicDir = path.join(repoRoot, "scripts", "home-site", "public");
const home = await readFile(path.join(siteDir, "index.html"), "utf8");
assert.equal(home, await readFile(path.join(publicDir, "index.html"), "utf8"), "landing page must be preserved");

const root = new URL("https://centraid.org/");
const checked = new Set();
async function checkLink(reference, base) {
  const url = new URL(reference, base);
  assert.equal(url.protocol, "https:", `unexpected link scheme in ${reference}`);
  if (url.origin !== root.origin) return;
  const { pathname, hash } = url;
  if (pathname === "/") {
    if (hash) assert.ok(home.includes(`id="${hash.slice(1)}"`), `missing target ${hash}`);
    return;
  }
  if (pathname === "/docs" || pathname === "/docs/") return;
  assert.ok(pathname.startsWith("/assets/"), `unexpected local route: ${pathname}`);
  if (checked.has(pathname)) return;
  checked.add(pathname);
  const deployed = await readFile(path.join(siteDir, pathname));
  const source = await readFile(path.join(publicDir, pathname));
  assert.ok(deployed.length && deployed.equals(source), `missing or stale asset: ${pathname}`);
  if (pathname.endsWith(".css")) {
    for (const match of deployed.toString("utf8").matchAll(/url\(\s*["']?([^"'\s)]+)["']?\s*\)/gu)) {
      await checkLink(match[1], url);
    }
  }
}

for (const match of home.matchAll(/\b(?:href|src)=["']([^"']+)["']|content=["'](https:\/\/centraid\.dev\/[^"']*)["']/gu)) {
  await checkLink(match[1] ?? match[2], root);
}
console.log(`docs-site smoke: blank route, deployed headers, links and ${checked.size} assets OK`);
