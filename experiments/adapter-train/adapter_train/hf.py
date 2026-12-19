"""Fetch only training and optional validation files from one dataset commit."""
from __future__ import annotations

import hashlib
import json
import os
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable, Mapping
from pathlib import Path
from typing import Protocol, TypedDict

from adapter_train import config, dataset

MANIFEST = "manifest.json"
FILES = {"train": "train.jsonl.zst", "val": "val.jsonl.zst"}  # the test split is not here, on purpose
TOKEN_ENV = "HF_TOKEN"
SECRET_ENV = "HF_TOKEN_SECRET_ID"  # AWS: the id (name or ARN) of a Secrets Manager secret holding the token; the request carries this, never the token
MAX_MANIFEST_KEPT = 1 << 16  # a manifest bigger than this is hashed, not copied into the run record


def parse(ref: str) -> tuple[str, str]:
    if not isinstance(ref, str) or not ref.startswith("hf://datasets/"):
        raise config.ConfigError("data.hf must look like hf://datasets/<owner>/<repo>@<revision>")
    repo, _, revision = ref.removeprefix("hf://datasets/").partition("@")
    if not dataset.REPO_ID.fullmatch(repo) or not (dataset.valid_tag(revision) or config.SHA.fullmatch(revision)):
        raise config.ConfigError("data.hf needs a repository pinned to a tag or commit")
    return repo, revision


def _resolve_tag(repo: str, tag: str) -> str:
    import huggingface_hub

    refs = huggingface_hub.HfApi(token=token() or False).list_repo_refs(repo, repo_type="dataset")
    for ref in refs.tags:
        if ref.name == tag and config.SHA.fullmatch(ref.target_commit):
            return ref.target_commit
    raise config.ConfigError(f"{repo}@{tag} is not a dataset tag")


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


class Source(TypedDict):
    repo: str
    revision: str
    commit: str | None
    manifest_sha256: str
    manifest: dataset.Manifest | None
    files: dict[str, str]


class Version(TypedDict):
    paths: dict[str, Path]
    source: Source


def fetch_version(ref: str, dest: str | Path, *, with_val: bool = True, fetch: Fetch | None = None) -> Version:
    repo, revision = parse(ref)
    commit = revision if config.SHA.fullmatch(revision) else None
    if fetch is None:
        commit = commit or _resolve_tag(repo, revision)
        fetch = https_fetch
    dest = Path(dest)
    manifest_path = dest / MANIFEST
    fetch(repo, commit or revision, MANIFEST, manifest_path)
    raw = manifest_path.read_bytes()
    manifest = dataset.manifest(raw, "train")
    paths = {}
    for key in ("train", "val") if with_val else ("train",):
        remote = FILES[key]
        paths[key] = dest / remote
        fetch(repo, commit or revision, remote, paths[key])
        dataset.verify(paths[key], manifest["file_blake3"][remote])
    source: Source = {
        "repo": repo, "revision": revision, "commit": commit,
        "manifest_sha256": hashlib.sha256(raw).hexdigest(),
        "manifest": manifest if len(raw) <= MAX_MANIFEST_KEPT else None,
        "files": {key: FILES[key] for key in paths},
    }
    return {"paths": paths, "source": source}
