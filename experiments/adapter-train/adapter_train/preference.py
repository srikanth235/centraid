"""Stage-2 SimPO preference optimization with SFT anchor for LoRA adapters."""
from __future__ import annotations

import json
import math
import random
import re
import sys
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import TYPE_CHECKING, Any

from adapter_train import config, datagen, record, storage, trainer

if TYPE_CHECKING:
    import torch
    import transformers

_PAIR_KEYS = {
    "name",
    "base",
    "init_adapter",
    "pairs",
    "outputs",
    "seed",
    "lr",
    "bs",
    "steps",
    "warmup",
    "max_len",
    "beta",
    "gamma",
    "clarify_pair_weight",
    "sft_weight",
    "weight_decay",
    "grad_clip",
}


@dataclass(frozen=True)
class PreferenceConfig:
    name: str
    base_model: str
    base_revision: str
    base_weights: str
    base_gguf: str | None
    init_adapter: str
    pairs_path: str
    outputs: str
    seed: int = 0
    lr: float = 3e-5
    bs: int = 4
    steps: int = 200
    warmup: int = 10
    max_len: int = 4096
    beta: float = 2.0
    gamma: float = 0.5
    clarify_pair_weight: float = 1.5
    sft_weight: float = 0.15
    weight_decay: float = 0.01
    grad_clip: float = 1.0


def parse_preference_config(obj: object) -> PreferenceConfig:
    if not isinstance(obj, dict):
        raise config.ConfigError("preference config must be an object")
    extra = sorted(set(obj) - _PAIR_KEYS)
    if extra:
        raise config.ConfigError(f"preference config: unknown key {', '.join(extra)}")
    missing = sorted(
        k for k in ("name", "base", "init_adapter", "pairs", "outputs") if k not in obj
    )
    if missing:
        raise config.ConfigError(f"preference config: missing {', '.join(missing)}")
    name = obj["name"]
    if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,62}", name):
        raise config.ConfigError("name must be 1-63 characters of letters, digits, '.', '_' and '-'")
    base = obj["base"]
    if not isinstance(base, dict):
        raise config.ConfigError("base must be an object")
    base_extra = sorted(set(base) - {"model", "revision", "weights", "gguf"})
    if base_extra:
        raise config.ConfigError(f"base: unknown key {', '.join(base_extra)}")
    if not isinstance(base.get("model"), str) or not base["model"].strip():
        raise config.ConfigError("base.model must be a nonempty string")
    if not isinstance(base.get("revision"), str) or not config.SHA.fullmatch(base["revision"]):
        raise config.ConfigError("base.revision must be a 40-character commit hash")
    weights = base.get("weights", "hf")
    if weights not in config.WEIGHTS:
        raise config.ConfigError(f"base.weights must be one of {', '.join(config.WEIGHTS)}")
    gguf = base.get("gguf")
    if weights == "q4_0_dequantised" and not gguf:
        raise config.ConfigError("base.weights 'q4_0_dequantised' needs base.gguf")
    if weights == "hf" and "gguf" in base:
        raise config.ConfigError("base.gguf is only read with base.weights 'q4_0_dequantised'")
    if gguf is not None:
        gguf = config._location(gguf, "base.gguf")

    init_adapter = config._location(obj["init_adapter"], "init_adapter")
    pairs_path = config._location(obj["pairs"], "pairs")
    outputs = config._location(obj["outputs"], "outputs")

    seed = obj.get("seed", 0)
    if type(seed) is not int or not (0 <= seed < 2**64):
        raise config.ConfigError("seed must be an unsigned 64-bit integer")
    warmup = obj.get("warmup", 10)
    if type(warmup) is not int or warmup < 0:
        raise config.ConfigError("warmup must be a nonnegative integer")
    bs = obj.get("bs", 4)
    steps = obj.get("steps", 200)
    max_len = obj.get("max_len", 4096)
    for k, v in (("bs", bs), ("steps", steps), ("max_len", max_len)):
        if type(v) is not int or v < 1:
            raise config.ConfigError(f"{k} must be a positive integer")
    lr = obj.get("lr", 3e-5)
    beta = obj.get("beta", 2.0)
    gamma = obj.get("gamma", 0.5)
    clarify_pair_weight = obj.get("clarify_pair_weight", 1.5)
    sft_weight = obj.get("sft_weight", 0.15)
    weight_decay = obj.get("weight_decay", 0.01)
    grad_clip = obj.get("grad_clip", 1.0)
    for k, v in (
        ("lr", lr),
        ("beta", beta),
        ("clarify_pair_weight", clarify_pair_weight),
        ("grad_clip", grad_clip),
    ):
        if type(v) not in (int, float) or not 0.0 < v <= sys.float_info.max:
            raise config.ConfigError(f"{k} must be finite and positive")
    for k, v in (("gamma", gamma), ("sft_weight", sft_weight), ("weight_decay", weight_decay)):
        if type(v) not in (int, float) or not (0.0 <= v <= sys.float_info.max):
            raise config.ConfigError(f"{k} must be finite and nonnegative")

    return PreferenceConfig(
        name=name,
        base_model=base["model"],
        base_revision=base["revision"],
        base_weights=weights,
        base_gguf=gguf,
        init_adapter=init_adapter,
        pairs_path=pairs_path,
        outputs=outputs,
        seed=seed,
        lr=float(lr),
        bs=bs,
        steps=steps,
        warmup=warmup,
        max_len=max_len,
        beta=float(beta),
        gamma=float(gamma),
        clarify_pair_weight=float(clarify_pair_weight),
        sft_weight=float(sft_weight),
        weight_decay=float(weight_decay),
        grad_clip=float(grad_clip),
    )


