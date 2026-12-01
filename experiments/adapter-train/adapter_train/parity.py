"""Parity: does the trainer's model with the adapter say what llama.cpp says with the Q4_0 base and the adapter GGUF?

The last step of an export. Both sides run greedy on the same N prompts, as token ids (a prompt is a prefix of a datagen record's
`render.input_ids`, cut where the assistant begins), and write a JSON list of `{"id", "generated_ids": [...]}`:

    trainer side   `python -m adapter_train.parity trainer --adapter DIR --base MODEL --prompts prompts.json --out trainer.json`  (torch)
    engine side    the phone's engine (`centraid-assist-llama`, `AdapterUse::On`), run by `assist-eval --adapter` (Part F) or `assist-step`
    compare        `python -m adapter_train.parity compare trainer.json engine.json --min-match 0.9`

NOT AN EXACT MATCH BY DESIGN: the trainer holds the base in bf16 or fp32 and the phone in Q4_0, so a greedy run diverges somewhere. The
report gives, per prompt, how many leading tokens agree, and the share that agree for the first `--prefix` tokens; the gate is a floor
(`--min-match`) on that share, not equality. With `base.weights: q4_0_dequantised` (`q4_0.py`) the two sides see the same
weights and a tighter floor becomes meaningful. Needs the model weights and a trained adapter: no test here runs it end to end.
"""
from __future__ import annotations

import argparse
import json
import sys


def agree(a: list[int], b: list[int]) -> int:
    """How many leading tokens two generations share."""
    n = 0
    for x, y in zip(a, b):
        if x != y:
            break
        n += 1
    return n


def _modality(row: dict) -> str:
    if row.get("modality") == "multimodal" or row.get("image_path"):
        return "multimodal"
    return "text"


def compare(trainer: list[dict], engine: list[dict], *, prefix: int = 16, min_match: float = 0.9) -> dict:
    """The parity report for text and multimodal (`mmproj`) prompts.

    Both lists are matched by `id`; a prompt one side lacks is a failure, not a skip.
    When multimodal prompts are present, both text and multimodal shares must meet `min_match`.
    """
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
            "prefix_ok": want > 0 and n >= want,
        })
    extra = sorted(by_id)
    share = sum(1 for r in rows if r["prefix_ok"]) / len(rows) if rows else 0.0
    text_rows = [r for r in rows if r["modality"] == "text"]
    mm_rows = [r for r in rows if r["modality"] == "multimodal"]
    text_share = sum(1 for r in text_rows if r["prefix_ok"]) / len(text_rows) if text_rows else 1.0
    mm_share = sum(1 for r in mm_rows if r["prefix_ok"]) / len(mm_rows) if mm_rows else 1.0
    passed = (
        bool(rows)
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
            if r.get("image_path"):
                entry["image_path"] = r["image_path"]
                entry["modality"] = "multimodal"
            out.append(entry)
        if len(out) == n:
            break
    return out


def trainer_side(adapter_dir, model, prompts: list[dict], max_new_tokens: int, *, device="cpu", mmproj: str | None = None) -> list[dict]:
    """Greedy ids from `model` (a base, loaded as the job loaded it) with the PEFT adapter at `adapter_dir` on."""
    import torch
    from peft import PeftModel

    peft_model = PeftModel.from_pretrained(model, str(adapter_dir)).to(device).eval()
    out = []
    with torch.no_grad():
        for p in prompts:
            ids = torch.tensor([p["prompt_ids"]], device=device)
            gen = peft_model.generate(input_ids=ids, attention_mask=torch.ones_like(ids), do_sample=False, max_new_tokens=max_new_tokens)
            row = {"id": p["id"], "generated_ids": gen[0, ids.shape[1]:].tolist()}
            if p.get("image_path") or mmproj:
                row["modality"] = "multimodal" if p.get("image_path") else "text"
            out.append(row)
    return out


def main(argv=None) -> int:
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
    t.add_argument("--adapter", required=True)
    t.add_argument("--base", required=True)
    t.add_argument("--revision", required=True)
    t.add_argument("--prompts", required=True)
    t.add_argument("--out", required=True)
    t.add_argument("--max-new-tokens", type=int, default=64)
    t.add_argument("--gguf", default=None, help="the phone's Q4_0 GGUF: load the base as a q4_0_dequantised job did, so both sides see the same weights")
    t.add_argument("--mmproj", default=None, help="the phone's mmproj GGUF for multimodal (S10) parity runs")
    a = ap.parse_args(argv)
    if a.cmd == "compare":
        report = compare(json.load(open(a.trainer)), json.load(open(a.engine)), prefix=a.prefix, min_match=a.min_match)
        print(json.dumps({k: v for k, v in report.items() if k != "rows"}, indent=1))
        return 0 if report["passed"] else 1
    if a.cmd == "prompts":
        from .trainer import _datagen  # noqa: PLC0415

        records = _datagen().load(a.data, a.max_len)[0]
        prompts = make_prompts(records, a.n)
        json.dump(prompts, open(a.out, "w"))
        print("%d prompts" % len(prompts))
        return 0 if len(prompts) == a.n else 1
    from transformers import AutoModelForCausalLM

    model = AutoModelForCausalLM.from_pretrained(a.base, revision=a.revision)
    if a.gguf:
        import torch  # noqa: PLC0415

        from . import q4_0  # noqa: PLC0415

        q4_0.load_into(model, q4_0.read_tensors(a.gguf), torch=torch)
    json.dump(trainer_side(a.adapter, model, json.load(open(a.prompts)), a.max_new_tokens, mmproj=a.mmproj), open(a.out, "w"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
