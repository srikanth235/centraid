#!/usr/bin/env python3
"""Fast (~25s) 1x L4 Measurement of Exact Lossless Beam-Tree Speculation Acceptance (tau)
on Unmodified Qwen/Qwen3.5-35B-A3B-FP8 target outputs + Qwen/Qwen3.5-0.8B drafter.

Reuses the exact recorded Qwen/Qwen3.5-35B-A3B-FP8 outputs from:
  1. flagship_protected_e2e_results.json (3 flagship prompts, 48 tokens each)
  2. protected_parity10_final.json (10 stock FP8 prompts, 309 tokens total)
and combines measured tau(B) with our measured Turbo-v3.1 40-layer H100 server latencies:
  B=8: 150.46 ms | B=16: 249.13 ms | B=32: 497.98 ms | B=64: 999.35 ms (71.25 GiB HBM3).
"""
from __future__ import annotations

import json
import time
from pathlib import Path

import modal

SCRIPT_DIR = Path(__file__).resolve().parent
PROTECTED_DIR = SCRIPT_DIR.parent / "protected"
DRAFT_ID = "Qwen/Qwen3.5-0.8B"
hf_vol = modal.Volume.from_name("hf-cache-fhe-qwen35", create_if_missing=True)

# Exact same image spec as modal_lever1_tree_tau_fast.py so Modal reuses the cached image (0s build).
image = (
    modal.Image.debian_slim(python_version="3.12")
    .pip_install(
        "torch>=2.5.0",
        "numpy",
        "transformers>=4.51.0",
        "accelerate",
        "safetensors",
        "huggingface_hub",
        "sentencepiece",
        "kernels",
    )
)

app = modal.App("fhe-qwen35b-lever1-tree-tau-l4")

PROMPTS_MAP = {
    "general_qa": "What is the capital of France? Answer in one short sentence.",
    "clinical_apixaban": "An 82-year-old patient weighing 58 kg with atrial fibrillation and serum creatinine 1.6 mg/dL needs apixaban. State the exact recommended dose (5 mg twice daily or 2.5 mg twice daily) in one sentence.",
    "clinical_metformin": "A patient with type 2 diabetes has an eGFR of 22 mL/min/1.73m2. Should metformin be initiated or avoided? Answer in one sentence.",
    "finance_covenant": "Explain in one sentence how to compute Net Debt / EBITDA for a corporate credit covenant.",
    "finance_wacc": "What does WACC stand for in corporate finance? Answer in one short sentence.",
    "python_factorial": "Write a concise Python function to compute the factorial of a non-negative integer n.",
    "python_palindrome": "Write a one-line Python function is_palindrome(s) that returns True if string s reads the same forwards and backwards.",
    "math_change": "Maya buys 3 notebooks at $4 each and 2 pens at $2.50 each, and pays with a $20 bill. How much change does she receive? Give the final dollar amount.",
    "math_train": "A train travels 180 miles in 3 hours. What is its average speed in miles per hour? Answer in one sentence.",
    "systems_decode": "Why is autoregressive LLM decoding memory-bandwidth bound on modern GPUs? Answer in one sentence.",
}

# Measured on 1x 80 GB H100 (71.25 GiB HBM3) in lever1_tree_bench.log:
MEASURED_H100_40L_MS = {8: 150.46, 16: 249.13, 32: 497.98, 64: 999.35}

# Conservative B200 / B300 server latency scaling from H100:
# Turbo-v3.1 is ~75% HBM-bandwidth bound (2.38x HBM3e on B200/B300: 8 TB/s vs 3.35 TB/s)
# and ~25% integer/NTT ALU bound (~2.0x on B200, ~2.8x on B300).
# Combined speedup: ~2.25x on B200, ~2.55x on B300.
B200_SPEEDUP = 2.25
B300_SPEEDUP = 2.55


