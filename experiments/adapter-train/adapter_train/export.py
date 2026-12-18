"""A trained adapter (PEFT directory) to the adapter GGUF the phone's engine loads, with the llama.cpp converter of the pinned commit.

    python -m adapter_train.export ADAPTER_DIR (--base-config BASE_DIR | --job JOB.json) --out FILE.gguf [--llama-cpp TREE]

The converter is `convert_lora_to_gguf.py` of the llama.cpp tree at `LLAMA_CPP_COMMIT` (the commit `llama-cpp-sys-2 0.1.158` vendors; the
constant and the tree check live in `llama_pin.py`: one pin). **Never master**: `llama_pin.check_tree` refuses any other checkout. `--base-config` is a directory holding the base model's `config.json` and tokenizer files
(no weights are read). The output is F16; the engine applies it over the Q4_0 base at run time.

Not run on a GPU box or against a trained adapter by any test: the tests build the command and check the refusal of a wrong tree.
"""
from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

def pin():
    from adapter_train import llama_pin  # noqa: PLC0415

    return llama_pin


def command(tree: str | Path, adapter_dir: str | Path, base_config: str | Path, out: str | Path) -> list[str]:
    return [sys.executable, str(Path(tree) / "convert_lora_to_gguf.py"), "--base", str(base_config), "--outfile", str(out),
            "--outtype", "f16", str(adapter_dir)]


def export(adapter_dir, base_config, out, tree, *, run=subprocess.run, adapter_lineage=None) -> Path:
    """Convert and optionally stamp `centraid.*` AdapterLineage metadata into the GGUF header."""
    tg = pin()
    tg.ensure_tree(Path(tree))
    tg.check_tree(Path(tree))
    adapter_dir = Path(adapter_dir)
    for needed in ("adapter_config.json", "adapter_model.safetensors"):
        if not (adapter_dir / needed).is_file():
            raise SystemExit("%s has no %s: not a PEFT adapter directory" % (adapter_dir, needed))
    out_path = Path(out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    done = run(command(tree, adapter_dir, base_config, out_path), capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise SystemExit("the converter failed:\n%s" % (done.stderr or done.stdout)[-2000:])
    if adapter_lineage is not None:
        from adapter_train import lineage  # noqa: PLC0415

        lineage.stamp_gguf(out_path, out_path, adapter_lineage)
    return out_path


BASE_FILES = ["config.json", "generation_config.json", "tokenizer.json", "tokenizer_config.json", "vocab.json", "merges.txt",
              "chat_template.jinja", "preprocessor_config.json", "video_preprocessor_config.json"]


def fetch_base_config(model: str, revision: str, dest: str | Path) -> Path:
    """The base model's `config.json` and tokenizer files at the job's pinned revision (the converter reads these, never weights)."""
    from huggingface_hub import snapshot_download  # noqa: PLC0415

    return Path(snapshot_download(model, revision=revision, local_dir=str(dest), allow_patterns=BASE_FILES))


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("adapter_dir")
    ap.add_argument("--base-config", default=None, help="a directory with the base model's config.json and tokenizer files")
    ap.add_argument("--job", default=None, help="instead of --base-config: the job file; the base's config and tokenizer are fetched at its pinned revision")
    ap.add_argument("--out", required=True)
    ap.add_argument("--llama-cpp", default=None)
    ap.add_argument("--lineage-json", default=None, help="JSON file with AdapterLineage fields to stamp into the exported GGUF header")
    a = ap.parse_args(argv)
    import os

    tree = a.llama_cpp or os.environ.get("LLAMA_CPP_DIR") or str(Path.home() / ".cache" / "centraid" / "llama.cpp")
    base_config = a.base_config
    if base_config is None:
        if not a.job:
            raise SystemExit("give --base-config DIR or --job JOB")
        from adapter_train import config  # noqa: PLC0415

        job = config.loads(Path(a.job).read_text(encoding="utf-8"))
        base_config = fetch_base_config(job.base_model, job.base_revision, Path(a.out).parent / "base-config")
    adapter_lineage = None
    if a.lineage_json:
        from adapter_train import lineage  # noqa: PLC0415

        adapter_lineage = lineage.AdapterLineage.from_json_file(a.lineage_json)
    print(export(a.adapter_dir, base_config, a.out, tree, adapter_lineage=adapter_lineage))
    return 0


if __name__ == "__main__":
    sys.exit(main())
