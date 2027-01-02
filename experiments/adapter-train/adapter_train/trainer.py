"""LoRA on the stock base, resumable on any storage. The one place that imports torch.

What is trained: adapters on `config.target_regex(job.lora.targets)` of the language model's layers; every other parameter (embeddings,
head, norms, the vision tower) is frozen, and nothing is added to the vocabulary. The loss is the datagen records' own (`datagen.py`: the rendered
token ids and per-token weights, taken as they are):

    sum_t weight[t] * CE(logits[t-1], ids[t]) / sum_t weight[t]      over a step's `bs` records

Right-padded batches for text records (all real tokens precede right-pad tokens, preserving causal attention & exact gradients); image records run one at a time, accumulated into one step.

RESUME. A checkpoint is `adapter/` (peft), `optimizer.pt` and `state.json`; `run` resumes from the newest complete one under
`job.checkpoints` whatever machine wrote it, and refuses one written for a different job file or different input bytes. Which records step N reads is a pure function
of (seed, N), so a resumed run sees the data a straight run would have. A SIGTERM (a Spot reclaim) is `stop`: a checkpoint is written at the
next step boundary and `run` returns `done=False`; the launcher's restart resumes.

CPU-testable with a tiny random model through `base_loader`; the CUDA path is not exercised by any test here.
"""
from __future__ import annotations

import json
import math
import random
import shutil
import tempfile
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import TYPE_CHECKING, Any

from adapter_train import checkpoints, config, datagen, hf, record, storage, vision

if TYPE_CHECKING:
    import peft
    import torch
    import transformers


def batch_for_step(n: int, bs: int, seed: int, step: int) -> list[int]:
    """The record indices step `step` reads, as a pure function of the seed: epochs are seeded shuffles of range(n), laid end to end."""
    first = step * bs
    out, epoch, order = [], first // n, None
    pos = first - epoch * n
    while len(out) < bs:
        if order is None:
            order = list(range(n))
            random.Random(seed * 1_000_003 + epoch).shuffle(order)
        take = order[pos:pos + bs - len(out)]
        out += take
        pos += len(take)
        if pos >= n:
            epoch, pos, order = epoch + 1, 0, None
    return out


class _EpochBatcher:
    def __init__(self, n: int, bs: int, seed: int) -> None:
        self._n = n
        self._bs = bs
        self._seed = seed
        self._epoch: int | None = None
        self._order: list[int] | None = None

    def _get_order(self, epoch: int) -> list[int]:
        if self._epoch != epoch or self._order is None:
            order = list(range(self._n))
            random.Random(self._seed * 1_000_003 + epoch).shuffle(order)
            self._epoch = epoch
            self._order = order
        return self._order

    def for_step(self, step: int) -> list[int]:
        first = step * self._bs
        out: list[int] = []
        epoch = first // self._n
        pos = first - epoch * self._n
        while len(out) < self._bs:
            order = self._get_order(epoch)
            take = order[pos:pos + self._bs - len(out)]
            out += take
            pos += len(take)
            if pos >= self._n:
                epoch += 1
                pos = 0
        return out


def lr_at(job: config.Job, step: int) -> float:
    """Linear warmup, then cosine down to `lr_min_ratio * lr`."""
    s = job.schedule
    if step < s.warmup:
        return s.lr * (step + 1) / s.warmup
    t = (step - s.warmup) / max(1, s.steps - s.warmup)
    floor = s.lr_min_ratio
    return s.lr * (floor + (1.0 - floor) * 0.5 * (1 + math.cos(math.pi * min(1.0, t))))


def example_risk_weight(rec: dict[str, Any], schedule: config.Schedule) -> float:
    head = rec.get("head") or datagen.head_of(rec)
    if head == "CLARIFY":
        return float(schedule.clarify_weight)
    if head == "OPEN":
        return float(schedule.open_weight)
    return 1.0


def record_normalizer(weight_sum: float, loss_norm: str) -> float:
    if loss_norm == "example":
        return weight_sum
    if loss_norm == "sqrt":
        return math.sqrt(weight_sum)
    if loss_norm == "token":
        return 1.0
    raise config.ConfigError(f"unknown loss_norm {loss_norm!r}")


def _effective_mass(rec: dict[str, Any], risk_weight: float, loss_norm: str) -> float:
    w_sum = float(sum(rec["weights"][1:]))
    return risk_weight * (w_sum / record_normalizer(w_sum, loss_norm))


def _record_stats(
    rec: dict[str, Any],
    pred_logits: torch.Tensor,
    tgt: torch.Tensor,
    w: torch.Tensor,
    ce: torch.Tensor,
) -> dict[str, Any]:
    import torch

    with torch.no_grad():
        hits = pred_logits.argmax(-1) == tgt
        probs = torch.softmax(pred_logits, dim=-1).max(-1).values
        return {
            "slice": str(rec.get("slice", "")),
            "head": str(rec.get("head") or datagen.head_of(rec)),
            "loss": float((ce * w).sum().detach()),
            "mass": float(w.sum().detach()),
            "n": int(tgt.numel()),
            "hits": int(hits.sum().detach()),
            "tok0_hit": int(hits[0].item()),
            "exact": int(hits.all().item()),
            "min_prob": float(probs.min().detach()),
        }