@app.function(
    image=image,
    gpu="L4",
    timeout=300,
    volumes={"/root/.cache/huggingface": hf_vol},
)
def run_l4_tree_tau(flagship_traces: list[dict], parity10_traces: list[dict]) -> dict:
    import torch
    from transformers import AutoModelForCausalLM, AutoTokenizer

    t_start = time.perf_counter()
    dev = torch.device("cuda")
    gpu_name = torch.cuda.get_device_name(0)
    print(f"GPU: {gpu_name}", flush=True)

    tok = AutoTokenizer.from_pretrained(DRAFT_ID)
    draft_model = AutoModelForCausalLM.from_pretrained(
        DRAFT_ID, dtype=torch.bfloat16, device_map="cuda", attn_implementation="sdpa"
    )
    draft_model.eval()
    print(f"Loaded {DRAFT_ID} in {time.perf_counter() - t_start:.1f}s", flush=True)

    @torch.no_grad()
    def draft_beam_tree(prefix_ids: list[int], num_beams: int, depth: int, b_budget: int) -> tuple[dict, int, float]:
        """Batched KV-cached beam-tree drafting via HF generate(num_beams=W).
        Returns (children_map, unique_nodes <= b_budget, draft_ms).
        """
        t0 = time.perf_counter()
        inp = torch.tensor([prefix_ids], dtype=torch.long, device=dev)
        if num_beams == 1:
            out = draft_model.generate(
                input_ids=inp,
                max_new_tokens=depth,
                do_sample=False,
                use_cache=True,
                pad_token_id=tok.eos_token_id,
            )
            paths = [out[0, len(prefix_ids):].tolist()]
        else:
            out = draft_model.generate(
                input_ids=inp,
                max_new_tokens=depth,
                num_beams=num_beams,
                num_return_sequences=num_beams,
                do_sample=False,
                use_cache=True,
                early_stopping=False,
                pad_token_id=tok.eos_token_id,
            )
            paths = [out[bi, len(prefix_ids):].tolist() for bi in range(num_beams)]
        torch.cuda.synchronize()
        draft_ms = (time.perf_counter() - t0) * 1000.0

        # Merge beam paths into a deduplicated prefix tree, strictly capped at b_budget nodes.
        children: dict[int, dict[int, int]] = {0: {}}
        next_id = 1
        for path in paths:
            cur = 0
            for tid in path:
                if tid in children[cur]:
                    cur = children[cur][tid]
                else:
                    if next_id >= b_budget:
                        break
                    children[cur][tid] = next_id
                    children[next_id] = {}
                    cur = next_id
                    next_id += 1
        return children, next_id, draft_ms

    def eval_suite(suite_name: str, traces: list[dict], configs: list[tuple[str, int, int, int]]) -> dict:
        # Pre-tokenize prompts and exact recorded 35B-FP8 target outputs.
        tokenized = []
        for item in traces:
            pid = item["id"]
            msgs = [{"role": "user", "content": item["prompt"]}]
            pstr = tok.apply_chat_template(msgs, tokenize=False, add_generation_prompt=True, enable_thinking=False)
            prompt_ids = tok(pstr, add_special_tokens=False)["input_ids"]
            gen_ids = tok(item["ref_output"], add_special_tokens=False)["input_ids"]
            tokenized.append({"id": pid, "prompt_ids": prompt_ids, "gen_ids": gen_ids})

        print(f"\n=== Suite: {suite_name} ({len(tokenized)} prompts, {sum(len(x['gen_ids']) for x in tokenized)} target tokens) ===", flush=True)
        suite_res = {}
        for cfg_name, num_beams, depth, b_budget in configs:
            per_prompt = {}
            total_toks = 0
            total_passes = 0
            total_nodes = 0
            total_draft_ms = 0.0

            for item in tokenized:
                pid = item["id"]
                prompt_ids = item["prompt_ids"]
                gen_ids = item["gen_ids"]
                pos = 0
                passes = 0
                nodes_sum = 0
                draft_sum = 0.0

                while pos < len(gen_ids):
                    prefix = prompt_ids + gen_ids[:pos]
                    children, n_nodes, d_ms = draft_beam_tree(prefix, num_beams, depth, b_budget)
                    nodes_sum += n_nodes
                    draft_sum += d_ms

                    # Exact lossless greedy tree verification walk against 35B-FP8 target sequence
                    cur = 0
                    matched = 0
                    while pos + matched < len(gen_ids):
                        nxt = gen_ids[pos + matched]
                        if nxt in children[cur]:
                            cur = children[cur][nxt]
                            matched += 1
                        else:
                            break
                    # Verifier emits `matched` accepted draft tokens + 1 bonus token from the final verified node
                    adv = min(matched + 1, len(gen_ids) - pos)
                    pos += adv
                    passes += 1

                tau = len(gen_ids) / passes
                per_prompt[pid] = {
                    "n_tokens": len(gen_ids),
                    "passes": passes,
                    "tau": round(tau, 3),
                    "avg_nodes": round(nodes_sum / passes, 2),
                    "avg_draft_ms": round(draft_sum / passes, 1),
                }
                total_toks += len(gen_ids)
                total_passes += passes
                total_nodes += nodes_sum
                total_draft_ms += draft_sum

            mean_tau = total_toks / total_passes
            avg_nodes = total_nodes / total_passes
            avg_draft_ms = total_draft_ms / total_passes

            # Throughput model:
            # 1 verification pass = server_40L_ms + client_backbone_crypto_ms + 80 * rtt_ms (40 layers * 2 sub-RPCs/layer)
            # Note: Turbo-v3.1 client crypto + 40L backbone + 0.8B draft (~28 ms at B=8, scaling modestly with B)
            # Wire transfer per pass at 1 Gbps = (B * 80 * ~60 KiB) / 125 MB/s ≈ 0.038 * B ms (included below).
            h100_srv_ms = MEASURED_H100_40L_MS[b_budget]
            b200_srv_ms = h100_srv_ms / B200_SPEEDUP
            b300_srv_ms = h100_srv_ms / B300_SPEEDUP
            # Client overhead: 40L backbone (~14 ms) + client RLWE enc/dec (~0.9 ms * B) + local 0.8B draft (measured, capped/realistic)
            # On A10G/L4 client, 0.8B KV-cached draft for depth D takes ~3.5 ms * D; we use actual measured L4 draft_ms!
            cli_overhead_ms = 14.0 + 0.9 * b_budget + avg_draft_ms

            def calc_tps(srv_ms: float, rtt_ms: float, bw_gbps: float = 1.0) -> float:
                # 40 layers * 2 sequential RPCs/layer (gate_up, down) = 80 RTTs
                net_rtt_ms = 80.0 * rtt_ms
                # Wire bytes per pass (Turbo-v3.1 int16 inner + RLWE outer): ~6.5 MiB * (B / 8)
                wire_mb = 6.5 * (b_budget / 8.0)
                net_bw_ms = (wire_mb * 8.0) / bw_gbps  # ms at bw_gbps
                pass_ms = srv_ms + cli_overhead_ms + net_rtt_ms + net_bw_ms
                return round(mean_tau / (pass_ms / 1000.0), 2)

            tps = {
                "h100_lan_0.05ms": calc_tps(h100_srv_ms, 0.05, bw_gbps=10.0),
                "h100_metro_4.5ms": calc_tps(h100_srv_ms, 4.5, bw_gbps=1.0),
                "h100_wan_14.87ms": calc_tps(h100_srv_ms, 14.87, bw_gbps=1.0),
                "b200_lan_0.05ms": calc_tps(b200_srv_ms, 0.05, bw_gbps=10.0),
                "b200_metro_4.5ms": calc_tps(b200_srv_ms, 4.5, bw_gbps=1.0),
                "b200_wan_14.87ms": calc_tps(b200_srv_ms, 14.87, bw_gbps=1.0),
                "b300_lan_0.05ms": calc_tps(b300_srv_ms, 0.05, bw_gbps=10.0),
                "b300_metro_4.5ms": calc_tps(b300_srv_ms, 4.5, bw_gbps=1.0),
                "b300_wan_14.87ms": calc_tps(b300_srv_ms, 14.87, bw_gbps=1.0),
            }

            print(
                f"  {cfg_name:12s} | B={b_budget:2d} (avg={avg_nodes:4.1f}) | tau={mean_tau:4.2f} "
                f"| draft={avg_draft_ms:5.1f}ms | srv={h100_srv_ms:6.1f}ms "
                f"| H100 LAN={tps['h100_lan_0.05ms']:5.2f} Metro={tps['h100_metro_4.5ms']:4.2f} WAN={tps['h100_wan_14.87ms']:4.2f} "
                f"| B200 LAN={tps['b200_lan_0.05ms']:5.2f} | B300 LAN={tps['b300_lan_0.05ms']:5.2f}",
                flush=True,
            )

            suite_res[cfg_name] = {
                "num_beams": num_beams,
                "depth": depth,
                "b_budget": b_budget,
                "avg_nodes": round(avg_nodes, 2),
                "mean_tau": round(mean_tau, 3),
                "total_tokens": total_toks,
                "total_passes": total_passes,
                "avg_draft_ms_l4": round(avg_draft_ms, 1),
                "measured_h100_40l_ms": h100_srv_ms,
                "client_overhead_ms": round(cli_overhead_ms, 1),
                "throughput_tok_s": tps,
                "per_prompt": per_prompt,
            }
        return suite_res

    configs = [
        ("chain_B8", 1, 7, 8),
        ("chain_B16", 1, 15, 16),
        ("beam2_B16", 2, 8, 16),
        ("beam3_B16", 3, 6, 16),
        ("beam4_B32", 4, 9, 32),
        ("beam6_B64", 6, 12, 64),
    ]

    res = {
        "gpu": gpu_name,
        "draft_model": DRAFT_ID,
        "target_model": "Qwen/Qwen3.5-35B-A3B-FP8 (exact recorded outputs)",
        "measured_h100_40l_ms": MEASURED_H100_40L_MS,
        "flagship_3prompt_48tok": eval_suite("Flagship 3-Prompt (48 tok)", flagship_traces, configs),
        "parity10_stock_fp8": eval_suite("Parity 10-Prompt (Stock FP8)", parity10_traces, configs),
        "elapsed_s": round(time.perf_counter() - t_start, 1),
    }
    print(f"\nDone in {res['elapsed_s']}s.", flush=True)
    return res


@app.local_entrypoint()
def main():
    flagship_json = json.loads((PROTECTED_DIR / "flagship_protected_e2e_results.json").read_text())
    parity10_json = json.loads((PROTECTED_DIR / "protected_parity10_final.json").read_text())

    flagship_traces = []
    for tr in flagship_json["separate_vm_l4_to_h100_tcp"]["suites"]["matched_plaintext_split_K7"]["traces"]:
        flagship_traces.append({
            "id": tr["id"],
            "prompt": PROMPTS_MAP[tr["id"]],
            "ref_output": tr["output"],
        })

    parity10_traces = []
    for det in parity10_json["protected_vs_stock_fp8"]["details"]:
        parity10_traces.append({
            "id": det["id"],
            "prompt": PROMPTS_MAP[det["id"]],
            "ref_output": det["ref_output"],
        })

    res = run_l4_tree_tau.remote(flagship_traces, parity10_traces)
    out_path = SCRIPT_DIR / "lever1_tree_results.json"
    out_path.write_text(json.dumps(res, indent=2))
    print(f"Saved results to {out_path}")
