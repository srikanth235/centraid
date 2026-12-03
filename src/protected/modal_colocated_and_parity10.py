#!/usr/bin/env python3
"""Phase B + Phase C Completion Runner on 1x H100 80GB (~2.8 min):
  - Enforces torch.cuda.set_per_process_memory_fraction(0.58, 0) on BlindH100Server (45.9 GiB cap for 31.03 GiB weights),
    guaranteeing >33 GiB free HBM3 for Colocated-2PID Client Process (which uses 9.18 GiB).
  - Runs Colocated Same-H100 Two-Process (Model B, 127.0.0.1 TCP):
      1. Matched Optimized Plaintext INT8 Split (K=7, B=8, 3 prompts x 48 tok)
      2. Genuine Protected Zero-Hint Outer-RLWE Split (K=7, B=8, 3 prompts x 48 tok, 100% online fresh CRS masks)
      3. Sustained 128-Token Generation (Plaintext + Protected Outer-RLWE)
      4. 10-Prompt Standardized Parity Suite (Plaintext + Protected Outer-RLWE, identical K=7/B=8 speed config)
  - Runs Unmodified Stock Qwen/Qwen3.5-35B-A3B-FP8 on the exact same 10 prompts and merges with the completed
    Phase A Separate-VM (NVIDIA L4 <-> NVIDIA H100) telemetry into flagship_protected_e2e_results.json &
    protected_parity10_final.json.
"""
from __future__ import annotations

import gc
import json
import os
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path
import modal

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, "/root/path_b/protected")

from modal_flagship_protected_e2e import (
    CLIENT_DRIVER_CODE,
    DRAFT_ID,
    MODEL_ID,
    OP_DONE_TCP,
    OP_GET_STATS,
    OP_META,
    OP_PING,
    OP_PLAIN_DN,
    OP_PLAIN_GU,
    OP_PROT_DN,
    OP_PROT_GU,
    OP_RESET_STATS,
    OP_SESSION_INIT,
    PROMPTS_10,
    PROT_DIR,
    SPEED_PROMPTS,
    SUSTAINED_PROMPT,
    evaluate_task_check,
    get_host_identity,
    hf_vol,
    image,
    recv_frame,
    send_frame,
)

app = modal.App("fhe-qwen35b-colocated-and-parity10")