def _load_pairs(path: str | Path, max_len: int) -> list[dict[str, Any]]:
    kept: list[dict[str, Any]] = []
    for raw in datagen.read_jsonl(path):
        prompt_ids = raw.get("prompt_ids")
        chosen_ids = raw.get("chosen_ids")
        rejected_ids = raw.get("rejected_ids")
        if (
            not isinstance(prompt_ids, list)
            or not isinstance(chosen_ids, list)
            or not isinstance(rejected_ids, list)
            or not prompt_ids
            or not chosen_ids
            or not rejected_ids
        ):
            raise datagen.RecordError("preference pair requires nonempty prompt_ids, chosen_ids, rejected_ids")
        if len(prompt_ids) + max(len(chosen_ids), len(rejected_ids)) > max_len:
            continue
        chosen_head = raw.get("chosen_head")
        if not isinstance(chosen_head, str):
            chosen_head = datagen.head_of({"target_ir": raw.get("chosen_ir", "")})
        kept.append(
            {
                "prompt_ids": prompt_ids,
                "chosen_ids": chosen_ids,
                "rejected_ids": rejected_ids,
                "chosen_head": chosen_head,
            }
        )
    return kept


def _seq_mean_logp(
    model: torch.nn.Module,
    prompt_ids: list[int],
    resp_ids: list[int],
    device: str,
    prefix_cache: Any = None,
    oop_cls: Any = None,
) -> torch.Tensor:
    import torch

    n_p = len(prompt_ids)
    n_r = len(resp_ids)
    if prefix_cache is not None:
        suf = torch.tensor([[prompt_ids[-1], *resp_ids]], dtype=torch.long, device=device)
        mask = torch.ones((1, n_p + n_r), dtype=torch.long, device=device)
        pos = torch.arange(n_p - 1, n_p + n_r, dtype=torch.long, device=device).view(1, -1)
        fcache = trainer._fork_cache(prefix_cache, 1, oop_cls)
        kw = trainer._cache_kwarg(model)
        logits = model(
            input_ids=suf,
            attention_mask=mask,
            position_ids=pos,
            logits_to_keep=n_r + 1,
            use_cache=True,
            **{kw: fcache},
        ).logits[0, :-1, :].float()
    else:
        full = torch.tensor([prompt_ids + resp_ids], dtype=torch.long, device=device)
        pos = torch.arange(n_p + n_r, dtype=torch.long, device=device).view(1, -1)
        logits = model(
            input_ids=full,
            position_ids=pos,
            logits_to_keep=n_r + 1,
            use_cache=False,
        ).logits[0, :-1, :].float()
    tgt = torch.tensor(resp_ids, dtype=torch.long, device=device)
    log_probs = torch.nn.functional.log_softmax(logits, dim=-1)
    token_lp = log_probs.gather(-1, tgt.unsqueeze(-1)).squeeze(-1)
    return token_lp.mean()


def simpo_pair_loss(
    model: torch.nn.Module,
    pairs: Sequence[dict[str, Any]],
    device: str,
    *,
    beta: float,
    gamma: float,
    clarify_pair_weight: float,
    sft_weight: float,
    min_prefix: int = 64,
) -> tuple[torch.Tensor, float]:
    import torch

    total_loss: torch.Tensor | None = None
    total_weight = 0.0
    hits = 0
    for pair in pairs:
        p_ids = pair["prompt_ids"]
        c_ids = pair["chosen_ids"]
        r_ids = pair["rejected_ids"]
        w = float(clarify_pair_weight) if pair.get("chosen_head") == "CLARIFY" else 1.0
        pcache = None
        oop_cls = None
        if len(p_ids) >= min_prefix + 1:
            built = trainer._make_forkable_cache(model)
            if built is not None:
                cand_cache, cand_oop = built
                pref_len = len(p_ids) - 1
                pref_ids = torch.tensor([p_ids[:pref_len]], dtype=torch.long, device=device)
                pref_pos = torch.arange(pref_len, dtype=torch.long, device=device).view(1, -1)
                kw = trainer._cache_kwarg(model)
                model(
                    input_ids=pref_ids,
                    position_ids=pref_pos,
                    use_cache=True,
                    logits_to_keep=1,
                    **{kw: cand_cache},
                )
                if all(trainer._layer_populated(layer) for layer in cand_cache.layers):
                    pcache, oop_cls = cand_cache, cand_oop
        chosen_lp = _seq_mean_logp(model, p_ids, c_ids, device, pcache, oop_cls)
        rejected_lp = _seq_mean_logp(model, p_ids, r_ids, device, pcache, oop_cls)
        margin = chosen_lp - rejected_lp - gamma
        pref_loss = -torch.nn.functional.logsigmoid(beta * margin)
        loss = w * (pref_loss + sft_weight * (-chosen_lp))
        total_loss = loss if total_loss is None else total_loss + loss
        total_weight += w
        if float(margin.detach()) > 0.0:
            hits += 1
    assert total_loss is not None and total_weight > 0.0
    return total_loss / total_weight, hits / len(pairs)