def load_base(job: config.Job, device: str, gguf_path: Path | None) -> transformers.PreTrainedModel:
    """The base model as the job names it. `q4_0_dequantised` fits the adapter to the phone's own weights (`q4_0.py`)."""
    import torch
    from transformers import AutoModelForImageTextToText

    dtype = torch.bfloat16 if device == "cuda" else torch.float32
    model = AutoModelForImageTextToText.from_pretrained(job.base_model, revision=job.base_revision, dtype=dtype)
    if job.base_weights == "q4_0_dequantised":
        # Fit the adapter to what the phone runs: the same architecture, its language-model weights replaced by the Q4_0 file's, dequantised.
        from adapter_train import q4_0  # noqa: PLC0415

        if gguf_path is None:
            raise config.ConfigError("dequantised training requires the verified GGUF")
        moved = q4_0.load_into(model, q4_0.read_tensors(gguf_path), torch=torch)
        worst = max(moved.items(), key=lambda kv: kv[1])
        print("q4_0_dequantised: %d tensors replaced; largest distance from the bf16 weights %.4g (%s)" % (len(moved), worst[1], worst[0]))
    return model.to(device)


def wrap(model: transformers.PreTrainedModel, job: config.Job) -> tuple[peft.PeftModel, list[str]]:
    """Freeze everything, put adapters on the targets, and refuse a model on which they landed nowhere."""
    import torch
    from peft import LoraConfig, get_peft_model

    for p in model.parameters():
        p.requires_grad_(False)
    model.config.use_cache = False
    model.enable_input_require_grads()
    if next(model.parameters()).is_cuda:
        torch.backends.cuda.matmul.allow_tf32 = True
        torch.backends.cudnn.allow_tf32 = True
    cfg = LoraConfig(r=job.lora.rank, lora_alpha=job.lora.alpha, lora_dropout=job.lora.dropout, bias="none",
                     target_modules=config.target_regex(job.lora.targets), task_type="CAUSAL_LM")
    try:
        peft_model = get_peft_model(model, cfg)
    except ValueError as e:  # peft's "target modules not found" (NoMatchingPeftModuleError)
        raise config.ConfigError("no module of the model matches the lora targets %s (%s)"
                                 % (", ".join(job.lora.targets), e)) from e
    adapted = sorted(n for n, m in peft_model.named_modules() if hasattr(m, "lora_A") and hasattr(m, "base_layer"))
    if not adapted:
        raise config.ConfigError("no module of the model matches the lora targets %s" % ", ".join(job.lora.targets))
    trainable = [n for n, p in peft_model.named_parameters() if p.requires_grad]
    stray = [n for n in trainable if "lora_" not in n]
    if stray:
        raise RuntimeError("a parameter outside the adapters is trainable: %s" % stray[0])
    return peft_model, adapted


def record_loss(
    model: torch.nn.Module, rec: dict, device: str,
    processor: transformers.ProcessorMixin | None = None,
    label_smoothing: float = 0.0,
    loss_norm: str = "token",
    risk_weight: float = 1.0,
    stats_out: list[dict[str, Any]] | None = None,
    compute_metrics: bool = True,
) -> tuple[torch.Tensor, int, int]:
    """Return the weighted causal loss, label count and correct-token count."""
    import torch

    inputs, at, count = vision.prepare(rec, processor, device)
    labels, weights = list(rec["labels"]), list(rec["weights"])
    if at is not None:
        labels[at:at + 1] = [datagen.IGNORE] * count
        weights[at:at + 1] = [0.] * count
    y = torch.tensor(labels[1:], device=device)
    pos = torch.nonzero(y != datagen.IGNORE).squeeze(1)
    logits = model(**inputs, logits_to_keep=pos, use_cache=False).logits[0].float()
    tgt = y[pos]
    w = torch.tensor(weights[1:], dtype=torch.float32, device=device)[pos]
    ce = torch.nn.functional.cross_entropy(logits, tgt, reduction="none", label_smoothing=float(label_smoothing))
    if stats_out is not None:
        stats_out.append(_record_stats(rec, logits, tgt, w, ce))
    scale = float(risk_weight) / record_normalizer(float(w.sum().detach()), loss_norm)
    loss = (ce * w).sum() * scale
    if not compute_metrics and stats_out is None:
        return loss, 0, 0
    return loss, int(pos.numel()), int((logits.argmax(-1) == tgt).sum())


_MIN_SHARED_PREFIX = 64


def _make_oop_linear_cls(linear_base):
    class _OutOfPlaceLinearLayer(linear_base):
        def update_conv_state(self, conv_states, state_idx=0, conv_kernel_size=None, **kwargs):
            import torch

            if not self.is_conv_states_initialized[state_idx]:
                if self.device is None:
                    self.dtype, self.device = conv_states.dtype, conv_states.device
                self.conv_kernel_size[state_idx] = (
                    conv_states.shape[-1] if conv_kernel_size is None else conv_kernel_size
                )
                self.is_conv_states_initialized[state_idx] = True
            if not self.has_previous_state[state_idx]:
                full_conv_states = conv_states
                self.has_previous_state[state_idx] = True
                k = self.conv_kernel_size[state_idx]
                if full_conv_states.shape[-1] < k:
                    full_conv_states = torch.nn.functional.pad(
                        full_conv_states, (k - full_conv_states.shape[-1], 0), value=0
                    )
            else:
                full_conv_states = torch.cat([self.conv_states[state_idx], conv_states], dim=-1)
            k = self.conv_kernel_size[state_idx]
            self.conv_states[state_idx] = full_conv_states[..., -k:]
            return full_conv_states

        def update_recurrent_state(self, recurrent_states, state_idx=0, **kwargs):
            import torch

            last_state = recurrent_states if isinstance(recurrent_states, torch.Tensor) else recurrent_states[-1]
            self.is_recurrent_states_initialized[state_idx] = True
            self.recurrent_states[state_idx] = last_state
            return last_state

    return _OutOfPlaceLinearLayer


