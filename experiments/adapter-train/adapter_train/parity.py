"""Parity: does the trainer's model with the adapter say what llama.cpp says with the Q4_0 base and the adapter GGUF?

The last step of an export. Both sides run greedy on the same N prompts, as token ids (a prompt is a prefix of a datagen record's
`render.input_ids`, cut where the assistant begins), and write a JSON list of `{"id", "generated_ids": [...]}`:

    trainer side   `python -m adapter_train.parity trainer --adapter DIR --base MODEL --prompts prompts.json --out trainer.json`  (torch)
    engine side    the phone's engine (`centraid-assist-llama`, `AdapterUse::On`), run by `python -m adapter_train.parity engine --binary PATH --model GGUF --mmproj PROJECTOR --adapter GGUF --tokenizer JSON --prompts prompts.json --out engine.json`
    compare        `python -m adapter_train.parity compare trainer.json engine.json --min-match 0.9`

NOT AN EXACT MATCH BY DESIGN: the trainer holds the base in bf16 or fp32 and the phone in Q4_0, so a greedy run diverges somewhere. The
report gives, per prompt, how many leading tokens agree, and the share that agree for the first `--prefix` tokens; the gate is a floor
(`--min-match`) on that share, not equality. With `base.weights: q4_0_dequantised` (`q4_0.py`) the two sides see the same
weights and a tighter floor becomes meaningful. Needs the model weights and a trained adapter: no test here runs it end to end.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path
from typing import TYPE_CHECKING

from adapter_train import datagen, vision

if TYPE_CHECKING:
    import transformers


def agree(a: list[int], b: list[int]) -> int:
    """How many leading tokens two generations share."""
    n = 0
    for x, y in zip(a, b):
        if x != y:
            break
        n += 1
    return n


def _modality(row: dict) -> str:
    if row.get("modality") == "multimodal" or row.get("image_path") or row.get("image_png"):
        return "multimodal"
    return "text"


def compare(trainer: list[dict], engine: list[dict], *, prefix: int = 16, min_match: float = 0.9) -> dict:
    """The parity report for text and multimodal (`mmproj`) prompts.

    Both lists are matched by `id`; a prompt one side lacks is a failure, not a skip.
    When multimodal prompts are present, both text and multimodal shares must meet `min_match`.
    """
    if prefix < 1 or not 0 <= min_match <= 1:
        raise ValueError("prefix must be positive and the minimum match share between zero and one")
    by_id = {r["id"]: r for r in engine}
    rows, missing = [], []
    for r in trainer:
        other = by_id.pop(r["id"], None)
        if other is None:
            missing.append(r["id"])
            continue
        theirs = other["generated_ids"]
        want = min(prefix, len(r["generated_ids"]), len(theirs)) if (r["generated_ids"] and theirs) else 0
        n = agree(r["generated_ids"], theirs)
        modality = _modality(r) if _modality(r) == "multimodal" else _modality(other)
        rows.append({
            "id": r["id"],
            "modality": modality,
            "agree": n,
            "trainer_len": len(r["generated_ids"]),
            "engine_len": len(theirs),
            "prefix_ok": _modality(r) == _modality(other) and want > 0 and n >= want and (n >= prefix or len(theirs) == len(r["generated_ids"])),
        })
    extra = sorted(by_id)
    share = sum(1 for r in rows if r["prefix_ok"]) / len(rows) if rows else 0.0
    text_rows = [r for r in rows if r["modality"] == "text"]
    mm_rows = [r for r in rows if r["modality"] == "multimodal"]
    text_share = sum(1 for r in text_rows if r["prefix_ok"]) / len(text_rows) if text_rows else 1.0
    mm_share = sum(1 for r in mm_rows if r["prefix_ok"]) / len(mm_rows) if mm_rows else 1.0
    passed = (
        bool(rows)
        and len({r["id"] for r in trainer}) == len(trainer)
        and len({r["id"] for r in engine}) == len(engine)
        and bool(text_rows) and bool(mm_rows)
        and not missing
        and not extra
        and share >= min_match
        and (not text_rows or text_share >= min_match)
        and (not mm_rows or mm_share >= min_match)
    )
    return {
        "prompts": len(rows),
        "text_prompts": len(text_rows),
        "multimodal_prompts": len(mm_rows),
        "prefix": prefix,
        "prefix_match_share": share,
        "text_match_share": text_share,
        "multimodal_match_share": mm_share,
        "exact": sum(1 for r in rows if r["agree"] == r["trainer_len"] == r["engine_len"]),
        "missing_in_engine": missing,
        "extra_in_engine": extra,
        "min_match": min_match,
        "passed": passed,
        "rows": rows,
    }


def make_prompts(records: list[dict], n: int) -> list[dict]:
    """The first `n` records' prompts: the token ids before the first token the loss counts (where the assistant's turn begins)."""
    out = []
    for r in records:
        ids, weights = r["input_ids"], r["weights"]
        cut = next((i for i, w in enumerate(weights) if w > 0), None)
        if cut:  # a record with nothing to learn from, or one that starts on a label, has no prompt
            entry = {"id": r["id"], "prompt_ids": list(ids[:cut])}
            if r.get("image_path") or r.get("image_png"):
                if r.get("image_path"):
                    entry["image_path"] = r["image_path"]
                if "max_len" in r:
                    entry["max_len"] = r["max_len"]
                entry["modality"] = "multimodal"
                if r.get("image_png"):
                    entry["image_png"] = r["image_png"]
            out.append(entry)
    selected = out[:n]
    if n >= 2 and len(selected) >= 2 and len({_modality(r) for r in selected}) == 1:
        other = next((r for r in out[n:] if _modality(r) != _modality(selected[0])), None)
        if other is not None:
            selected[-1] = other
    return selected


def trainer_side(
    adapter_dir: str | Path | None, model: transformers.PreTrainedModel, prompts: list[dict],
    max_new_tokens: int, *, device: str = "cpu", processor: transformers.ProcessorMixin | None = None,
) -> list[dict]:
    """Greedy ids from `model` (a base, loaded as the job loaded it) with the PEFT adapter at `adapter_dir` on."""
    import torch
    from peft import PeftModel

    reference = PeftModel.from_pretrained(model, str(adapter_dir)) if adapter_dir is not None else model
    reference = reference.to(device).eval()
    out = []
    with torch.no_grad():
        for p in prompts:
            record = {**p, "input_ids": p["prompt_ids"]}
            inputs, _, _ = vision.prepare(record, processor, device)
            generated = reference.generate(**inputs, do_sample=False, max_new_tokens=max_new_tokens)
            row = {"id": p["id"], "generated_ids": generated[0, inputs["input_ids"].shape[1]:].tolist(),
                   "modality": _modality(p)}
            out.append(row)
    return out


def engine_side(
    binary: str | Path, model: str | Path, mmproj: str | Path | None, adapter: str | Path | None,
    tokenizer_path: str | Path, prompts: list[dict], max_new_tokens: int,
) -> list[dict]:
    """Collect the actual sampled llama.cpp IDs. Retokenizing decoded output loses information."""
    import base64
    from tokenizers import Tokenizer

    tokenizer = Tokenizer.from_file(str(tokenizer_path))
    command = [str(binary), "--model", str(model)]
    if mmproj:
        command.extend(["--mmproj", str(mmproj)])
    if adapter:
        command.extend(["--adapter", str(adapter)])
    records = []
    ids = set()
    for row in prompts:
        if row["id"] in ids:
            raise ValueError(f"duplicate prompt ID {row['id']}")
        ids.add(row["id"])
        prompt = tokenizer.decode(row["prompt_ids"], skip_special_tokens=False)
        if tokenizer.encode(prompt, add_special_tokens=False).ids != row["prompt_ids"]:
            raise ValueError(f"{row['id']}: tokenizer did not reproduce prompt IDs")
        req = {"dynamic_prompt": prompt, "return_ids": True, "lora_on": bool(adapter),
               "max_tokens": max_new_tokens, "stop": ["<|im_end|>"]}
        if _modality(row) == "multimodal":
            if not mmproj:
                raise ValueError("image parity requires --mmproj")
            marker = "<|im_start|>user\n<|vision_start|><|image_pad|><|vision_end|>"
            if prompt.count(marker) != 1:
                raise ValueError(f"{row['id']}: expected one trusted image slot")
            req["dynamic_prompt"] = prompt.replace(marker, "<|im_start|>user\n<__media__>", 1)
            req["image_png"] = row.get("image_png") or base64.b64encode(Path(row["image_path"]).read_bytes()).decode("ascii")
        records.append(req)
    lines = "".join(json.dumps(r) + "\n" for r in records)
    process = subprocess.run(command, input=lines, stdout=subprocess.PIPE, encoding="utf-8", check=True)
    replies = [json.loads(line) for line in process.stdout.splitlines() if line.strip()]
    if not replies or not replies[0].get("ready") or len(replies) != len(prompts) + 1:
        raise RuntimeError("incomplete response from assist-step")
    out = []
    for row, reply in zip(prompts, replies[1:]):
        tokens = reply.get("generated_ids")
        if "error" in reply or not tokens:
            raise RuntimeError(f"{row['id']}: {reply.get('error', 'engine returned no token IDs')}")
        out.append({"id": row["id"], "modality": _modality(row), "generated_ids": tokens})
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("compare")
    c.add_argument("trainer")
    c.add_argument("engine")
    c.add_argument("--prefix", type=int, default=16)
    c.add_argument("--min-match", type=float, default=0.9)
    m = sub.add_parser("prompts", help="cut N prompts from a datagen val file")
    m.add_argument("--data", required=True, help="a local val.jsonl or val.jsonl.zst")
    m.add_argument("--n", type=int, default=20)
    m.add_argument("--max-len", type=int, default=2048)
    m.add_argument("--out", required=True)
    t = sub.add_parser("trainer")
    adapters = t.add_mutually_exclusive_group(required=True)
    adapters.add_argument("--adapter", help="PEFT adapter directory")
    adapters.add_argument("--base-only", action="store_true", help="diagnose the base without an adapter")
    t.add_argument("--base", required=True)
    t.add_argument("--revision", required=True)
    t.add_argument("--device", default="cpu", help="torch device for greedy generation")
    t.add_argument("--prompts", required=True)
    t.add_argument("--out", required=True)
    t.add_argument("--max-new-tokens", type=int, default=64)
    t.add_argument("--gguf", default=None, help="the phone's Q4_0 GGUF: load the base as a q4_0_dequantised job did, so both sides see the same weights")
    e = sub.add_parser("engine", help="collect greedy native token IDs from the phone engine")
    e.add_argument("--binary", required=True, help="path to assist-step built with the engine feature")
    e.add_argument("--model", required=True)
    e.add_argument("--mmproj")
    adapters = e.add_mutually_exclusive_group(required=True)
    adapters.add_argument("--adapter", help="exported GGUF adapter file")
    adapters.add_argument("--base-only", action="store_true")
    e.add_argument("--tokenizer", required=True, help="pinned Qwen tokenizer.json")
    e.add_argument("--prompts", required=True)
    e.add_argument("--out", required=True)
    e.add_argument("--max-new-tokens", type=int, default=64)
    a = ap.parse_args(argv)
    if a.cmd == "compare":
        report = compare(
            json.loads(Path(a.trainer).read_text(encoding="utf-8")),
            json.loads(Path(a.engine).read_text(encoding="utf-8")),
            prefix=a.prefix, min_match=a.min_match,
        )
        print(json.dumps({k: v for k, v in report.items() if k != "rows"}, indent=1))
        return 0 if report["passed"] else 1
    if a.cmd == "prompts":
        records = datagen.load(a.data, a.max_len)[0]
        prompts = make_prompts(records, a.n)
        Path(a.out).write_text(json.dumps(prompts), encoding="utf-8")
        print("%d prompts" % len(prompts))
        return 0 if len(prompts) == a.n else 1
    if a.cmd == "engine":
        results = engine_side(a.binary, a.model, a.mmproj, a.adapter, a.tokenizer,
                              json.loads(Path(a.prompts).read_text(encoding="utf-8")), a.max_new_tokens)
        Path(a.out).write_text(json.dumps(results), encoding="utf-8")
        return 0
    from transformers import AutoModelForImageTextToText, AutoProcessor

    model = AutoModelForImageTextToText.from_pretrained(a.base, revision=a.revision)
    if a.gguf:
        import torch  # noqa: PLC0415

        from adapter_train import q4_0  # noqa: PLC0415

        q4_0.load_into(model, q4_0.read_tensors(a.gguf), torch=torch)
    processor = AutoProcessor.from_pretrained(a.base, revision=a.revision)
    prompts = json.loads(Path(a.prompts).read_text(encoding="utf-8"))
    results = trainer_side(a.adapter, model, prompts, a.max_new_tokens, processor=processor, device=a.device)
    Path(a.out).write_text(json.dumps(results), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
