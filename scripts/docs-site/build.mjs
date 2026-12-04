#!/usr/bin/env node
import { copyFile, mkdir, rm } from "node:fs/promises";
import path from "node:path";

const repoRoot = path.join(import.meta.dirname, "..", "..");
const outDir = path.join(repoRoot, "dist", "docs-site");

await rm(outDir, { recursive: true, force: true });
await mkdir(outDir, { recursive: true });
await copyFile(path.join(import.meta.dirname, "index.html"), path.join(outDir, "index.html"));