def _cache_types():
    try:
        from transformers.cache_utils import DynamicCache, DynamicLayer, LinearAttentionLayer
    except ImportError:
        return None
    return DynamicCache, DynamicLayer, LinearAttentionLayer


def _text_config(model: torch.nn.Module):
    cfg = getattr(model, "config", None)
    if cfg is None:
        return None
    tc = getattr(cfg, "text_config", None)
    return tc if tc is not None else cfg


def _make_forkable_cache(model: torch.nn.Module):
    types = _cache_types()
    tc = _text_config(model)
    if types is None or tc is None:
        return None
    dynamic_cache_cls, dynamic_layer_cls, linear_layer_cls = types
    try:
        cache = dynamic_cache_cls(config=tc)
    except Exception:
        return None
    if not getattr(cache, "layers", None):
        return None
    oop_cls = _make_oop_linear_cls(linear_layer_cls)
    for i, layer in enumerate(cache.layers):
        if isinstance(layer, linear_layer_cls):
            cache.layers[i] = oop_cls(number_of_states=layer.number_of_states)
        elif not isinstance(layer, dynamic_layer_cls):
            return None
    return cache, oop_cls


def _expand_container(obj, bs: int):
    import torch

    if isinstance(obj, dict):
        return {k: (v.expand(bs, *v.shape[1:]) if isinstance(v, torch.Tensor) else v) for k, v in obj.items()}
    return [v.expand(bs, *v.shape[1:]) if isinstance(v, torch.Tensor) else v for v in obj]


def _fork_cache(src, bs: int, oop_cls):
    dynamic_cache_cls, dynamic_layer_cls, linear_layer_cls = _cache_types()
    dst = dynamic_cache_cls()
    dst.layers = []
    for layer in src.layers:
        if isinstance(layer, linear_layer_cls):
            nl = oop_cls(number_of_states=layer.number_of_states)
            nl.device = layer.device
            nl.dtype = layer.dtype
            nl.conv_kernel_size = layer.conv_kernel_size.copy()
            nl.is_conv_states_initialized = layer.is_conv_states_initialized.copy()
            nl.is_recurrent_states_initialized = layer.is_recurrent_states_initialized.copy()
            nl.has_previous_state = layer.has_previous_state.copy()
            nl.conv_states = _expand_container(layer.conv_states, bs)
            nl.recurrent_states = _expand_container(layer.recurrent_states, bs)
            dst.layers.append(nl)
        elif isinstance(layer, dynamic_layer_cls):
            nl = dynamic_layer_cls()
            nl.is_initialized = layer.is_initialized
            if layer.is_initialized:
                nl.device = layer.device
                nl.dtype = layer.dtype
                nl.keys = layer.keys.expand(bs, *layer.keys.shape[1:])
                nl.values = layer.values.expand(bs, *layer.values.shape[1:])
            dst.layers.append(nl)
        else:
            raise TypeError(type(layer))
    return dst


def _common_prefix_len(recs: Sequence[dict]) -> int:
    ignore = datagen.IGNORE
    first = recs[0]["input_ids"]
    p = len(first) - 2
    min_label = min(j for j, lab in enumerate(recs[0]["labels"]) if lab != ignore)
    for rec in recs[1:]:
        ids = rec["input_ids"]
        limit = min(p, len(ids) - 2)
        k = 0
        while k < limit and first[k] == ids[k]:
            k += 1
        p = k
        ml = min(j for j, lab in enumerate(rec["labels"]) if lab != ignore)
        if ml < min_label:
            min_label = ml
    return min(p, min_label - 1)


def _cache_kwarg(model: torch.nn.Module) -> str:
    import inspect

    target = model
    for attr in ("base_model", "model"):
        nxt = getattr(target, attr, None)
        if nxt is not None and nxt is not target and hasattr(nxt, "forward"):
            target = nxt
    try:
        params = inspect.signature(target.forward).parameters
    except (TypeError, ValueError):
        return "cache"
    return "cache" if "cache" in params else "past_key_values"


def _row_scales(
    recs: Sequence[dict[str, Any]],
    loss_norm: str,
    risk_weights: Sequence[float] | None,
    device: str,
) -> tuple[torch.Tensor, bool]:
    import torch

    if loss_norm == "token" and risk_weights is None:
        return torch.ones(len(recs), dtype=torch.float32, device=device), False
    scales: list[float] = []
    for i, rec in enumerate(recs):
        rw = float(risk_weights[i]) if risk_weights is not None else 1.0
        w_sum = float(sum(rec["weights"][1:]))
        scales.append(rw / record_normalizer(w_sum, loss_norm))
    return torch.tensor(scales, dtype=torch.float32, device=device), True


