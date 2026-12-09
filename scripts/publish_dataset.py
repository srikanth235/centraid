#!/usr/bin/env python3
"""Publish a verified Centraid Assist dataset to isolated Hugging Face repos.

Splits are strictly isolated:
  - train + val + train/val images + manifest.json -> srikanth235/centraid-assist-data@<tag>
  - test + test images + manifest.json             -> srikanth235/centraid-assist-heldout@<tag>

Credentials are read strictly from HF_TOKEN in the environment and never written to disk or logs.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import tempfile
from pathlib import Path

DATA_REPO_DEFAULT = "srikanth235/centraid-assist-data"
HELDOUT_REPO_DEFAULT = "srikanth235/centraid-assist-heldout"
MOVING_REFS = {"main", "master", "HEAD", "refs/heads/main", "refs/heads/master"}
TAG_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$")
TOKEN_ENV = "HF_TOKEN"


class PublishError(ValueError):
    """Raised when dataset validation, tag immutability, or split isolation fails."""


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def validate_tag(tag: str) -> str:
    tag = (tag or "").strip()
    if not tag or tag in MOVING_REFS or not TAG_RE.fullmatch(tag):
        raise PublishError(f"tag must be an immutable version tag (got {tag!r})")
    return tag


def load_and_validate_dataset(in_dir: Path) -> dict:
    manifest_path = in_dir / "manifest.json"
    if not manifest_path.is_file():
        raise PublishError(f"missing manifest.json in {in_dir}")
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        raise PublishError(f"invalid manifest.json: {exc}") from exc

    for key in ("version", "protocol_hash", "catalog_hash", "split_counts"):
        if not manifest.get(key):
            raise PublishError(f"manifest.json missing required field {key!r}")

    required_files = [
        "train.jsonl",
        "val.jsonl",
        "test.jsonl",
        "train.inputs.jsonl",
        "val.inputs.jsonl",
        "test.inputs.jsonl",
    ]
    for name in required_files:
        path = in_dir / name
        if not path.is_file():
            raise PublishError(f"missing required split file: {name}")

    expected_sha256 = manifest.get("file_sha256") or {}
    for name, expected in expected_sha256.items():
        target = in_dir / name
        if not target.is_file():
            raise PublishError(f"manifest.file_sha256 references missing file: {name}")
        actual = sha256_file(target)
        if actual != expected:
            raise PublishError(
                f"sha256 mismatch for {name}: expected {expected}, got {actual}"
            )

    return manifest


def collect_split_images(in_dir: Path, prefixes: tuple[str, ...]) -> list[Path]:
    images_dir = in_dir / "images"
    if not images_dir.is_dir():
        return []
    found = []
    for path in sorted(images_dir.rglob("*.png")):
        if any(path.name.startswith(prefix) for prefix in prefixes):
            found.append(path)
    return found


def build_publish_plan(
    in_dir: Path,
    tag: str,
    data_repo: str = DATA_REPO_DEFAULT,
    heldout_repo: str = HELDOUT_REPO_DEFAULT,
) -> dict:
    tag = validate_tag(tag)
    manifest = load_and_validate_dataset(in_dir)

    train_val_images = collect_split_images(in_dir, ("train_", "val_"))
    test_images = collect_split_images(in_dir, ("test_",))

    data_files = [
        {"local": "manifest.json", "remote": "manifest.json", "compress_zst": False},
        {"local": "train.jsonl", "remote": "data/train.jsonl.zst", "compress_zst": True},
        {"local": "val.jsonl", "remote": "data/val.jsonl.zst", "compress_zst": True},
        {"local": "train.inputs.jsonl", "remote": "data/train.inputs.jsonl", "compress_zst": False},
        {"local": "val.inputs.jsonl", "remote": "data/val.inputs.jsonl", "compress_zst": False},
    ]
    for img in train_val_images:
        rel = img.relative_to(in_dir).as_posix()
        data_files.append({"local": rel, "remote": rel, "compress_zst": False})

    heldout_files = [
        {"local": "manifest.json", "remote": "manifest.json", "compress_zst": False},
        {"local": "test.jsonl", "remote": "data/test.jsonl.zst", "compress_zst": True},
        {"local": "test.inputs.jsonl", "remote": "data/test.inputs.jsonl", "compress_zst": False},
    ]
    for img in test_images:
        rel = img.relative_to(in_dir).as_posix()
        heldout_files.append({"local": rel, "remote": rel, "compress_zst": False})

    for entry in data_files:
        name_lower = f"{entry['local']} {entry['remote']}".lower()
        if "test_" in name_lower or "test.jsonl" in name_lower or "test.inputs" in name_lower:
            raise PublishError(f"held-out test artifact leaked into data repo plan: {entry}")

    return {
        "tag": tag,
        "version": manifest["version"],
        "protocol_hash": manifest["protocol_hash"],
        "catalog_hash": manifest["catalog_hash"],
        "split_counts": manifest["split_counts"],
        "repos": {
            "data": {
                "repo_id": data_repo,
                "ref": f"hf://datasets/{data_repo}@{tag}",
                "file_count": len(data_files),
                "image_count": len(train_val_images),
                "files": data_files,
            },
            "heldout": {
                "repo_id": heldout_repo,
                "ref": f"hf://datasets/{heldout_repo}@{tag}",
                "file_count": len(heldout_files),
                "image_count": len(test_images),
                "files": heldout_files,
            },
        },
    }


def _stage_tree(in_dir: Path, files: list[dict], stage_dir: Path) -> None:
    zstd_mod = None
    for entry in files:
        src = in_dir / entry["local"]
        dst = stage_dir / entry["remote"]
        dst.parent.mkdir(parents=True, exist_ok=True)
        if entry["compress_zst"]:
            if zstd_mod is None:
                import zstandard as zstd_mod
            cctx = zstd_mod.ZstdCompressor(level=3)
            with open(src, "rb") as fin, open(dst, "wb") as fout:
                cctx.copy_stream(fin, fout)
        else:
            dst.write_bytes(src.read_bytes())


def _tag_exists(api, repo_id: str, tag: str) -> bool:
    refs = api.list_repo_refs(repo_id=repo_id, repo_type="dataset")
    return any(t.name == tag for t in getattr(refs, "tags", ()))


def publish_to_hf(in_dir: Path, plan: dict, api=None) -> None:
    token = os.environ.get(TOKEN_ENV, "").strip()
    if api is None:
        if not token:
            raise PublishError(f"{TOKEN_ENV} environment variable is required to publish")
        from huggingface_hub import HfApi

        api = HfApi(token=token)

    tag = plan["tag"]
    for key in ("data", "heldout"):
        repo_id = plan["repos"][key]["repo_id"]
        if _tag_exists(api, repo_id, tag):
            raise PublishError(
                f"immutable tag {tag!r} already exists on {repo_id}; refusing to overwrite"
            )

    for key in ("data", "heldout"):
        spec = plan["repos"][key]
        repo_id = spec["repo_id"]
        with tempfile.TemporaryDirectory(prefix=f"centraid-publish-{key}-") as tmp:
            stage = Path(tmp)
            _stage_tree(in_dir, spec["files"], stage)
            api.upload_folder(
                folder_path=str(stage),
                repo_id=repo_id,
                repo_type="dataset",
                commit_message=f"publish {key} split {tag}",
            )
            api.create_tag(repo_id=repo_id, tag=tag, repo_type="dataset")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Publish a verified Centraid Assist dataset to isolated Hugging Face repos."
    )
    parser.add_argument("--in", dest="in_dir", required=True, type=Path, help="dataset directory")
    parser.add_argument("--tag", required=True, help="immutable version tag (e.g. v0.1)")
    parser.add_argument("--data-repo", default=DATA_REPO_DEFAULT)
    parser.add_argument("--heldout-repo", default=HELDOUT_REPO_DEFAULT)
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="validate manifest and print the split-isolated publish plan without contacting HF",
    )
    args = parser.parse_args(argv)

    try:
        plan = build_publish_plan(
            args.in_dir,
            args.tag,
            data_repo=args.data_repo,
            heldout_repo=args.heldout_repo,
        )
        if not args.dry_run:
            publish_to_hf(args.in_dir, plan)
    except PublishError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    output = {
        "dry_run": args.dry_run,
        "tag": plan["tag"],
        "version": plan["version"],
        "protocol_hash": plan["protocol_hash"],
        "catalog_hash": plan["catalog_hash"],
        "split_counts": plan["split_counts"],
        "repos": {
            key: {
                "repo_id": spec["repo_id"],
                "ref": spec["ref"],
                "file_count": spec["file_count"],
                "image_count": spec["image_count"],
            }
            for key, spec in plan["repos"].items()
        },
    }
    print(json.dumps(output, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
