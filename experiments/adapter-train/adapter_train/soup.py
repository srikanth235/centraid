"""Weighted linear averaging (model soup) for compatible PEFT LoRA adapters."""
from __future__ import annotations

import json
import math
from collections.abc import Sequence
from pathlib import Path

from adapter_train import config


def average_adapters(
    adapter_dirs: Sequence[str | Path],
    out_dir: str | Path,
    weights: Sequence[float] | None = None,
) -> dict[str, object]:
    import torch
    from safetensors.torch import load_file, save_file

    dirs = [Path(d) for d in adapter_dirs]
    if len(dirs) < 2:
        raise config.ConfigError("soup requires at least two adapter directories")
    if weights is None:
        norm = [1.0 / len(dirs)] * len(dirs)
    else:
        if len(weights) != len(dirs):
            raise config.ConfigError("soup weights length must match adapter_dirs length")
        if any(not math.isfinite(w) or w <= 0.0 for w in weights):
            raise config.ConfigError("soup weights must be finite and positive")
        total = sum(weights)
        norm = [float(w) / total for w in weights]

    ref_cfg: dict[str, object] | None = None
    ref_keys: list[str] | None = None
    ref_shapes: dict[str, tuple[int, ...]] | None = None
    ref_dtypes: dict[str, torch.dtype] | None = None
    accum: dict[str, torch.Tensor] = {}

    for d, alpha in zip(dirs, norm, strict=True):
        cfg_path = d / "adapter_config.json"
        wt_path = d / "adapter_model.safetensors"
        if not cfg_path.is_file() or not wt_path.is_file():
            raise config.ConfigError(f"missing adapter files in {d}")
        cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
        if ref_cfg is None:
            ref_cfg = cfg
        elif cfg != ref_cfg:
            raise config.ConfigError(f"adapter_config.json mismatch in {d}")
        tensors = load_file(str(wt_path))
        keys = sorted(tensors)
        shapes = {k: tuple(tensors[k].shape) for k in keys}
        if ref_keys is None:
            ref_keys = keys
            ref_shapes = shapes
            ref_dtypes = {k: tensors[k].dtype for k in keys}
            accum = {k: tensors[k].to(dtype=torch.float32) * alpha for k in keys}
        else:
            if keys != ref_keys or shapes != ref_shapes:
                raise config.ConfigError(f"adapter tensor keys or shapes mismatch in {d}")
            for k in keys:
                accum[k].add_(tensors[k].to(dtype=torch.float32), alpha=alpha)

    assert ref_cfg is not None and ref_dtypes is not None
    out = Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    merged = {k: v.to(dtype=ref_dtypes[k]) for k, v in accum.items()}
    save_file(merged, str(out / "adapter_model.safetensors"))
    (out / "adapter_config.json").write_text(
        json.dumps(ref_cfg, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return {
        "sources": [str(d) for d in dirs],
        "weights": norm,
        "tensors": len(merged),
        "out_dir": str(out),
    }