def _score_with_prefix_cache(
    model: torch.nn.Module,
    recs: Sequence[dict],
    device: str,
    prefix_len: int,
    prefix_cache,
    oop_cls,
    label_smoothing: float = 0.0,
    loss_norm: str = "token",
    risk_weights: Sequence[float] | None = None,
    stats_out: list[dict[str, Any]] | None = None,
    compute_metrics: bool = True,
) -> tuple[torch.Tensor, int, int]:
    import torch

    ignore = datagen.IGNORE
    bs = len(recs)
    suf_lens = [len(r["input_ids"]) - prefix_len for r in recs]
    max_s = max(suf_lens)
    min_pos_s = min(
        min(j for j, lab in enumerate(r["labels"][prefix_len + 1:]) if lab != ignore)
        for r in recs
    )
    tail_k = max_s - min_pos_s
    suf_ids = torch.zeros((bs, max_s), dtype=torch.long)
    attention_mask = torch.zeros((bs, prefix_len + max_s), dtype=torch.long)
    y_mat = torch.full((bs, max_s - 1), ignore, dtype=torch.long)
    w_mat = torch.zeros((bs, max_s - 1), dtype=torch.float32)
    for b, rec in enumerate(recs):
        sl = suf_lens[b]
        suf_ids[b, :sl] = torch.tensor(rec["input_ids"][prefix_len:], dtype=torch.long)
        attention_mask[b, :prefix_len + sl] = 1
        y_mat[b, :sl - 1] = torch.tensor(rec["labels"][prefix_len + 1:], dtype=torch.long)
        w_mat[b, :sl - 1] = torch.tensor(rec["weights"][prefix_len + 1:], dtype=torch.float32)
    fcache = _fork_cache(prefix_cache, bs, oop_cls)
    kw = _cache_kwarg(model)
    non_blocking = torch.device(device).type == "cuda"
    pos_ids = (
        torch.arange(prefix_len, prefix_len + max_s, dtype=torch.long, device=device)
        .view(1, -1)
        .expand(bs, -1)
    )
    logits = model(
        input_ids=suf_ids.to(device, non_blocking=non_blocking),
        attention_mask=attention_mask.to(device, non_blocking=non_blocking),
        position_ids=pos_ids,
        logits_to_keep=tail_k,
        use_cache=True,
        **{kw: fcache},
    ).logits.float()
    logits_pred = logits[:, :-1, :]
    y_tail = y_mat[:, min_pos_s:].to(device, non_blocking=non_blocking)
    w_tail = w_mat[:, min_pos_s:].to(device, non_blocking=non_blocking)
    valid = y_tail != ignore
    tgt = y_tail[valid]
    pred_logits = logits_pred[valid]
    w_valid = w_tail[valid]
    ce = torch.nn.functional.cross_entropy(
        pred_logits, tgt, reduction="none", label_smoothing=float(label_smoothing)
    )
    row_scales, use_scales = _row_scales(recs, loss_norm, risk_weights, device)
    if use_scales or stats_out is not None:
        row_idx = torch.nonzero(valid, as_tuple=False)[:, 0]
        if stats_out is not None:
            for b, rec in enumerate(recs):
                m = row_idx == b
                if bool(m.any().item()):
                    stats_out.append(_record_stats(rec, pred_logits[m], tgt[m], w_valid[m], ce[m]))
        loss = (ce * w_valid * row_scales[row_idx]).sum() if use_scales else (ce * w_valid).sum()
    else:
        loss = (ce * w_valid).sum()
    if not compute_metrics and stats_out is None:
        return loss, 0, 0
    return loss, int(valid.sum()), int((pred_logits.argmax(-1) == tgt).sum())


def _batch_text_loss_full(
    model: torch.nn.Module, recs: Sequence[dict], device: str,
    label_smoothing: float = 0.0,
    loss_norm: str = "token",
    risk_weights: Sequence[float] | None = None,
    stats_out: list[dict[str, Any]] | None = None,
    compute_metrics: bool = True,
) -> tuple[torch.Tensor | None, int, int]:
    import torch

    ignore = datagen.IGNORE
    pairs = [
        (r, float(risk_weights[i]) if risk_weights is not None else 1.0)
        for i, r in enumerate(recs)
        if any(lab != ignore for lab in r["labels"][1:])
    ]
    if not pairs:
        return None, 0, 0
    active = [r for r, _ in pairs]
    active_rw = [rw for _, rw in pairs] if risk_weights is not None else None
    max_len = max(len(r["input_ids"]) for r in active)
    min_pos = min(min(j for j, lab in enumerate(r["labels"][1:]) if lab != ignore) for r in active)
    tail_k = max_len - min_pos
    bs = len(active)
    input_ids = torch.zeros((bs, max_len), dtype=torch.long)
    attention_mask = torch.zeros((bs, max_len), dtype=torch.long)
    y_mat = torch.full((bs, max_len - 1), ignore, dtype=torch.long)
    w_mat = torch.zeros((bs, max_len - 1), dtype=torch.float32)
    for b, rec in enumerate(active):
        ids = rec["input_ids"]
        n = len(ids)
        input_ids[b, :n] = torch.tensor(ids, dtype=torch.long)
        attention_mask[b, :n] = 1
        y_mat[b, :n - 1] = torch.tensor(rec["labels"][1:], dtype=torch.long)
        w_mat[b, :n - 1] = torch.tensor(rec["weights"][1:], dtype=torch.float32)
    non_blocking = torch.device(device).type == "cuda"
    pos_ids = torch.arange(max_len, dtype=torch.long, device=device).view(1, -1).expand(bs, -1)
    logits = model(
        input_ids=input_ids.to(device, non_blocking=non_blocking),
        attention_mask=attention_mask.to(device, non_blocking=non_blocking),
        position_ids=pos_ids,
        logits_to_keep=tail_k,
        use_cache=False,
    ).logits.float()
    logits_pred = logits[:, :-1, :]
    y_tail = y_mat[:, min_pos:].to(device, non_blocking=non_blocking)
    w_tail = w_mat[:, min_pos:].to(device, non_blocking=non_blocking)
    valid = y_tail != ignore
    tgt = y_tail[valid]
    pred_logits = logits_pred[valid]
    w_valid = w_tail[valid]
    ce = torch.nn.functional.cross_entropy(
        pred_logits, tgt, reduction="none", label_smoothing=float(label_smoothing)
    )
    row_scales, use_scales = _row_scales(active, loss_norm, active_rw, device)
    if use_scales or stats_out is not None:
        row_idx = torch.nonzero(valid, as_tuple=False)[:, 0]
        if stats_out is not None:
            for b, rec in enumerate(active):
                m = row_idx == b
                if bool(m.any().item()):
                    stats_out.append(_record_stats(rec, pred_logits[m], tgt[m], w_valid[m], ce[m]))
        loss = (ce * w_valid * row_scales[row_idx]).sum() if use_scales else (ce * w_valid).sum()
    else:
        loss = (ce * w_valid).sum()
    if not compute_metrics and stats_out is None:
        return loss, 0, 0
    return loss, int(valid.sum()), int((pred_logits.argmax(-1) == tgt).sum())