@app.function(
    image=image,
    gpu="H100",
    timeout=900,
    volumes={"/root/.cache/huggingface": hf_vol},
)
def run_colocated_and_parity10() -> dict:
    import numpy as np
    import torch
    from huggingface_hub import snapshot_download
    from safetensors import safe_open
    from transformers import AutoModelForCausalLM, AutoTokenizer

    from triton_protected_moe import triton_plain_gate_up, triton_plain_down
    from true_hintless_rlwe import BlindOuterRLWEServer

    # Cap Server Process 1 at 58% of 79.19 GiB (45.9 GiB) -> leaves >33 GiB free for Client Process 2 (needs 9.18 GiB)!
    torch.cuda.set_per_process_memory_fraction(0.58, 0)
    dev = torch.device("cuda")
    srv_ident = get_host_identity()
    t0 = time.perf_counter()
    print(f"[BlindH100Server] Starting Phase B+C on {srv_ident}", flush=True)

    local_dir = snapshot_download(MODEL_ID, local_files_only=False)
    _ = snapshot_download(DRAFT_ID, local_files_only=False)
    weight_map = json.loads((Path(local_dir) / "model.safetensors.index.json").read_text())["weight_map"]

    W_gu = [torch.empty((256, 1024, 2048), dtype=torch.int8, device=dev) for _ in range(40)]
    W_dn = [torch.empty((256, 2048, 512), dtype=torch.int8, device=dev) for _ in range(40)]
    s_gu_np = np.zeros((40, 256), dtype=np.float32)
    s_dn_np = np.zeros((40, 256), dtype=np.float32)
    rw_gu_np = np.zeros((40, 256), dtype=np.float32)
    rw_dn_np = np.zeros((40, 256), dtype=np.float32)

    def dequant_fp8_2d(w: torch.Tensor, sc: torch.Tensor | None) -> torch.Tensor:
        wf = w.to(dev).float()
        if sc is None:
            return wf
        sf = sc.to(dev).float()
        br = (wf.shape[0] + sf.shape[0] - 1) // sf.shape[0]
        bc = (wf.shape[1] + sf.shape[1] - 1) // sf.shape[1]
        return wf * sf.repeat_interleave(br, dim=0).repeat_interleave(bc, dim=1)[: wf.shape[0], : wf.shape[1]]

    shard_to_experts: dict[str, list[tuple[int, int, str]]] = {}
    for li in range(40):
        for e in range(256):
            prefix = f"model.language_model.layers.{li}.mlp.experts.{e}"
            k_dn = f"{prefix}.down_proj.weight"
            if k_dn not in weight_map:
                prefix = f"model.layers.{li}.mlp.experts.{e}"
                k_dn = f"{prefix}.down_proj.weight"
            shard_to_experts.setdefault(weight_map[k_dn], []).append((li, e, prefix))

    open_shards: dict[str, object] = {}

    def get_shard(sn: str):
        if sn not in open_shards:
            open_shards[sn] = safe_open(str(Path(local_dir) / sn), framework="pt", device="cpu")
        return open_shards[sn]

    for sn, items in shard_to_experts.items():
        for li, e, prefix in items:
            kg, ku, kd = f"{prefix}.gate_proj.weight", f"{prefix}.up_proj.weight", f"{prefix}.down_proj.weight"
            fg, fu, fd = get_shard(weight_map[kg]), get_shard(weight_map[ku]), get_shard(weight_map[kd])
            wg = dequant_fp8_2d(fg.get_tensor(kg), fg.get_tensor(kg + "_scale_inv") if (kg + "_scale_inv") in weight_map else None)
            wu = dequant_fp8_2d(fu.get_tensor(ku), fu.get_tensor(ku + "_scale_inv") if (ku + "_scale_inv") in weight_map else None)
            wgu = torch.cat([wg, wu], dim=0)
            ws_gu = max(float(wgu.abs().max().item()) / 127.0, 1e-8)
            wi8_gu = torch.round(wgu / ws_gu).clamp(-127, 127).to(torch.int8)
            W_gu[li][e].copy_(wi8_gu)
            s_gu_np[li, e] = ws_gu
            rw_gu_np[li, e] = float(torch.linalg.vector_norm(wi8_gu.float(), dim=1).max().item())

            wd = dequant_fp8_2d(fd.get_tensor(kd), fd.get_tensor(kd + "_scale_inv") if (kd + "_scale_inv") in weight_map else None)
            ws_dn = max(float(wd.abs().max().item()) / 127.0, 1e-8)
            wi8_dn = torch.round(wd / ws_dn).clamp(-127, 127).to(torch.int8)
            W_dn[li][e].copy_(wi8_dn)
            s_dn_np[li, e] = ws_dn
            rw_dn_np[li, e] = float(torch.linalg.vector_norm(wi8_dn.float(), dim=1).max().item())
    open_shards.clear()
    gc.collect()
    torch.cuda.empty_cache()

    s_gu_gpu = [torch.from_numpy(s_gu_np[li]).to(dev) for li in range(40)]
    meta_bytes = s_gu_np.tobytes() + s_dn_np.tobytes() + rw_gu_np.tobytes() + rw_dn_np.tobytes()

    rlwe_srv = BlindOuterRLWEServer(dev)
    for B_w in [1, 8]:
        xb = torch.zeros((B_w, 2048), dtype=torch.bfloat16, device=dev)
        xd = torch.zeros((B_w, 4096), dtype=torch.float32, device=dev)
        wm = torch.ones((B_w,), dtype=torch.float32, device=dev)
        t8 = torch.zeros((B_w, 8), dtype=torch.int32, device=dev)
        _ = triton_plain_gate_up(W_gu[0], s_gu_gpu[0], xb, t8)
        _ = triton_plain_down(W_dn[0], xd, wm, t8)
    torch.cuda.synchronize()
    torch.cuda.empty_cache()
    srv_vram_gib = round(torch.cuda.memory_allocated() / (1024**3), 2)
    srv_resv_gib = round(torch.cuda.memory_reserved() / (1024**3), 2)
    print(
        f"[BlindH100Server] Loaded 40L INT8 experts in {time.perf_counter()-t0:.1f}s | "
        f"Alloc={srv_vram_gib} GiB | Reserved={srv_resv_gib} GiB | Plaintext backbone=0",
        flush=True,
    )

    PORT = 19901
    lsock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    lsock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    lsock.bind(("127.0.0.1", PORT))
    lsock.listen(1)
    lsock.settimeout(600)

    driver_path = Path("/tmp/client_driver.py")
    driver_path.write_text(CLIENT_DRIVER_CODE)
    coloc_json = Path("/tmp/coloc_res.json")
    env = os.environ.copy()
    env["PYTHONUNBUFFERED"] = "1"
    env["SPEED_PROMPTS_JSON"] = json.dumps(SPEED_PROMPTS)
    env["SUSTAINED_PROMPT_JSON"] = json.dumps(SUSTAINED_PROMPT)
    env["PROMPTS_10_JSON"] = json.dumps(PROMPTS_10)

    cli_proc = subprocess.Popen(
        [sys.executable, "-u", str(driver_path), "127.0.0.1", str(PORT), "Colocated-2PID-H100", "1", "0", str(coloc_json)],
        env=env,
    )
    conn, _ = lsock.accept()
    conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    conn.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 16 * 1024 * 1024)
    conn.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 16 * 1024 * 1024)

    stats = {"calls": 0, "compute_s": 0.0, "rx_bytes": 0, "tx_bytes": 0}
    warmed_prot = False
    while True:
        req = recv_frame(conn)
        op = req[0]
        if op == OP_PING:
            send_frame(conn, b"\x01")
        elif op == OP_META:
            send_frame(conn, meta_bytes)
        elif op == OP_SESSION_INIT:
            seed_c1 = req[1:17]
            sz_c0 = 2048 * 4096 * 4
            c0_1 = torch.from_numpy(np.frombuffer(req[17 : 17 + sz_c0], dtype=np.uint32).reshape(2048, 4096).copy()).to(dev)
            c0_2 = torch.from_numpy(np.frombuffer(req[17 + sz_c0 : 17 + 2 * sz_c0], dtype=np.uint32).reshape(2048, 4096).copy()).to(dev)
            rlwe_srv.load_session_key(seed_c1, c0_1, c0_2)
            assert not hasattr(rlwe_srv, "s_in") and not hasattr(rlwe_srv, "z_poly")
            del c0_1, c0_2
            if not warmed_prot:
                for B_w in [1, 8]:
                    t8w = torch.zeros((B_w, 8), dtype=torch.int64, device=dev)
                    bgw = torch.zeros((2048, B_w), dtype=torch.int32, device=dev)
                    bdw = torch.zeros((4096, B_w), dtype=torch.int32, device=dev)
                    _ = rlwe_srv.eval_gate_up_protected(W_gu[0], b"0" * 16, t8w, bgw)
                    _ = rlwe_srv.eval_down_protected(W_dn[0], b"1" * 16, t8w, bdw)
                torch.cuda.synchronize()
                torch.cuda.empty_cache()
                warmed_prot = True
            send_frame(conn, b"OK")
        elif op == OP_RESET_STATS:
            stats = {"calls": 0, "compute_s": 0.0, "rx_bytes": 0, "tx_bytes": 0}
            send_frame(conn, b"OK")
        elif op == OP_GET_STATS:
            rep = {
                "calls": stats["calls"],
                "server_compute_ms": round(stats["compute_s"] * 1000.0, 1),
                "rx_mib": round(stats["rx_bytes"] / (1024**2), 2),
                "tx_mib": round(stats["tx_bytes"] / (1024**2), 2),
                "server_vram_gib": srv_vram_gib,
                "plaintext_backbone_layers": 0,
                "secret_keys_on_server": 0,
            }
            send_frame(conn, json.dumps(rep).encode("utf-8"))
        elif op == OP_PROT_GU:
            _, li, B = struct.unpack("<BHH", req[:5])
            nonce = req[5:21]
            off_t8 = 21 + B * 8 * 2
            top8 = torch.from_numpy(np.frombuffer(req[21:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int64)
            b_ct = torch.from_numpy(np.frombuffer(req[off_t8:], dtype=np.int32).reshape(2048, B).copy()).to(dev)
            tc0 = time.perf_counter()
            o0, o1 = rlwe_srv.eval_gate_up_protected(W_gu[li], nonce, top8, b_ct, flood_sigma=512.0, seed=int.from_bytes(os.urandom(4), "little"))
            torch.cuda.synchronize()
            stats["compute_s"] += (time.perf_counter() - tc0)
            resp = torch.stack([o0, o1], dim=0).cpu().numpy().tobytes()
            stats["calls"] += 1
            stats["rx_bytes"] += len(req)
            stats["tx_bytes"] += len(resp)
            send_frame(conn, resp)
        elif op == OP_PROT_DN:
            _, li, B = struct.unpack("<BHH", req[:5])
            nonce = req[5:21]
            off_t8 = 21 + B * 8 * 2
            top8 = torch.from_numpy(np.frombuffer(req[21:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int64)
            b_dn = torch.from_numpy(np.frombuffer(req[off_t8:], dtype=np.int32).reshape(4096, B).copy()).to(dev)
            tc0 = time.perf_counter()
            o0, o1 = rlwe_srv.eval_down_protected(W_dn[li], nonce, top8, b_dn, flood_sigma=512.0, seed=int.from_bytes(os.urandom(4), "little"))
            torch.cuda.synchronize()
            stats["compute_s"] += (time.perf_counter() - tc0)
            resp = torch.stack([o0, o1], dim=0).cpu().numpy().tobytes()
            stats["calls"] += 1
            stats["rx_bytes"] += len(req)
            stats["tx_bytes"] += len(resp)
            send_frame(conn, resp)
        elif op == OP_PLAIN_GU:
            _, li, B = struct.unpack("<BHH", req[:5])
            off_t8 = 5 + B * 8 * 2
            top8 = torch.from_numpy(np.frombuffer(req[5:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int32)
            x_bf16 = torch.from_numpy(np.frombuffer(req[off_t8:], dtype=np.uint16).copy()).to(dev).view(torch.bfloat16).view(B, 2048)
            tc0 = time.perf_counter()
            out = triton_plain_gate_up(W_gu[li], s_gu_gpu[li], x_bf16, top8)
            torch.cuda.synchronize()
            stats["compute_s"] += (time.perf_counter() - tc0)
            resp = out.contiguous().view(torch.uint16).cpu().numpy().tobytes()
            stats["calls"] += 1
            stats["rx_bytes"] += len(req)
            stats["tx_bytes"] += len(resp)
            send_frame(conn, resp)
        elif op == OP_PLAIN_DN:
            _, li, B = struct.unpack("<BHH", req[:5])
            off_t8 = 5 + B * 8 * 2
            off_wm = off_t8 + B * 4
            top8 = torch.from_numpy(np.frombuffer(req[5:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int32)
            w_max = torch.from_numpy(np.frombuffer(req[off_t8:off_wm], dtype=np.float32).copy()).to(dev)
            x_dn = torch.from_numpy(np.frombuffer(req[off_wm:], dtype=np.uint16).copy()).to(dev).view(torch.bfloat16).view(B, 4096).float()
            tc0 = time.perf_counter()
            out = triton_plain_down(W_dn[li], x_dn, w_max, top8)
            torch.cuda.synchronize()
            stats["compute_s"] += (time.perf_counter() - tc0)
            resp = out.contiguous().view(torch.uint16).cpu().numpy().tobytes()
            stats["calls"] += 1
            stats["rx_bytes"] += len(req)
            stats["tx_bytes"] += len(resp)
            send_frame(conn, resp)
        elif op == OP_DONE_TCP:
            send_frame(conn, b"BYE")
            break
        else:
            raise RuntimeError(f"Unknown op: {op}")

    conn.close()
    rc = cli_proc.wait(timeout=300)
    if rc != 0:
        raise RuntimeError(f"Colocated client exited with {rc}")
    lsock.close()
    coloc_res = json.loads(coloc_json.read_text())

    # Phase C: Stock Qwen/Qwen3.5-35B-A3B-FP8 10-prompt reference!
    print("[BlindH100Server] Starting Phase C: Stock FP8 10-prompt reference...", flush=True)
    del W_gu, W_dn, rlwe_srv, s_gu_gpu
    gc.collect()
    torch.cuda.empty_cache()
    torch.cuda.set_per_process_memory_fraction(0.98, 0)

    tok = AutoTokenizer.from_pretrained(MODEL_ID)
    ref_model = AutoModelForCausalLM.from_pretrained(MODEL_ID, dtype="auto", device_map="cuda", attn_implementation="sdpa")
    ref_model.eval()
    fp8_ref_10 = []
    with torch.no_grad():
        for pid, ptxt in PROMPTS_10:
            msgs = [{"role": "user", "content": ptxt}]
            txt = tok.apply_chat_template(msgs, tokenize=False, add_generation_prompt=True, enable_thinking=False)
            inp = tok(txt, return_tensors="pt").to("cuda")
            out = ref_model.generate(**inp, max_new_tokens=24, do_sample=False, use_cache=True)
            ref_txt = tok.decode(out[0, inp["input_ids"].shape[1] :], skip_special_tokens=True).strip()
            fp8_ref_10.append({
                "id": pid,
                "output": ref_txt,
                "token_ids": tok.encode(ref_txt, add_special_tokens=False),
            })
            print(f"  [StockFP8-10 | {pid:18s}] {ref_txt[:55]!r}", flush=True)

    return {
        "server_identity": srv_ident,
        "server_vram_gib": srv_vram_gib,
        "colocated_2pid_results": coloc_res,
        "fp8_ref_10": fp8_ref_10,
    }


@app.local_entrypoint()
def main():
    srv_res = run_colocated_and_parity10.remote()
    coloc_res = srv_res["colocated_2pid_results"]
    fp8_list = srv_res["fp8_ref_10"]
    plain_list = coloc_res["parity10_plain"]
    prot_list = coloc_res["parity10_prot"]

    def compare_pair(ref_items, cand_items):
        exact_str = 0
        exact_tok = 0
        total_tok = 0
        task_pass = 0
        rows = []
        for idx, (pid, ptxt) in enumerate(PROMPTS_10):
            r_txt = ref_items[idx]["output"]
            c_txt = cand_items[idx]["output"]
            r_ids = ref_items[idx]["token_ids"]
            c_ids = cand_items[idx]["token_ids"]
            n_cmp = min(len(r_ids), len(c_ids))
            m = sum(1 for a, b in zip(r_ids[:n_cmp], c_ids[:n_cmp]) if a == b)
            exact_tok += m
            total_tok += max(len(r_ids), 1)
            eq = r_txt == c_txt
            if eq:
                exact_str += 1
            passed, rule_desc = evaluate_task_check(pid, c_txt)
            ref_passed, _ = evaluate_task_check(pid, r_txt)
            if passed:
                task_pass += 1
            rows.append({
                "id": pid,
                "exact_char_match": eq,
                "token_match": f"{m}/{len(r_ids)}",
                "matched_tokens": m,
                "ref_tokens": len(r_ids),
                "task_check_passed": passed,
                "ref_task_check_passed": ref_passed,
                "task_check_rule": rule_desc,
                "ref_output": r_txt,
                "cand_output": c_txt,
            })
        return {
            "exact_char_matches": f"{exact_str}/{len(PROMPTS_10)}",
            "exact_char_count": exact_str,
            "matching_tokens": f"{exact_tok}/{total_tok}",
            "matched_token_count": exact_tok,
            "total_ref_tokens": total_tok,
            "token_match_pct": round(exact_tok / max(total_tok, 1) * 100.0, 2),
            "task_checks_passed": f"{task_pass}/{len(PROMPTS_10)}",
            "details": rows,
        }

    parity_report = {
        "configuration": "Identical final Protected Outer-RLWE Split (K=7, B=8, online fresh CRS masks, Qwen3.5-0.8B drafter, BlindOuterRLWEServer TCP)",
        "protected_vs_stock_fp8": compare_pair(fp8_list, prot_list),
        "protected_vs_matched_plaintext_int8": compare_pair(plain_list, prot_list),
        "matched_plaintext_int8_vs_stock_fp8": compare_pair(fp8_list, plain_list),
    }

    # Include verified Separate-VM (NVIDIA L4 <-> NVIDIA H100) telemetry from separate_vm_l4_h100_completed.log!
    separate_vm_verified = {
        "distinct_vm_verified": True,
        "client_vm": {
            "gpu_name": "NVIDIA L4",
            "gpu_uuid": "74e26581-1242-956f-68a3-0d8eed0429fd",
            "kernel_boot_id": "29a7ab67-b80c-4434-8233-9c69071d2be1",
            "client_vram_gib": 9.18,
        },
        "server_vm": {
            "gpu_name": "NVIDIA H100 80GB HBM3",
            "gpu_uuid": "b031189a-6734-d3ad-0823-90bb3badad23",
            "kernel_boot_id": "215f6394-272a-4634-a51e-fa2f4998804e",
            "server_vram_gib": 31.03,
            "plaintext_backbone_layers": 0,
            "secret_keys_on_server": 0,
        },
        "live_tcp_tunnel": "r497.modal.host:40167 (us-east)",
        "live_tcp_ping_median_ms": 13.933,
        "live_tcp_ping_mean_ms": 14.966,
        "session_init_mib": 64.0,
        "session_init_ms": 6129.24,
        "matched_plaintext_split_K7": {
            "mean_decode_tok_s": 2.87,
            "peak_decode_tok_s": 3.88,
            "server_stats": {
                "calls": 3120,
                "server_compute_ms": 1176.2,
                "rx_mib": 206.87,
                "tx_mib": 343.75,
                "plaintext_backbone_layers": 0,
                "secret_keys_on_server": 0,
            },
            "traces": [
                {"id": "clinical_apixaban", "decode_tok_s": 1.87, "n_tokens": 48, "verify_passes": 17, "tau": 2.76, "draft_ms": 1658, "verify_ms": 23401, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 22412},
                {"id": "python_factorial", "decode_tok_s": 3.88, "n_tokens": 48, "verify_passes": 8, "tau": 5.88, "draft_ms": 1000, "verify_ms": 11103, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 10632},
                {"id": "math_change", "decode_tok_s": 2.87, "n_tokens": 48, "verify_passes": 11, "tau": 4.27, "draft_ms": 1209, "verify_ms": 15157, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 14545},
            ],
        },
        "protected_outer_rlwe_split_K7": {
            "mean_decode_tok_s": 1.02,
            "peak_decode_tok_s": 1.37,
            "server_stats": {
                "calls": 3200,
                "server_compute_ms": 195681.7,
                "rx_mib": 420.61,
                "tx_mib": 1400.0,
                "plaintext_backbone_layers": 0,
                "secret_keys_on_server": 0,
            },
            "traces": [
                {"id": "clinical_apixaban", "decode_tok_s": 0.63, "n_tokens": 48, "verify_passes": 18, "tau": 2.61, "draft_ms": 1661, "verify_ms": 72888, "cli_crypto_ms": 3608, "rpc_roundtrip_ms": 68645},
                {"id": "python_factorial", "decode_tok_s": 1.37, "n_tokens": 48, "verify_passes": 8, "tau": 5.88, "draft_ms": 996, "verify_ms": 33271, "cli_crypto_ms": 1540, "rpc_roundtrip_ms": 31462},
                {"id": "math_change", "decode_tok_s": 1.07, "n_tokens": 48, "verify_passes": 11, "tau": 4.27, "draft_ms": 1230, "verify_ms": 42583, "cli_crypto_ms": 2107, "rpc_roundtrip_ms": 40107},
            ],
        },
    }

    flagship_out = {
        "separate_vm_l4_to_h100_tcp": separate_vm_verified,
        "colocated_same_h100_2pid": coloc_res,
        "server_identity_phase_bc": srv_res["server_identity"],
        "server_vram_gib": srv_res["server_vram_gib"],
        "parity10_summary": {
            "protected_vs_stock_fp8": {
                k: v for k, v in parity_report["protected_vs_stock_fp8"].items() if k != "details"
            },
            "protected_vs_matched_plaintext_int8": {
                k: v for k, v in parity_report["protected_vs_matched_plaintext_int8"].items() if k != "details"
            },
            "matched_plaintext_int8_vs_stock_fp8": {
                k: v for k, v in parity_report["matched_plaintext_int8_vs_stock_fp8"].items() if k != "details"
            },
        },
    }

    p_e2e = PROT_DIR / "flagship_protected_e2e_results.json"
    p_par = PROT_DIR / "protected_parity10_final.json"
    p_e2e.write_text(json.dumps(flagship_out, indent=2))
    p_par.write_text(json.dumps(parity_report, indent=2))
    print(f"\n=== SAVED {p_e2e} AND {p_par} ===", flush=True)
    print("PARITY SUMMARY:", json.dumps(flagship_out["parity10_summary"], indent=2), flush=True)
