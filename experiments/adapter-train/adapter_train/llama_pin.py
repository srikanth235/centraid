"""The llama.cpp tree the phone's engine is built from, and the refusal of any other: the one pin the export step converts with.

The phone's engine is `llama-cpp-2 =0.1.161` (crates/assist-llama), which vendors llama.cpp as `llama-cpp-sys-2 0.1.161`. A GGUF is read by the
code that wrote its architecture's tensors, so the converter that writes the adapter file must be the one of the SAME llama.cpp tree:
`LLAMA_CPP_COMMIT`. The commit is the `llama.cpp` submodule pinned by `utilityai/llama-cpp-rs` at `e7af607eb` (`llama-cpp-sys-2 0.1.161`):
`d81235049` of 2026-10-05 ("llama.cpp : bump version to 0.6.0 (#29997)"). Upgrading the crate means updating the constant here; `check_tree`
refuses any other checkout. The tree is `$LLAMA_CPP_DIR` or `~/.cache/centraid/llama.cpp`: missing, `ensure_tree` clones it (blobless) from
`LLAMA_CPP_REPO` and checks out the commit.
"""
from __future__ import annotations

import subprocess
from pathlib import Path

LLAMA_CPP_REPO = "https://github.com/ggml-org/llama.cpp"
LLAMA_CPP_COMMIT = "d81235049384534c167caea52b85a694f6103d14"
ENGINE = "llama-cpp-sys-2 0.1.161"


class Refusal(Exception):
    """Something the caller can fix; the message says how."""


def git(tree: Path, *args: str) -> str:
    done = subprocess.run(["git", "-C", str(tree), *args], capture_output=True, encoding="utf-8", check=False)
    if done.returncode:
        raise Refusal(f"git {' '.join(args)} in {tree} failed: {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout.strip()


def check_tree(tree: Path, commit: str = LLAMA_CPP_COMMIT) -> None:
    """Refuse a llama.cpp checkout that is not exactly `commit` with its converter sources unmodified."""
    if not (tree / ".git").exists():
        raise Refusal(f"{tree} is not a git checkout of llama.cpp")
    head = git(tree, "rev-parse", "HEAD")
    if head != commit:
        raise Refusal(f"{tree} is at {head}, not {commit} (the llama.cpp {ENGINE} vendors): "
                      f"`git -C {tree} checkout --detach {commit}`")
    dirty = git(tree, "status", "--porcelain", "--untracked-files=no", "--", "convert_hf_to_gguf.py", "convert_lora_to_gguf.py", "conversion", "gguf-py")
    if dirty:
        raise Refusal(f"{tree} has local changes to the converter:\n{dirty}")
    if not (tree / "convert_hf_to_gguf.py").is_file():
        raise Refusal(f"{tree} has no convert_hf_to_gguf.py")


def ensure_tree(tree: Path, commit: str = LLAMA_CPP_COMMIT, repo: str = LLAMA_CPP_REPO) -> None:
    """The checkout at `commit`: cloned (blobless: the blobs of one commit are fetched on checkout) when `tree` does not exist."""
    if not tree.exists():
        tree.parent.mkdir(parents=True, exist_ok=True)
        print(f"cloning {repo} to {tree} (blobless) at {commit[:9]}", flush=True)
        done = subprocess.run(["git", "clone", "--quiet", "--filter=blob:none", "--no-checkout", repo, str(tree)], capture_output=True,
                              encoding="utf-8", check=False)
        if done.returncode:
            raise Refusal(f"git clone {repo} failed: {done.stderr.strip()}")
        git(tree, "checkout", "--quiet", "--detach", commit)
    check_tree(tree, commit)