def _layer_populated(layer) -> bool:
    if getattr(layer, "is_initialized", False):
        return True
    rec = getattr(layer, "is_recurrent_states_initialized", None)
    if isinstance(rec, dict):
        return any(rec.values())
    if isinstance(rec, (list, tuple)):
        return any(rec)
    return False


def batch_text_loss(
    model: torch.nn.Module, recs: Sequence[dict], device: str,
    label_smoothing: float = 0.0,
    min_prefix: int = _MIN_SHARED_PREFIX,
    loss_norm: str = "token",
    risk_weights: Sequence[float] | None = None,
    stats_out: list[dict[str, Any]] | None = None,
    cache_info: dict[str, Any] | None = None,
    compute_metrics: bool = True,
) -> tuple[torch.Tensor | None, int, int]:
    """Return the combined weighted causal loss, label count and correct-token count for a batch of text-only records."""
    import torch

    ignore = datagen.IGNORE
    pairs = [
        (r, float(risk_weights[i]) if risk_weights is not None else 1.0)
        for i, r in enumerate(recs)
        if any(lab != ignore for lab in r["labels"][1:])
    ]
    if not pairs:
        return None, 0, 0
    active = [r for r, _ in pairs]
    active_rw = [rw for _, rw in pairs] if risk_weights is not None else None
    reason = "single_record"
    prefix_len = 0
    if len(active) >= 2:
        prefix_len = _common_prefix_len(active)
        if prefix_len >= min_prefix:
            built = _make_forkable_cache(model)
            if built is not None:
                pcache, oop_cls = built
                prefix_ids = torch.tensor([active[0]["input_ids"][:prefix_len]], dtype=torch.long, device=device)
                prefix_pos = torch.arange(prefix_len, dtype=torch.long, device=device).view(1, -1)
                kw = _cache_kwarg(model)
                model(
                    input_ids=prefix_ids,
                    position_ids=prefix_pos,
                    use_cache=True,
                    logits_to_keep=1,
                    **{kw: pcache},
                )
                if all(_layer_populated(layer) for layer in pcache.layers):
                    if cache_info is not None:
                        cache_info.update({"active": True, "kwarg": kw, "prefix_len": prefix_len, "batch": len(active)})
                    return _score_with_prefix_cache(
                        model,
                        active,
                        device,
                        prefix_len,
                        pcache,
                        oop_cls,
                        label_smoothing=label_smoothing,
                        loss_norm=loss_norm,
                        risk_weights=active_rw,
                        stats_out=stats_out,
                        compute_metrics=compute_metrics,
                    )
                reason = "unpopulated_layers"
            else:
                reason = "no_forkable_cache"
        else:
            reason = "short_prefix"
    if cache_info is not None:
        cache_info.update({"active": False, "reason": reason, "prefix_len": prefix_len, "batch": len(active)})
    return _batch_text_loss_full(
        model,
        active,
        device,
        label_smoothing=label_smoothing,
        loss_norm=loss_norm,
        risk_weights=active_rw,
        stats_out=stats_out,
        compute_metrics=compute_metrics,
    )


def _aggregate_group(rows: Sequence[dict[str, Any]]) -> dict[str, float | int | None]:
    count = len(rows)
    mass = sum(float(r["mass"]) for r in rows)
    loss_sum = sum(float(r["loss"]) for r in rows)
    n_tok = sum(int(r["n"]) for r in rows)
    n_hit = sum(int(r["hits"]) for r in rows)
    return {
        "records": count,
        "loss": loss_sum / mass if mass else None,
        "token_accuracy": n_hit / n_tok if n_tok else None,
        "tok0_accuracy": sum(int(r["tok0_hit"]) for r in rows) / count if count else None,
        "exact_match": sum(int(r["exact"]) for r in rows) / count if count else None,
    }


