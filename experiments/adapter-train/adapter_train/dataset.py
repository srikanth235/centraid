"""The two repository layouts emitted by centraid-datagen."""
from __future__ import annotations

import hashlib
import json
import pathlib
import re
from typing import TypedDict

from adapter_train import config

SPLITS = {"train": {"train", "val"}, "heldout": {"test"}}
FILES = {
    "train": {"train.jsonl.zst", "val.jsonl.zst", "val.inputs.jsonl.zst"},
    "heldout": {"test.jsonl.zst", "test.inputs.jsonl.zst"},
}
REPO_ID = re.compile(r"[A-Za-z0-9][\w.-]*/[A-Za-z0-9][\w.-]*", re.ASCII)


class Manifest(TypedDict):
    repo: str
    version: str
    git_commit: str
    protocol_hash: str
    catalog_hash: str
    master_seed: int
    split_counts: dict[str, int]
    slice_counts: dict[str, int]
    file_blake3: dict[str, str]


def valid_tag(tag: str) -> bool:
    return (bool(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,62}", tag))
            and tag not in {"main", "master", "HEAD"} and not config.SHA.fullmatch(tag)
            and ".." not in tag and not tag.endswith((".", ".lock")))


def manifest(raw: bytes, repo: str) -> Manifest:
    try:
        data = json.loads(raw)
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        raise config.ConfigError("manifest.json is not JSON") from exc
    if not isinstance(data, dict) or data.get("repo") != repo:
        raise config.ConfigError(f"expected a {repo} manifest")
    if data.keys() != Manifest.__required_keys__:
        raise config.ConfigError("unexpected or missing manifest fields")
    for field in ("version", "git_commit"):
        if not isinstance(data.get(field), str) or not data[field].strip():
            raise config.ConfigError(f"manifest.json requires {field}")
    seed = data.get("master_seed")
    if type(seed) is not int or not 0 <= seed < 2**64:
        raise config.ConfigError("invalid manifest master_seed")
    for field in ("split_counts", "slice_counts"):
        counts = data.get(field)
        if not isinstance(counts, dict) or not counts or any(type(n) is not int or n < 0 for n in counts.values()):
            raise config.ConfigError(f"invalid manifest {field}")
    if data["split_counts"].keys() != SPLITS[repo]:
        raise config.ConfigError(f"unexpected splits in {repo} manifest")
    hashes = data.get("file_blake3")
    if not isinstance(hashes, dict) or hashes.keys() != FILES[repo]:
        raise config.ConfigError(f"file_blake3 must cover exactly the {repo} files")
    for digest in (data.get("protocol_hash"), data.get("catalog_hash"), *hashes.values()):
        if not isinstance(digest, str) or not config.HEX64.fullmatch(digest):
            raise config.ConfigError("invalid manifest digest")
    return data


def verify(path: pathlib.Path, expected: str) -> None:
    try:
        import blake3
    except ImportError as exc:
        raise config.ConfigError("dataset verification requires blake3 from the trainer requirements") from exc
    with path.open("rb") as source:
        if hashlib.file_digest(source, blake3.blake3).hexdigest() != expected:
            raise config.ConfigError(f"{path.name}: BLAKE3 mismatch")
