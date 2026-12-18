#!/usr/bin/env node
import { cp, mkdir, rm, writeFile } from "node:fs/promises";
import path from "node:path";

const repoRoot = path.join(import.meta.dirname, "..", "..");
const siteDir = path.join(repoRoot, "dist", "site");
export const headers = `/*
  Cache-Control: public, max-age=300, s-maxage=300, stale-while-revalidate=60
  X-Content-Type-Options: nosniff
  Referrer-Policy: strict-origin-when-cross-origin
`;

if (import.meta.main) {
  await rm(siteDir, { recursive: true, force: true });
  await mkdir(siteDir, { recursive: true });
  await cp(path.join(repoRoot, "scripts", "home-site", "public"), siteDir, { recursive: true });
  await cp(path.join(repoRoot, "dist", "docs-site"), path.join(siteDir, "docs"), { recursive: true });
  await writeFile(path.join(siteDir, "_headers"), headers, "utf8");
}
