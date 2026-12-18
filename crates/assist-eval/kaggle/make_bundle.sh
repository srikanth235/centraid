#!/usr/bin/env bash
# Package a clean, committed checkout for private evaluation. Nothing is uploaded.
set -euo pipefail
root="$(git rev-parse --show-toplevel)"
git -C "$root" diff --quiet HEAD || { echo "Commit changes before packaging HEAD." >&2; exit 1; }
python3 - "$root" "$@" <<'PY'
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
from urllib.parse import urlsplit

root = Path(sys.argv[1])
parser = argparse.ArgumentParser(prog="make_bundle.sh")
parser.add_argument("out", type=Path)
parser.add_argument("owner")
parser.add_argument("--tag", required=True)
parser.add_argument("--val-blake3", required=True)
parser.add_argument("--inputs-blake3", required=True)
adapter = parser.add_mutually_exclusive_group()
adapter.add_argument("--adapter", type=Path)
adapter.add_argument("--adapter-url")
parser.add_argument("--adapter-sha256")
args = parser.parse_args(sys.argv[2:])
if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,62}", args.tag) or args.tag in {"main", "master", "HEAD"}:
    parser.error("pin an immutable dataset tag")
if bool(args.adapter_url) != bool(args.adapter_sha256):
    parser.error("supply --adapter-url and --adapter-sha256 together")
if args.adapter_url:
    url = urlsplit(args.adapter_url)
    if url.scheme != "https" or not url.hostname or url.username is not None or url.query or url.fragment:
        parser.error("use a public HTTPS adapter URL without credentials")
for digest in [args.val_blake3, args.inputs_blake3, args.adapter_sha256]:
    if digest is not None and not re.fullmatch("[0-9a-f]{64}", digest):
        parser.error("hashes must be 64 lowercase hexadecimal digits")

out = args.out.resolve()
out.mkdir(parents=True, exist_ok=True)
if any(out.iterdir()):
    parser.error("use an empty output directory for the private evaluation kit")
commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, encoding="utf-8").strip()
archive = out / "src.tar.gz"
subprocess.run(["git", "archive", "--format=tar.gz", "-o", archive, commit], cwd=root, check=True)
with archive.open("rb") as source:
    kit = {
        "commit": commit,
        "source_sha256": hashlib.file_digest(source, "sha256").hexdigest(),
        "tag": args.tag,
        "file_blake3": {"val.jsonl.zst": args.val_blake3, "val.inputs.jsonl.zst": args.inputs_blake3},
    }
if args.adapter:
    local = out / "adapter.gguf"
    shutil.copyfile(args.adapter, local)
    with local.open("rb") as weights:
        kit["adapter"] = {"sha256": hashlib.file_digest(weights, "sha256").hexdigest()}
elif args.adapter_url:
    kit["adapter"] = {"url": args.adapter_url, "sha256": args.adapter_sha256}
name = "centraid-assist-eval-input"
metadata = {"title": name, "id": f"{args.owner}/{name}", "licenses": [{"name": "other"}]}
for filename, record in [("kit.json", kit), ("dataset-metadata.json", metadata)]:
    (out / filename).write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
print(f"Private evaluation input ready in {out}")
PY
