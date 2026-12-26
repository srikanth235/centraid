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
import os
import random
import shutil
import tempfile
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import TYPE_CHECKING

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


def lr_at(job: config.Job, step: int) -> float:
    """Linear warmup, then cosine down to a tenth of the learning rate."""
    s = job.schedule
    if step < s.warmup:
        return s.lr * (step + 1) / s.warmup
    t = (step - s.warmup) / max(1, s.steps - s.warmup)
    return s.lr * (0.1 + 0.9 * 0.5 * (1 + math.cos(math.pi * min(1.0, t))))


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
    gc_env = os.environ.get("ADAPTER_TRAIN_GRAD_CKPT", "1").strip().lower()
    if gc_env not in ("0", "false", "off", "no"):
        model.gradient_checkpointing_enable(gradient_checkpointing_kwargs={"use_reentrant": False})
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
    return (ce * w).sum(), int(pos.numel()), int((logits.argmax(-1) == tgt).sum())


def batch_text_loss(
    model: torch.nn.Module, recs: Sequence[dict], device: str,
    label_smoothing: float = 0.0,
) -> tuple[torch.Tensor | None, int, int]:
    """Return the combined weighted causal loss, label count and correct-token count for a batch of text-only records."""
    import torch

    ignore = datagen.IGNORE
    active = [r for r in recs if any(lab != ignore for lab in r["labels"][1:])]
    if not active:
        return None, 0, 0
    max_len = max(len(r["input_ids"]) for r in active)
    min_pos = min(min(j for j, lab in enumerate(r["labels"][1:]) if lab != ignore) for r in active)
    tail_k = max_len - min_pos
    bs = len(active)
    input_ids = torch.zeros((bs, max_len), dtype=torch.long, device=device)
    attention_mask = torch.zeros((bs, max_len), dtype=torch.long, device=device)
    y_mat = torch.full((bs, max_len - 1), ignore, dtype=torch.long, device=device)
    w_mat = torch.zeros((bs, max_len - 1), dtype=torch.float32, device=device)
    for b, rec in enumerate(active):
        ids = rec["input_ids"]
        n = len(ids)
        input_ids[b, :n] = torch.tensor(ids, dtype=torch.long, device=device)
        attention_mask[b, :n] = 1
        y_mat[b, :n - 1] = torch.tensor(rec["labels"][1:], dtype=torch.long, device=device)
        w_mat[b, :n - 1] = torch.tensor(rec["weights"][1:], dtype=torch.float32, device=device)
    logits = model(input_ids=input_ids, attention_mask=attention_mask, logits_to_keep=tail_k, use_cache=False).logits.float()
    logits_pred = logits[:, :-1, :]
    y_tail = y_mat[:, min_pos:]
    w_tail = w_mat[:, min_pos:]
    valid = y_tail != ignore
    tgt = y_tail[valid]
    pred_logits = logits_pred[valid]
    ce = torch.nn.functional.cross_entropy(pred_logits, tgt, reduction="none", label_smoothing=float(label_smoothing))
    loss = (ce * w_tail[valid]).sum()
    return loss, int(valid.sum()), int((pred_logits.argmax(-1) == tgt).sum())


def evaluate(
    model: torch.nn.Module, records: Sequence[dict], device: str,
    processor: transformers.ProcessorMixin | None = None, batch_size: int = 8,
) -> dict[str, float | int | None]:
    import torch

    model.eval()
    tot = mass = n = hit = 0.0
    text_recs = [r for r in records if not (r.get("image_png") or r.get("image_path"))]
    img_recs = [r for r in records if r.get("image_png") or r.get("image_path")]
    with torch.no_grad():
        for start in range(0, len(text_recs), batch_size):
            chunk = text_recs[start:start + batch_size]
            s, k, c = batch_text_loss(model, chunk, device)
            if s is not None:
                tot += float(s.detach())
            mass += float(sum(sum(r["weights"][1:]) for r in chunk))
            n += k
            hit += c
        for rec in img_recs:
            s, k, c = record_loss(model, rec, device, processor)
            tot += float(s.detach())
            mass += float(sum(rec["weights"][1:]))
            n += k
            hit += c
    model.train()
    return {"val_loss": tot / mass if mass else None, "val_token_accuracy": hit / n if n else None, "val_records": len(records)}


