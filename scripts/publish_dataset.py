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
import shutil
import sys
import tempfile
from pathlib import Path
from typing import TYPE_CHECKING, TypedDict

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "experiments" / "adapter-train"))
from adapter_train import config, dataset  # noqa: E402

if TYPE_CHECKING:
    import huggingface_hub

DATA_REPO_DEFAULT = "srikanth235/centraid-assist-data"
HELDOUT_REPO_DEFAULT = "srikanth235/centraid-assist-heldout"
TRAIN_REPO_DIR = "train-repo"
HELDOUT_REPO_DIR = "heldout-repo"
TOKEN_ENV = "HF_TOKEN"


class PublishError(ValueError):
    """A dataset or publication target failed validation."""


class Destination(TypedDict):
    repo_id: str
    ref: str
    folder: str
    file_count: int
    files: list[str]
    manifest: dataset.Manifest


class Plan(TypedDict):
    tag: str
    version: str
    protocol_hash: str
    catalog_hash: str
    split_counts: dict[str, int]
    repos: dict[str, Destination]


def _load_repo_manifest(repo_dir: Path, repo: str) -> dataset.Manifest:
    expected = dataset.FILES[repo] | {"manifest.json"}
    if repo_dir.is_symlink() or not repo_dir.is_dir():
        raise PublishError(f"expected a regular directory at {repo_dir}")
    files = list(repo_dir.iterdir())
    if {p.name for p in files} != expected or any(p.is_symlink() or not p.is_file() for p in files):
        raise PublishError(f"{repo_dir} must contain exactly the regular files {sorted(expected)}")
    try:
        manifest = dataset.manifest((repo_dir / "manifest.json").read_bytes(), repo)
        for name, digest in manifest["file_blake3"].items():
            dataset.verify(repo_dir / name, digest)
    except config.ConfigError as exc:
        raise PublishError(f"{repo_dir}: {exc}") from exc
    return manifest


def _destination(repo_id: str, tag: str, folder: Path, repo: str) -> Destination:
    manifest = _load_repo_manifest(folder, repo)
    files = sorted([*manifest["file_blake3"], "manifest.json"])
    return {"repo_id": repo_id, "ref": f"hf://datasets/{repo_id}@{tag}", "folder": str(folder),
            "file_count": len(files), "files": files, "manifest": manifest}


def build_publish_plan(
    in_dir: Path,
    tag: str,
    data_repo: str = DATA_REPO_DEFAULT,
    heldout_repo: str = HELDOUT_REPO_DEFAULT,
) -> Plan:
    if not dataset.valid_tag(tag):
        raise PublishError("tag must be an immutable dataset version")
    if not all(dataset.REPO_ID.fullmatch(repo) for repo in (data_repo, heldout_repo)):
        raise PublishError("each dataset repository must be an owner/name")
    if data_repo.casefold() == heldout_repo.casefold():
        raise PublishError("training and held-out repositories must be distinct")
    train = _destination(data_repo, tag, in_dir / TRAIN_REPO_DIR, "train")
    heldout = _destination(heldout_repo, tag, in_dir / HELDOUT_REPO_DIR, "heldout")
    first, second = train["manifest"], heldout["manifest"]
    for field in ("version", "protocol_hash", "catalog_hash", "master_seed", "git_commit"):
        if first[field] != second[field]:
            raise PublishError(f"train-repo and heldout-repo manifests disagree on {field!r}")
    return {
        "tag": tag, "version": first["version"], "protocol_hash": first["protocol_hash"],
        "catalog_hash": first["catalog_hash"],
        "split_counts": {**first["split_counts"], **second["split_counts"]},
        "repos": {"data": train, "heldout": heldout},
    }


def publish_to_hf(plan: Plan, api: huggingface_hub.HfApi | None = None) -> None:
    if api is None:
        import huggingface_hub

        token = os.environ.get(TOKEN_ENV, "").strip()
        if not token:
            raise PublishError(f"{TOKEN_ENV} environment variable is required to publish")
        api = huggingface_hub.HfApi(token=token)

    tag = plan["tag"]
    targets = set()
    for spec in plan["repos"].values():
        repo_id = spec["repo_id"]
        api.create_repo(repo_id=repo_id, repo_type="dataset", private=True, exist_ok=True)
        info = api.dataset_info(repo_id)
        if info.private is not True or info.id.casefold() != repo_id.casefold() or info.id.casefold() in targets:
            raise PublishError("expected distinct, private repositories at their canonical names")
        targets.add(info.id.casefold())
        refs = api.list_repo_refs(repo_id=repo_id, repo_type="dataset")
        if any(ref.name == tag for ref in [*refs.tags, *refs.branches]):
            raise PublishError(f"immutable tag {tag!r} already exists or names a branch on {repo_id}")

    # Hash the private snapshot that will be uploaded, even if the source changes after planning.
    with tempfile.TemporaryDirectory() as tmp:
        for key, spec in plan["repos"].items():
            staged = Path(tmp) / key
            staged.mkdir()
            for name in spec["files"]:
                shutil.copyfile(Path(spec["folder"]) / name, staged / name, follow_symlinks=False)
            if _load_repo_manifest(staged, spec["manifest"]["repo"]) != spec["manifest"]:
                raise PublishError(f"{key} manifest changed after validation")
        for key, spec in plan["repos"].items():
            repo_id = spec["repo_id"]
            commit = api.upload_folder(
                folder_path=Path(tmp) / key, repo_id=repo_id, repo_type="dataset",
                allow_patterns=spec["files"], commit_message=f"publish {key} split {tag}",
            )
            api.create_tag(repo_id=repo_id, tag=tag, repo_type="dataset", revision=commit.oid)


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
    except (PublishError, OSError) as exc:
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
