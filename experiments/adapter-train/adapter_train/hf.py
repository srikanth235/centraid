"""A data version on the private Hugging Face dataset repo, pinned to a revision: `hf://datasets/<owner>/<repo>@<revision>`.

    hf://datasets/srikanth235/centraid-assist-data@v0

One tag per data version (`cargo run -p centraid-datagen -- build --version v0`, published by `scripts/publish_dataset.py`). The data repo holds
`manifest.json`, `train.jsonl.zst`, `val.jsonl.zst`, and `val.inputs.jsonl.zst` at the repo root.
The test split lives in a second, held-out repo this module never names. **ONLY `train` AND `val` ARE EVER REQUESTED.**
The test split is not in this repo and is never fetched (`FILES` has no other keys, and a test asserts the fetcher is never asked for it).

The revision is pinned: a moving branch (`main`, `master`, `HEAD`) is refused. The token is read from `HF_TOKEN` (the platform's secret
mechanism) inside `https_fetch` and nowhere else; it is never in the job file, a log line, an exception message or the run record.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable, Mapping
from pathlib import Path
from typing import Protocol

from adapter_train.config import ConfigError

REF = re.compile(r"^hf://datasets/([A-Za-z0-9][\w.-]*/[A-Za-z0-9][\w.-]*)@([A-Za-z0-9][\w./-]*)$")
MOVING = {"main", "master", "HEAD", "refs/heads/main"}
MANIFEST = "manifest.json"
FILES = {"train": "train.jsonl.zst", "val": "val.jsonl.zst"}  # the test split is not here, on purpose
TOKEN_ENV = "HF_TOKEN"
SECRET_ENV = "HF_TOKEN_SECRET_ID"  # AWS: the id (name or ARN) of a Secrets Manager secret holding the token; the request carries this, never the token
MAX_MANIFEST_KEPT = 1 << 16  # a manifest bigger than this is hashed, not copied into the run record


def parse(ref: str) -> tuple[str, str]:
    """`(repo, revision)` of a reference; ConfigError when it is not one or its revision moves."""
    m = REF.match(ref or "")
    if not m:
        raise ConfigError("data.hf must look like hf://datasets/<owner>/<repo>@<revision>, got %r" % (ref,))
    repo, revision = m.groups()
    if revision in MOVING:
        raise ConfigError("data.hf: revision %r moves; pin a data version's tag or commit" % revision)
    return repo, revision


class SecretClient(Protocol):
    def get_secret_value(self, *, SecretId: str) -> Mapping[str, str]: ...


def token(env: Mapping[str, str] | None = None, secrets_client: SecretClient | None = None) -> str:
    """The Hugging Face token, or "" when there is none. `HF_TOKEN` in the environment wins (Modal and GCP inject it as a secret); else, on AWS,
    the secret named by `HF_TOKEN_SECRET_ID` is read from Secrets Manager with the job's own role: SageMaker's `Environment` is shown in
    plain by DescribeTrainingJob, so the token itself is never put there. The only function that reads either; never logged."""
    env = os.environ if env is None else env
    direct = env.get(TOKEN_ENV, "").strip()
    if direct:
        return direct
    secret_id = env.get(SECRET_ENV, "").strip()
    if not secret_id:
        return ""
    if secrets_client is None:
        import boto3  # noqa: PLC0415 - only a job that names a secret needs the SDK

        secrets_client = boto3.client("secretsmanager")
    try:
        value = secrets_client.get_secret_value(SecretId=secret_id)["SecretString"].strip()
    except Exception as e:  # noqa: BLE001 - the SDK's errors can quote the request; name the secret and the error class only
        raise OSError("could not read the Hugging Face token from the secret %s (%s)" % (secret_id, type(e).__name__)) from None
    if value.startswith("{"):  # a console-made secret is often {"HF_TOKEN": "..."}
        value = str(json.loads(value).get(TOKEN_ENV, "")).strip()
    return value


Fetch = Callable[[str, str, str, Path], None]


def https_fetch(repo: str, revision: str, path: str, dest: str | Path) -> None:
    """Download one file of a dataset repo at a revision. The token goes in a header and nowhere else."""
    url = "https://huggingface.co/datasets/%s/resolve/%s/%s" % (repo, urllib.parse.quote(revision, safe=""), path)
    request = urllib.request.Request(url)
    token_value = token()
    if token_value:
        request.add_unredirected_header("Authorization", "Bearer " + token_value)
    Path(dest).parent.mkdir(parents=True, exist_ok=True)
    try:
        with urllib.request.urlopen(request, timeout=120) as response, open(dest, "wb") as out:  # noqa: S310 - https, fixed host
            for chunk in iter(lambda: response.read(1 << 20), b""):
                out.write(chunk)
    except urllib.error.HTTPError as e:
        # The status and the file, never the request: its headers hold the token.
        raise OSError("huggingface.co answered %d for %s@%s:%s%s" % (e.code, repo, revision, path,
                                                                 "" if token_value else " (no %s or %s is set)" % (TOKEN_ENV, SECRET_ENV))) from None


def local_fetch(root: str | Path) -> Fetch:
    """A `fetch` over a directory in the repo's layout: the same code path, offline."""
    root = Path(root)

    def fetch(repo: str, revision: str, path: str, dest: Path) -> None:
        src = root / path
        if not src.is_file():
            raise OSError("no %s in %s" % (path, root))
        Path(dest).parent.mkdir(parents=True, exist_ok=True)
        Path(dest).write_bytes(src.read_bytes())

    return fetch


def _verify_blake3(path: Path, expected: str | None) -> None:
    if not expected:
        return
    try:
        import blake3  # noqa: PLC0415
    except ImportError:
        return
    h = blake3.blake3()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    actual = h.hexdigest()
    if actual != expected:
        raise ConfigError("%s: blake3 mismatch (manifest %s, got %s)" % (path.name, expected, actual))


def fetch_version(ref: str, dest: str | Path, *, with_val: bool = True, fetch: Fetch = https_fetch) -> dict:
    """Fetch the manifest and the train (and val) file of the version `ref` names into `dest`.

    Returns `{"paths": {"train": Path, "val": Path}, "source": {...}}`; `source` is what the run record keeps: the repo, the revision, the
    manifest's own sha256 and the manifest itself (its hashes are the version's), and the path each file was read from."""
    repo, revision = parse(ref)
    dest = Path(dest)
    manifest_path = dest / MANIFEST
    fetch(repo, revision, MANIFEST, manifest_path)
    raw = manifest_path.read_bytes()
    try:
        manifest = json.loads(raw)
    except json.JSONDecodeError as e:
        raise ConfigError("%s@%s: manifest.json is not JSON: %s" % (repo, revision, e)) from e
    expected_hashes = manifest.get("file_blake3") if isinstance(manifest, dict) else None
    paths = {}
    for key in ("train", "val") if with_val else ("train",):
        remote = FILES[key]
        paths[key] = dest / remote
        fetch(repo, revision, remote, paths[key])
        if isinstance(expected_hashes, dict):
            _verify_blake3(paths[key], expected_hashes.get(remote))
    source = {"repo": repo, "revision": revision, "manifest_sha256": hashlib.sha256(raw).hexdigest(),
              "manifest": manifest if len(raw) <= MAX_MANIFEST_KEPT else None, "files": {k: FILES[k] for k in paths}}
    return {"paths": paths, "source": source}