def evaluate(
    model: torch.nn.Module, records: Sequence[dict], device: str,
    processor: transformers.ProcessorMixin | None = None, batch_size: int = 32,
    min_prefix: int = _MIN_SHARED_PREFIX,
) -> dict[str, Any]:
    import torch

    model.eval()
    tot = mass = n = hit = 0.0
    per_record: list[dict[str, Any]] = []
    text_recs = [r for r in records if not (r.get("image_png") or r.get("image_path"))]
    img_recs = [r for r in records if r.get("image_png") or r.get("image_path")]
    ignore = datagen.IGNORE
    with torch.no_grad():
        buckets: dict[tuple[int, ...], list[dict]] = {}
        fallback: list[dict] = []
        for r in text_recs:
            if len(r["input_ids"]) >= min_prefix + 2 and any(lab != ignore for lab in r["labels"][1:]):
                buckets.setdefault(tuple(r["input_ids"][:min_prefix]), []).append(r)
            else:
                fallback.append(r)

        kw = _cache_kwarg(model)
        for bucket in buckets.values():
            if len(bucket) < 2:
                fallback.extend(bucket)
                continue
            prefix_len = _common_prefix_len(bucket)
            built = _make_forkable_cache(model) if prefix_len >= min_prefix else None
            if built is None:
                fallback.extend(bucket)
                continue
            pcache, oop_cls = built
            prefix_ids = torch.tensor([bucket[0]["input_ids"][:prefix_len]], dtype=torch.long, device=device)
            prefix_pos = torch.arange(prefix_len, dtype=torch.long, device=device).view(1, -1)
            model(
                input_ids=prefix_ids,
                position_ids=prefix_pos,
                use_cache=True,
                logits_to_keep=1,
                **{kw: pcache},
            )
            if not all(_layer_populated(layer) for layer in pcache.layers):
                fallback.extend(bucket)
                continue
            for start in range(0, len(bucket), batch_size):
                chunk = bucket[start:start + batch_size]
                s, k, c = _score_with_prefix_cache(
                    model, chunk, device, prefix_len, pcache, oop_cls, stats_out=per_record
                )
                tot += float(s.detach())
                mass += float(sum(sum(r["weights"][1:]) for r in chunk))
                n += k
                hit += c

        for start in range(0, len(fallback), batch_size):
            chunk = fallback[start:start + batch_size]
            s, k, c = batch_text_loss(model, chunk, device, stats_out=per_record)
            if s is not None:
                tot += float(s.detach())
            mass += float(sum(sum(r["weights"][1:]) for r in chunk))
            n += k
            hit += c
        for rec in img_recs:
            s, k, c = record_loss(model, rec, device, processor, stats_out=per_record)
            tot += float(s.detach())
            mass += float(sum(rec["weights"][1:]))
            n += k
            hit += c
    model.train()

    by_slice_rows: dict[str, list[dict[str, Any]]] = {}
    by_head_rows: dict[str, list[dict[str, Any]]] = {}
    hit_probs: list[float] = []
    miss_probs: list[float] = []
    for row in per_record:
        if row["slice"]:
            by_slice_rows.setdefault(row["slice"], []).append(row)
        by_head_rows.setdefault(row["head"], []).append(row)
        if row["exact"]:
            hit_probs.append(float(row["min_prob"]))
        else:
            miss_probs.append(float(row["min_prob"]))

    rcount = len(per_record)
    return {
        "val_loss": tot / mass if mass else None,
        "val_token_accuracy": hit / n if n else None,
        "val_records": len(records),
        "val_tok0_accuracy": sum(int(r["tok0_hit"]) for r in per_record) / rcount if rcount else None,
        "val_exact_match": sum(int(r["exact"]) for r in per_record) / rcount if rcount else None,
        "val_by_slice": {k: _aggregate_group(v) for k, v in sorted(by_slice_rows.items())},
        "val_by_head": {k: _aggregate_group(v) for k, v in sorted(by_head_rows.items())},
        "val_min_prob_hit": sum(hit_probs) / len(hit_probs) if hit_probs else None,
        "val_min_prob_miss": sum(miss_probs) / len(miss_probs) if miss_probs else None,
    }


def _swap_ema(peft_model: torch.nn.Module, ema: dict[str, torch.Tensor]) -> dict[str, torch.Tensor]:
    import torch

    backup: dict[str, torch.Tensor] = {}
    with torch.no_grad():
        for name, param in peft_model.named_parameters():
            if name in ema:
                backup[name] = param.detach().clone()
                param.copy_(ema[name].to(device=param.device, dtype=param.dtype))
    return backup


def _restore_params(peft_model: torch.nn.Module, backup: dict[str, torch.Tensor]) -> None:
    import torch

    with torch.no_grad():
        for name, param in peft_model.named_parameters():
            if name in backup:
                param.copy_(backup[name])


def _save_checkpoint(peft_model, opt, step, job, work, inputs, device, ema=None) -> Path:
    import torch

    d = Path(tempfile.mkdtemp(prefix="ckpt-", dir=work))
    peft_model.save_pretrained(d / "adapter")
    cuda_rng = torch.cuda.get_rng_state(device) if torch.device(device).type == "cuda" else None
    payload: dict[str, Any] = {"optimizer": opt.state_dict(), "rng": torch.get_rng_state(), "cuda_rng": cuda_rng}
    if ema is not None:
        payload["ema"] = {k: v.detach().cpu() for k, v in ema.items()}
    torch.save(payload, d / "optimizer.pt")
    state = {"step": step, "job_sha256": job.digest(), "inputs": inputs}
    (d / "state.json").write_text(json.dumps(state), encoding="utf-8")
    return d