def _save_checkpoint(peft_model, opt, step, job, work, inputs, device) -> Path:
    import torch

    d = Path(tempfile.mkdtemp(prefix="ckpt-", dir=work))
    peft_model.save_pretrained(d / "adapter")
    cuda_rng = torch.cuda.get_rng_state(device) if torch.device(device).type == "cuda" else None
    torch.save({"optimizer": opt.state_dict(), "rng": torch.get_rng_state(), "cuda_rng": cuda_rng}, d / "optimizer.pt")
    state = {"step": step, "job_sha256": job.digest(), "inputs": inputs}
    (d / "state.json").write_text(json.dumps(state), encoding="utf-8")
    return d


def _load_checkpoint(peft_model, opt, d, device) -> None:
    import torch
    from peft import set_peft_model_state_dict
    from safetensors.torch import load_file

    set_peft_model_state_dict(peft_model, load_file(str(d / "adapter" / "adapter_model.safetensors")))
    saved = torch.load(d / "optimizer.pt", map_location="cpu", weights_only=True)
    opt.load_state_dict(saved["optimizer"])
    torch.set_rng_state(saved["rng"])
    if saved["cuda_rng"] is not None and torch.device(device).type == "cuda":
        torch.cuda.set_rng_state(saved["cuda_rng"], device)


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
    opt = torch.optim.AdamW(params, lr=job.schedule.lr, weight_decay=0.0)

    if found:
        _load_checkpoint(peft_model, opt, found[1], device)
        log("resumed from step %d" % resumed)
    rec0 = record.build(job, data=entries, resumed_from=resumed, device=device, data_source=source,
                        gguf_sha256=inputs.get("gguf"))

    s = job.schedule
    step = resumed or 0
    while step < s.steps:
        idx = batch_for_step(len(train), s.bs, s.seed, step)
        step_recs = [train[i] for i in idx]
        mass = sum(sum(r["weights"][1:]) for r in step_recs)
        for g in opt.param_groups:
            g["lr"] = lr_at(job, step)
        opt.zero_grad(set_to_none=True)
        total = 0.0
        text_recs = [r for r in step_recs if not (r.get("image_png") or r.get("image_path"))]
        img_recs = [r for r in step_recs if r.get("image_png") or r.get("image_path")]
        if text_recs:
            loss, _, _ = batch_text_loss(peft_model, text_recs, device, label_smoothing=s.label_smoothing)
            if loss is not None:
                (loss / mass).backward()
                total += float(loss.detach()) / mass
        for rec in img_recs:
            loss, _, _ = record_loss(peft_model, rec, device, processor, label_smoothing=s.label_smoothing)
            (loss / mass).backward()
            total += float(loss.detach()) / mass
        torch.nn.utils.clip_grad_norm_(params, s.grad_clip)
        opt.step()
        step += 1
        log("step %d/%d loss %.4f" % (step, s.steps, total))
        halted = stop()
        if step % s.checkpoint_every == 0 or halted or step == s.steps:
            d = _save_checkpoint(peft_model, opt, step, job, work, inputs, device)
            checkpoints.publish(d, job.checkpoints, step, s.keep_checkpoints)
            shutil.rmtree(d, ignore_errors=True)
        if halted and step < s.steps:
            return {"done": False, "step": step, "metrics": {}}

        if s.eval_every and step < s.steps and step % s.eval_every == 0:
            log("validation step %d: %s" % (step, evaluate(peft_model, val, device, processor)))

    metrics = evaluate(peft_model, val, device, processor) if val else {}
    out = work / "out"
    peft_model.save_pretrained(out / "adapter")
    files = {p.relative_to(out).as_posix(): record.sha256_file(p) for p in sorted((out / "adapter").rglob("*")) if p.is_file()}
    (out / "run.json").write_text(record.dumps(record.finish(rec0, steps=step, metrics=metrics, adapter_files=files)), encoding="utf-8")
    storage.put_tree(out, job.outputs)
    return {"done": True, "step": step, "metrics": metrics, "adapted_modules": adapted}
