"""Record the inputs and outcome of a training run in outputs/run.json."""
from __future__ import annotations

import hashlib
import json
import os
import platform
import subprocess
from importlib import metadata
from pathlib import Path
from typing import NotRequired, TypedDict

from adapter_train import config, hf

SCHEMA = 1
PACKAGES = ("torch", "transformers", "peft", "safetensors", "tokenizers", "blake3", "zstandard", "numpy", "boto3", "google-cloud-storage")


class DataEntry(TypedDict):
    uri: str
    sha256: str
    bytes: int


class RunRecord(TypedDict):
    schema: int
    name: str
    git_commit: str
    job_sha256: str
    base: dict[str, str | None]
    lora: dict[str, int | float | list[str]]
    data: dict[str, DataEntry]
    data_source: hf.Source | None
    seed: int
    device: str
    python: str
    packages: dict[str, str | None]
    resumed_from_step: int | None
    steps_done: NotRequired[int]
    metrics: NotRequired[dict[str, float | int | None]]
    adapter_files: NotRequired[dict[str, str]]


def sha256_file(path: str | Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def package_versions() -> dict[str, str | None]:
    out = {}
    for name in PACKAGES:
        try:
            out[name] = metadata.version(name)
        except metadata.PackageNotFoundError:
            out[name] = None
    return out


def git_commit(repo: str | Path | None = None) -> str:
    env = os.environ.get("CENTRAID_GIT_COMMIT", "").strip()
    if env:
        return env
    try:
        out = subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=repo or Path(__file__).resolve().parent,
            capture_output=True, encoding="utf-8", check=True,
        )
        return out.stdout.strip() or "unknown"
    except (OSError, subprocess.CalledProcessError):
        return "unknown"


def data_entry(uri: str, path: str | Path) -> DataEntry:
    return {"uri": uri, "sha256": sha256_file(path), "bytes": Path(path).stat().st_size}


def build(
    job: config.Job, *, data: dict[str, DataEntry], resumed_from: int | None, device: str,
    repo: str | Path | None = None, data_source: hf.Source | None = None, gguf_sha256: str | None = None,
) -> RunRecord:
    """The record at the start of a run. `data` maps `train` (and `val`) to `data_entry` results; `data_source` is `hf.fetch_version`'s
    `source` (repo, revision, the manifest and its hash) when the data came from the Hugging Face dataset."""
    return {
        "schema": SCHEMA,
        "name": job.name,
        "git_commit": git_commit(repo),
        "job_sha256": job.digest(),
        "base": {"model": job.base_model, "revision": job.base_revision, "weights": job.base_weights,
                 "gguf": job.base_gguf, "gguf_sha256": gguf_sha256},
        "lora": {"rank": job.lora.rank, "alpha": job.lora.alpha, "dropout": job.lora.dropout, "targets": list(job.lora.targets)},
        "data": data,
        "data_source": data_source,
        "seed": job.schedule.seed,
        "device": device,
        "python": platform.python_version(),
        "packages": package_versions(),
        "resumed_from_step": resumed_from,
    }


def finish(
    record: RunRecord, *, steps: int, metrics: dict[str, float | int | None], adapter_files: dict[str, str],
) -> RunRecord:
    """The record at the end: the steps done, the held-out numbers, and the hash of each file the run wrote."""
    return {**record, "steps_done": steps, "metrics": metrics, "adapter_files": adapter_files}


def dumps(record: RunRecord) -> str:
    return json.dumps(record, indent=1, sort_keys=True) + "\n"
