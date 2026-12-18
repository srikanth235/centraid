#!/usr/bin/env python3
"""Publish a verified Centraid Assist dataset to isolated Hugging Face repos.

`centraid-datagen build` emits two self-contained repo directories:
  - <in>/train-repo/   -> srikanth235/centraid-assist-data@<tag>
  - <in>/heldout-repo/ -> srikanth235/centraid-assist-heldout@<tag>

Credentials are read strictly from HF_TOKEN in the environment and never written to disk or logs.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
from pathlib import Path
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import huggingface_hub

DATA_REPO_DEFAULT = "srikanth235/centraid-assist-data"
HELDOUT_REPO_DEFAULT = "srikanth235/centraid-assist-heldout"
TRAIN_REPO_DIR = "train-repo"
HELDOUT_REPO_DIR = "heldout-repo"
MOVING_REFS = {"main", "master", "HEAD", "refs/heads/main", "refs/heads/master"}
TAG_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$")
TOKEN_ENV = "HF_TOKEN"

REQUIRED_FILES = {
    "data": ("manifest.json", "train.jsonl.zst", "val.jsonl.zst", "val.inputs.jsonl.zst"),
    "heldout": ("manifest.json", "test.jsonl.zst", "test.inputs.jsonl.zst"),
}
FORBIDDEN_SUBSTRINGS = {
    "data": ("test",),
    "heldout": ("train", "val"),
}


class PublishError(ValueError):
    """Raised when dataset validation, tag immutability, or split isolation fails."""


def validate_tag(tag: str) -> str:
    tag = (tag or "").strip()
    if not tag or tag in MOVING_REFS or not TAG_RE.fullmatch(tag):
        raise PublishError(f"tag must be an immutable version tag (got {tag!r})")
    return tag


def _blake3_file(path: Path) -> str | None:
    try:
        import blake3  # noqa: PLC0415
    except ImportError:
        return None
    h = blake3.blake3()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _load_repo_manifest(repo_dir: Path, expected_repo: str, key: str) -> tuple[dict, list[str]]:
    manifest_path = repo_dir / "manifest.json"
    if not manifest_path.is_file():
        raise PublishError(f"missing manifest.json in {repo_dir}")
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        raise PublishError(f"invalid {manifest_path}: {exc}") from exc

    if manifest.get("repo") != expected_repo:
        raise PublishError(
            f"{manifest_path}: expected repo={expected_repo!r}, got {manifest.get('repo')!r}"
        )
    for field in ("version", "protocol_hash", "catalog_hash", "split_counts", "file_blake3"):
        if not manifest.get(field):
            raise PublishError(f"{manifest_path}: missing required field {field!r}")

    for name in REQUIRED_FILES[key]:
        if not (repo_dir / name).is_file():
            raise PublishError(f"{repo_dir}: missing required file {name}")

    files = sorted(
        p.relative_to(repo_dir).as_posix() for p in repo_dir.rglob("*") if p.is_file()
    )
    for rel in files:
        lower = rel.lower()
        for forbidden in FORBIDDEN_SUBSTRINGS[key]:
            if forbidden in lower:
                raise PublishError(
                    f"split isolation violation in {repo_dir}: unexpected file {rel}"
                )

    for name, expected in manifest["file_blake3"].items():
        target = repo_dir / name
        if not target.is_file():
            raise PublishError(f"{manifest_path}: file_blake3 references missing file {name}")
        actual = _blake3_file(target)
        if actual is not None and actual != expected:
            raise PublishError(
                f"{repo_dir / name}: blake3 mismatch (expected {expected}, got {actual})"
            )

    return manifest, files


def build_publish_plan(
    in_dir: Path,
    tag: str,
    data_repo: str = DATA_REPO_DEFAULT,
    heldout_repo: str = HELDOUT_REPO_DEFAULT,
) -> dict:
    tag = validate_tag(tag)
    train_dir = in_dir / TRAIN_REPO_DIR
    heldout_dir = in_dir / HELDOUT_REPO_DIR

    train_manifest, train_files = _load_repo_manifest(train_dir, "train", "data")
    heldout_manifest, heldout_files = _load_repo_manifest(heldout_dir, "heldout", "heldout")

    for field in ("version", "protocol_hash", "catalog_hash", "master_seed"):
        if train_manifest.get(field) != heldout_manifest.get(field):
            raise PublishError(
                f"train-repo and heldout-repo manifests disagree on {field!r}"
            )

    split_counts = {**train_manifest["split_counts"], **heldout_manifest["split_counts"]}
    return {
        "tag": tag,
        "version": train_manifest["version"],
        "protocol_hash": train_manifest["protocol_hash"],
        "catalog_hash": train_manifest["catalog_hash"],
        "split_counts": split_counts,
        "repos": {
            "data": {
                "repo_id": data_repo,
                "ref": f"hf://datasets/{data_repo}@{tag}",
                "folder": str(train_dir),
                "file_count": len(train_files),
                "files": train_files,
            },
            "heldout": {
                "repo_id": heldout_repo,
                "ref": f"hf://datasets/{heldout_repo}@{tag}",
                "folder": str(heldout_dir),
                "file_count": len(heldout_files),
                "files": heldout_files,
            },
        },
    }


def _tag_exists(api: huggingface_hub.HfApi, repo_id: str, tag: str) -> bool:
    refs = api.list_repo_refs(repo_id=repo_id, repo_type="dataset")
    return any(t.name == tag for t in getattr(refs, "tags", ()))


def publish_to_hf(plan: dict, api: huggingface_hub.HfApi | None = None) -> None:
    token = os.environ.get(TOKEN_ENV, "").strip()
    if api is None:
        if not token:
            raise PublishError(f"{TOKEN_ENV} environment variable is required to publish")
        from huggingface_hub import HfApi

        api = HfApi(token=token)

    tag = plan["tag"]
    for key in ("data", "heldout"):
        repo_id = plan["repos"][key]["repo_id"]
        api.create_repo(repo_id=repo_id, repo_type="dataset", private=True, exist_ok=True)
        if _tag_exists(api, repo_id, tag):
            raise PublishError(
                f"immutable tag {tag!r} already exists on {repo_id}; refusing to overwrite"
            )

    for key in ("data", "heldout"):
        spec = plan["repos"][key]
        repo_id = spec["repo_id"]
        api.upload_folder(
            folder_path=spec["folder"],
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
    parser.add_argument("--tag", required=True, help="immutable version tag (e.g. v0)")
    parser.add_argument("--data-repo", default=DATA_REPO_DEFAULT)
    parser.add_argument("--heldout-repo", default=HELDOUT_REPO_DEFAULT)
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="validate manifests and print the split-isolated publish plan without contacting HF",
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
            publish_to_hf(plan)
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
                "files": spec["files"],
            }
            for key, spec in plan["repos"].items()
        },
    }
    print(json.dumps(output, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