def _load_checkpoint(peft_model, opt, d, device) -> dict[str, torch.Tensor] | None:
    import torch
    from peft import set_peft_model_state_dict
    from safetensors.torch import load_file

    set_peft_model_state_dict(peft_model, load_file(str(d / "adapter" / "adapter_model.safetensors")))
    saved = torch.load(d / "optimizer.pt", map_location="cpu", weights_only=True)
    opt.load_state_dict(saved["optimizer"])
    torch.set_rng_state(saved["rng"])
    if saved["cuda_rng"] is not None and torch.device(device).type == "cuda":
        torch.cuda.set_rng_state(saved["cuda_rng"], device)
    raw_ema = saved.get("ema")
    if isinstance(raw_ema, dict):
        return {k: v.to(device=device, dtype=torch.float32) for k, v in raw_ema.items()}
    return None


def _make_adamw(params: Sequence[Any], lr: float, weight_decay: float, device: str) -> Any:
    import inspect
    import torch

    if (
        torch.device(device).type == "cuda"
        and params
        and all(p.is_cuda and p.is_floating_point() for p in params)
        and "fused" in inspect.signature(torch.optim.AdamW.__init__).parameters
    ):
        try:
            return torch.optim.AdamW(params, lr=lr, weight_decay=weight_decay, fused=True)
        except (RuntimeError, TypeError):
            pass
    return torch.optim.AdamW(params, lr=lr, weight_decay=weight_decay)