def _pref_lr(cfg: PreferenceConfig, step: int) -> float:
    if step < cfg.warmup:
        return cfg.lr * (step + 1) / max(1, cfg.warmup)
    t = (step - cfg.warmup) / max(1, cfg.steps - cfg.warmup)
    return cfg.lr * (0.02 + 0.98 * 0.5 * (1.0 + math.cos(math.pi * min(1.0, t))))


def run_preference(
    cfg: PreferenceConfig,
    work: str | Path,
    *,
    base_loader: Callable[[config.Job, str], transformers.PreTrainedModel] | None = None,
    device: str | None = None,
    log: Callable[[str], None] = print,
) -> dict[str, Any]:
    import torch
    from peft import PeftModel

    work = Path(work)
    work.mkdir(parents=True, exist_ok=True)
    device = device or ("cuda" if torch.cuda.is_available() else "cpu")

    pairs_local = storage.get_file(cfg.pairs_path, work / "pairs.jsonl")
    pairs = _load_pairs(pairs_local, cfg.max_len)
    if not pairs:
        raise config.ConfigError(f"no preference pairs fit max_len {cfg.max_len}")

    init_dir = work / "init_adapter"
    if "://" in cfg.init_adapter:
        storage.get_tree(cfg.init_adapter, init_dir)
    else:
        init_dir = Path(cfg.init_adapter)

    gguf_path = None
    if cfg.base_gguf:
        gguf_path = storage.get_file(cfg.base_gguf, work / "base.gguf")
    stub_job = config.Job(
        name=cfg.name,
        base_model=cfg.base_model,
        base_revision=cfg.base_revision,
        base_weights=cfg.base_weights,
        base_gguf=cfg.base_gguf,
        lora=config.Lora(),
        train=None,
        val=None,
        train_sha256=None,
        val_sha256=None,
        checkpoints=str(work / "ckpt"),
        outputs=cfg.outputs,
        schedule=config.Schedule(seed=cfg.seed, lr=cfg.lr, bs=cfg.bs, steps=cfg.steps, warmup=cfg.warmup, max_len=cfg.max_len),
        raw={},
    )
    torch.manual_seed(cfg.seed)
    base = base_loader(stub_job, device) if base_loader else trainer.load_base(stub_job, device, gguf_path)
    peft_model = PeftModel.from_pretrained(base, str(init_dir), is_trainable=True)
    peft_model.train()
    params = [p for p in peft_model.parameters() if p.requires_grad]
    opt = torch.optim.AdamW(params, lr=cfg.lr, weight_decay=cfg.weight_decay)

    rng = random.Random(cfg.seed)
    order: list[int] = []
    last_loss = 0.0
    last_acc = 0.0
    for step in range(cfg.steps):
        batch: list[dict[str, Any]] = []
        while len(batch) < cfg.bs:
            if not order:
                order = list(range(len(pairs)))
                rng.shuffle(order)
            batch.append(pairs[order.pop()])
        for g in opt.param_groups:
            g["lr"] = _pref_lr(cfg, step)
        opt.zero_grad(set_to_none=True)
        loss, acc = simpo_pair_loss(
            peft_model,
            batch,
            device,
            beta=cfg.beta,
            gamma=cfg.gamma,
            clarify_pair_weight=cfg.clarify_pair_weight,
            sft_weight=cfg.sft_weight,
        )
        loss.backward()
        torch.nn.utils.clip_grad_norm_(params, cfg.grad_clip)
        opt.step()
        last_loss = float(loss.detach())
        last_acc = acc
        log(f"prefer step {step + 1}/{cfg.steps} loss {last_loss:.4f} margin_acc {last_acc:.3f}")

    out = work / "out"
    peft_model.save_pretrained(out / "adapter")
    files = {
        p.relative_to(out).as_posix(): record.sha256_file(p)
        for p in sorted((out / "adapter").rglob("*"))
        if p.is_file()
    }
    summary: dict[str, Any] = {
        "schema": record.SCHEMA,
        "name": cfg.name,
        "steps_done": cfg.steps,
        "pairs_count": len(pairs),
        "metrics": {"final_simpo_loss": last_loss, "final_margin_acc": last_acc},
        "adapter_files": files,
    }
    (out / "run.json").write_text(json.dumps(summary, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    storage.put_tree(out, cfg.outputs)
    return summary
