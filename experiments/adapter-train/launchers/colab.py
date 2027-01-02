#!/usr/bin/env python3
"""Colab GPU launcher: validates job.json and emits a reproducible execution plan/script.

    python3 experiments/adapter-train/launchers/colab.py --config job.json --out out_dir [--dry-run]

Never launches a paid cloud job or writes credentials to disk or logs.
"""
from __future__ import annotations

import argparse
import json
import shlex
import sys
from pathlib import Path

_PACKAGE_ROOT = Path(__file__).resolve().parent.parent
if str(_PACKAGE_ROOT) not in sys.path:
    sys.path.insert(0, str(_PACKAGE_ROOT))

from adapter_train import config as cfg  # noqa: E402
from adapter_train import llama_pin  # noqa: E402


def is_ephemeral_colab_path(uri: str) -> bool:
    if "://" in uri:
        return False
    normalized = uri.strip()
    if normalized == "/content":
        return True
    if not normalized.startswith("/content/"):
        return False
    return not normalized.startswith("/content/drive/") and normalized != "/content/drive"


def build_plan(config_path: Path, out_dir: Path) -> dict[str, object]:
    job = cfg.loads(config_path.read_text(encoding="utf-8"))
    out_resolved = out_dir.resolve()
    config_resolved = config_path.resolve()
    if "://" in job.outputs:
        raise cfg.ConfigError("Colab export needs a local or mounted outputs directory")
    adapter_out = Path(job.outputs) / "adapter"
    run_json = Path(job.outputs) / "run.json"
    gguf_out = out_resolved / "outputs" / "centraid-adapter.gguf"
    storage_ephemeral = is_ephemeral_colab_path(job.checkpoints) or is_ephemeral_colab_path(job.outputs)
    resumable = not is_ephemeral_colab_path(job.checkpoints)

    install_steps = [
        "python3 -m pip install --quiet -r experiments/adapter-train/requirements.txt",
        "python3 -m pip install --quiet --prefer-binary --only-binary=causal-conv1d flash-linear-attention einops || true",
        "python3 -m pip install --quiet --only-binary=causal-conv1d causal-conv1d || true",
        """python3 -c 'import sys, torch; torch.cuda.is_available() or sys.exit("Colab requires CUDA-enabled PyTorch and a GPU")'""",
    ]

    train_cmd = [
        "python3",
        "-m",
        "adapter_train",
        "train",
        "--config",
        str(config_resolved),
    ]
    export_cmd = [
        "python3",
        "-m",
        "adapter_train.export",
        str(adapter_out),
        "--job",
        str(config_resolved),
        "--out",
        str(gguf_out),
    ]

    script_lines = [
        "#!/usr/bin/env bash",
        "set -euo pipefail",
        "",
        ': "${HF_TOKEN:?set HF_TOKEN in the Colab environment before running}"',
        "export PYTHONPATH=experiments/adapter-train:${PYTHONPATH:-}",
        "export PYTORCH_CUDA_ALLOC_CONF=expandable_segments:True",
        "",
        *install_steps,
        "",
        f"python3 -m adapter_train check --config {shlex.quote(str(config_resolved))}",
        f"if [ ! -f {shlex.quote(str(run_json))} ]; then",
        "  " + " ".join(shlex.quote(part) for part in train_cmd),
        "fi",
        f"if [ -f {shlex.quote(str(run_json))} ] && [ ! -s {shlex.quote(str(gguf_out))} ]; then",
        "  " + " ".join(shlex.quote(part) for part in export_cmd),
        "fi",
        "",
    ]

    return {
        "launcher": "colab",
        "job_name": job.name,
        "job_digest": job.digest(),
        "config_path": str(config_resolved),
        "out_dir": str(out_resolved),
        "storage_ephemeral": storage_ephemeral,
        "resumable": resumable,
        "base": {
            "model": job.base_model,
            "revision": job.base_revision,
            "weights": job.base_weights,
            "gguf": job.base_gguf,
        },
        "lora": {
            "rank": job.lora.rank,
            "alpha": job.lora.alpha,
            "dropout": job.lora.dropout,
            "targets": list(job.lora.targets),
            "vision_frozen": True,
        },
        "kernels": ["flash-linear-attention", "causal_conv1d"],
        "llama_cpp_commit": llama_pin.LLAMA_CPP_COMMIT,
        "commands": {
            "check": ["python3", "-m", "adapter_train", "check", "--config", str(config_resolved)],
            "train": train_cmd,
            "export": export_cmd,
        },
        "script": "\n".join(script_lines),
    }


def write_plan(plan: dict[str, object], out_dir: Path) -> tuple[Path, Path]:
    out_dir.mkdir(parents=True, exist_ok=True)
    plan_path = out_dir / "colab_plan.json"
    script_path = out_dir / "run_colab.sh"
    plan_path.write_text(json.dumps(plan, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    script_path.write_text(str(plan["script"]), encoding="utf-8")
    script_path.chmod(0o755)
    return plan_path, script_path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate job.json and generate a reproducible Colab GPU training plan/script."
    )
    parser.add_argument("--config", required=True, type=Path, help="path to job.json")
    parser.add_argument("--out", required=True, type=Path, help="directory to write plan and script")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="validate job.json and print the execution plan without writing files",
    )
    args = parser.parse_args(argv)

    try:
        plan = build_plan(args.config, args.out)
    except (cfg.ConfigError, OSError, json.JSONDecodeError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    if not args.dry_run:
        write_plan(plan, args.out)

    print(json.dumps({**plan, "dry_run": args.dry_run}, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