def run(
    job: config.Job, work: str | Path, *,
    stop: Callable[[], bool] = lambda: False,
    base_loader: Callable[[config.Job, str], transformers.PreTrainedModel] | None = None,
    device: str | None = None,
    log: Callable[[str], None] = print,
    hf_fetch: hf.Fetch | None = None,
) -> dict:
    """Train `job` to completion or to a `stop`. Returns `{"done": bool, "step": int, "metrics": {...}}`; on completion the adapter and
    the run record are in `job.outputs`."""
    import torch

    work = Path(work)
    work.mkdir(parents=True, exist_ok=True)
    device = device or ("cuda" if torch.cuda.is_available() else "cpu")

    entries, paths, source = {}, {}, None
    if job.hf:
        got = hf.fetch_version(job.hf, work / "data", with_val=job.with_val, fetch=hf_fetch)
        paths, source = got["paths"], got["source"]
        wanted = {"train": (job.hf + "#" + hf.FILES["train"], job.train_sha256), "val": (job.hf + "#" + hf.FILES["val"], job.val_sha256)}
    else:
        wanted = {"train": (job.train, job.train_sha256), "val": (job.val, job.val_sha256)}
        for key, (uri, _) in wanted.items():
            if uri:
                suffix = Path(uri).suffix if Path(uri).suffix in (".zst", ".gz") else ""
                paths[key] = storage.get_file(uri, work / "data" / ("%s.jsonl%s" % (key, suffix)))
    for key, local in paths.items():
        uri, want = wanted[key]
        entries[key] = record.data_entry(uri, local)
        if want and entries[key]["sha256"] != want:
            raise config.ConfigError("data.%s is %s, the job file pins %s" % (key, entries[key]["sha256"], want))
    inputs = {key: entry["sha256"] for key, entry in entries.items()}
    if source:
        inputs["manifest"] = source["manifest_sha256"]
        if source["commit"]:
            inputs["dataset_commit"] = source["commit"]
    gguf_path = None
    if job.base_gguf:
        gguf_path = storage.get_file(job.base_gguf, work / "base.gguf")
        inputs["gguf"] = record.sha256_file(gguf_path)
    found = checkpoints.fetch_newest(job.checkpoints, work / "resume")
    resumed = None
    if found:
        resumed, directory = found
        state = json.loads((directory / "state.json").read_text(encoding="utf-8"))
        if state["job_sha256"] != job.digest():
            raise config.ConfigError("the newest checkpoint was written for a different job file")
        if state["step"] != resumed or state.get("inputs") != inputs:
            raise config.ConfigError("checkpoint step or input digests changed; use a new checkpoints location")

    processor = None

    def image_length(row: dict) -> int:
        nonlocal processor
        if processor is None:
            from transformers import AutoProcessor

            processor = AutoProcessor.from_pretrained(job.base_model, revision=job.base_revision)
        return vision.expanded_length(row, processor)

    train, stats = datagen.load(paths["train"], job.schedule.max_len, image_length=image_length)
    if not train:
        raise config.ConfigError("no training record fits max_len %d" % job.schedule.max_len)
    log("records: %s" % stats)
    val = []
    if "val" in paths:
        val, val_stats = datagen.load(paths["val"], job.schedule.max_len, image_length=image_length)
        log("validation records: %s" % val_stats)
        if not val:
            raise config.ConfigError("no validation record fits max_len %d" % job.schedule.max_len)

    torch.manual_seed(job.schedule.seed)
    base = base_loader(job, device) if base_loader else load_base(job, device, gguf_path)
    peft_model, adapted = wrap(base, job)
    peft_model.train()
    params = [p for p in peft_model.parameters() if p.requires_grad]
    opt = _make_adamw(params, job.schedule.lr, job.schedule.weight_decay, device)

    s = job.schedule
    ema: dict[str, torch.Tensor] | None = None
    if found:
        loaded_ema = _load_checkpoint(peft_model, opt, found[1], device)
        if s.ema_decay > 0.0:
            ema = loaded_ema if loaded_ema is not None else {
                n: p.detach().float().clone() for n, p in peft_model.named_parameters() if p.requires_grad
            }
        log("resumed from step %d" % resumed)
    elif s.ema_decay > 0.0:
        ema = {
            n: p.detach().float().clone() for n, p in peft_model.named_parameters() if p.requires_grad
        }
    rec0 = record.build(job, data=entries, resumed_from=resumed, device=device, data_source=source,
                        gguf_sha256=inputs.get("gguf"))

    step = resumed or 0
    batcher = _EpochBatcher(len(train), s.bs, s.seed)
    logged_prefix_cache = False
    while step < s.steps:
        idx = batcher.for_step(step)
        step_recs = [train[i] for i in idx]
        step_rw = [example_risk_weight(r, s) for r in step_recs]
        denom = sum(_effective_mass(r, rw, s.loss_norm) for r, rw in zip(step_recs, step_rw, strict=True))
        for g in opt.param_groups:
            g["lr"] = lr_at(job, step)
        opt.zero_grad(set_to_none=True)
        total = 0.0
        text_pairs = [
            (r, rw) for r, rw in zip(step_recs, step_rw, strict=True) if not (r.get("image_png") or r.get("image_path"))
        ]
        img_pairs = [
            (r, rw) for r, rw in zip(step_recs, step_rw, strict=True) if r.get("image_png") or r.get("image_path")
        ]
        if text_pairs:
            cache_info: dict[str, Any] | None = {} if (not logged_prefix_cache and len(text_pairs) >= 2) else None
            loss, _, _ = batch_text_loss(
                peft_model,
                [r for r, _ in text_pairs],
                device,
                label_smoothing=s.label_smoothing,
                loss_norm=s.loss_norm,
                risk_weights=[rw for _, rw in text_pairs],
                cache_info=cache_info,
                compute_metrics=False,
            )
            if cache_info:
                logged_prefix_cache = True
                if cache_info["active"]:
                    log("prefix_cache: active (kwarg=%s prefix_len=%d text_batch=%d)" % (
                        cache_info["kwarg"], cache_info["prefix_len"], cache_info["batch"]
                    ))
                else:
                    log("prefix_cache: fallback (%s prefix_len=%d text_batch=%d)" % (
                        cache_info["reason"], cache_info["prefix_len"], cache_info["batch"]
                    ))
            if loss is not None:
                (loss / denom).backward()
                total += float(loss.detach()) / denom
        for rec, rw in img_pairs:
            loss, _, _ = record_loss(
                peft_model,
                rec,
                device,
                processor,
                label_smoothing=s.label_smoothing,
                loss_norm=s.loss_norm,
                risk_weight=rw,
                compute_metrics=False,
            )
            (loss / denom).backward()
            total += float(loss.detach()) / denom
        torch.nn.utils.clip_grad_norm_(params, s.grad_clip)
        opt.step()
        if ema is not None:
            d_ema = float(s.ema_decay)
            with torch.no_grad():
                for name, param in peft_model.named_parameters():
                    if name in ema:
                        ema[name].mul_(d_ema).add_(param.detach().float(), alpha=1.0 - d_ema)
        step += 1
        log("step %d/%d loss %.4f" % (step, s.steps, total))
        halted = stop()
        if step % s.checkpoint_every == 0 or halted or step == s.steps:
            d = _save_checkpoint(peft_model, opt, step, job, work, inputs, device, ema=ema)
            checkpoints.publish(d, job.checkpoints, step, s.keep_checkpoints)
            shutil.rmtree(d, ignore_errors=True)
        if halted and step < s.steps:
            return {"done": False, "step": step, "metrics": {}}

        if s.eval_every and step < s.steps and step % s.eval_every == 0:
            if ema is not None:
                backup = _swap_ema(peft_model, ema)
                try:
                    val_metrics = evaluate(peft_model, val, device, processor)
                finally:
                    _restore_params(peft_model, backup)
            else:
                val_metrics = evaluate(peft_model, val, device, processor)
            log("validation step %d: %s" % (step, val_metrics))

    out = work / "out"
    if ema is not None:
        backup = _swap_ema(peft_model, ema)
        try:
            metrics = evaluate(peft_model, val, device, processor) if val else {}
            peft_model.save_pretrained(out / "adapter")
        finally:
            _restore_params(peft_model, backup)
    else:
        metrics = evaluate(peft_model, val, device, processor) if val else {}
        peft_model.save_pretrained(out / "adapter")
    files = {p.relative_to(out).as_posix(): record.sha256_file(p) for p in sorted((out / "adapter").rglob("*")) if p.is_file()}
    (out / "run.json").write_text(record.dumps(record.finish(rec0, steps=step, metrics=metrics, adapter_files=files)), encoding="utf-8")
    storage.put_tree(out, job.outputs)
    return {"done": True, "step": step, "metrics": metrics, "adapted_modules": adapted}
