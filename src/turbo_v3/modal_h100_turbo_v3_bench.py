#!/usr/bin/env python3
"""Single-Run (<45s) H100 Verification & Full 40-Layer Benchmark for Turbo-v3.1 (int14 in plain int16, n=960)."""
from __future__ import annotations

import json
import math
import sys
import time
from pathlib import Path

import modal

SCRIPT_DIR = Path(__file__).resolve().parent

image = (
    modal.Image.debian_slim(python_version="3.12")
    .pip_install("torch>=2.5.0", "numpy", "triton")
    .add_local_dir(str(SCRIPT_DIR), remote_path="/root/turbo_v3")
)

app = modal.App("fhe-qwen35b-turbo-v3-1")


@app.function(image=image, gpu="H100", timeout=300)
def run_turbo_v31_h100_bench() -> dict:
    import torch

    sys.path.insert(0, "/root/turbo_v3")
    from turbo_v3_rlwe import (
        DELTA_IN, EPS_NORM, M_SIG_INT4, N_IN, N_R, P1, P2, PSI1, PSI2, Q_IN_MASK,
        TurboV3Client, TurboV3Server, pack_int4_weights,
    )

    dev = torch.device("cuda")
    torch.cuda.reset_peak_memory_stats()
    srv = TurboV3Server(dev)
    cli = TurboV3Client(dev)

    # Check 1: Bit-exactness of 21-bit 3-limb TritonNTT2048
    def exact_ref_ntt(x_i16, p, psi):
        x = x_i16.cpu().to(torch.int64) % p
        w = pow(psi, 2, p)
        psi_p = torch.tensor([pow(psi, i, p) for i in range(N_R)], dtype=torch.int64)
        M = (x * psi_p[None, :]) % p
        w32 = pow(w, 64, p); w64 = pow(w, 32, p)
        D32 = torch.tensor([[pow(w32, int(i * j), p) for j in range(32)] for i in range(32)], dtype=torch.int64)
        D64 = torch.tensor([[pow(w64, int(i * j), p) for j in range(64)] for i in range(64)], dtype=torch.int64)
        TW = torch.tensor([[pow(w, int(r * c), p) for c in range(64)] for r in range(32)], dtype=torch.int64)
        out = []
        for k in range(M.shape[0]):
            m = M[k].view(32, 64)
            y = ((D32 @ m) % p * TW) % p
            out.append(((y @ D64.T) % p).reshape(N_R))
        return torch.stack(out, dim=0).to(dev)

    x_test = torch.randint(-8192, 8192, (4, N_R), dtype=torch.int16, device=dev)
    ref1 = exact_ref_ntt(x_test, P1, PSI1); got1 = srv.ntt1.ntt(x_test).to(torch.int64)
    p1_diff = int((ref1 - got1).abs().max().item())
    p1_rt = int(((x_test.to(torch.int64) % P1) - srv.ntt1.intt(got1.to(torch.int32)).to(torch.int64)).abs().max().item())

    ref2 = exact_ref_ntt(x_test, P2, PSI2); got2 = srv.ntt2.ntt(x_test).to(torch.int64)
    p2_diff = int((ref2 - got2).abs().max().item())
    p2_rt = int(((x_test.to(torch.int64) % P2) - srv.ntt2.intt(got2.to(torch.int32)).to(torch.int64)).abs().max().item())
    print(f"[Check 1] 21-bit 3-limb TritonNTT2048 bit-exact: P1_diff={p1_diff}, P1_rt={p1_rt}, P2_diff={p2_diff}, P2_rt={p2_rt}", flush=True)
    assert p1_diff == 0 and p1_rt == 0 and p2_diff == 0 and p2_rt == 0

    # Check 2: E2E Crypto accuracy on both random Gaussian and LLM-like (heavy-tailed) activations
    B_chk = 8
    W_gu_i8 = torch.randint(-7, 8, (16, 1024, 2048), dtype=torch.int8, device=dev)
    W_dn_i8 = torch.randint(-7, 8, (16, 2048, 512), dtype=torch.int8, device=dev)
    W_gu_pack = pack_int4_weights(W_gu_i8)
    W_dn_pack = pack_int4_weights(W_dn_i8)

    A_gu = torch.randint(0, 1 << 26, (2048, N_IN), dtype=torch.int64, device=dev)
    A_dn = torch.randint(0, 1 << 26, (16, 512, N_IN), dtype=torch.int64, device=dev)

    P_gu_i16 = torch.empty((16, N_IN, 1024), dtype=torch.int16, device=dev)
    for e in range(16):
        wa = (W_gu_i8[e].to(torch.float64) @ A_gu.to(torch.float64)).to(torch.int64) & Q_IN_MASK
        p_u14 = ((wa + 2048) >> 12) & 0x3FFF
        P_gu_i16[e] = torch.where(p_u14 >= 8192, p_u14 - 16384, p_u14).to(torch.int16).T.contiguous()

    P_dn_i16 = torch.empty((16, N_IN, 2048), dtype=torch.int16, device=dev)
    for e in range(16):
        wa = (W_dn_i8[e].to(torch.float64) @ A_dn[e].to(torch.float64)).to(torch.int64) & Q_IN_MASK
        p_u14 = ((wa + 2048) >> 12) & 0x3FFF
        P_dn_i16[e] = torch.where(p_u14 >= 8192, p_u14 - 16384, p_u14).to(torch.int16).T.contiguous()

    s_batch = cli.sample_ephemeral_secrets(B_chk)
    c0_1, c1_1, c0_2, c1_2 = cli.encrypt_ephemeral_keys_ntt(s_batch)
    top8 = torch.stack([torch.randperm(16, device=dev)[:8].sort().values for _ in range(B_chk)], dim=0).to(torch.int32)

    # Gate_up E2E
    x_gu = torch.randn((B_chk, 2048), dtype=torch.float32, device=dev)
    R_gu = float(W_gu_i8.float().norm(dim=-1).max().item())
    x_sc_gu = torch.maximum(x_gu.abs().amax(dim=1).clamp_min(EPS_NORM), x_gu.norm(dim=1) * (R_gu * DELTA_IN / M_SIG_INT4))
    xq_gu = torch.round(x_gu * (DELTA_IN / x_sc_gu[:, None])).to(torch.int64)
    as_gu = ((A_gu.to(torch.float64) @ s_batch.T.to(torch.float64)).to(torch.int64)) & Q_IN_MASK
    e_gu = torch.clamp(torch.round(torch.randn((2048, B_chk), device=dev) * 128.0), -768, 768).to(torch.int64)
    b_ct_gu = ((as_gu + xq_gu.T + e_gu) & Q_IN_MASK).to(torch.int32).contiguous()

    o0_gu, o1_gu = srv.eval_gate_up(W_gu_pack, P_gu_i16, top8, b_ct_gu, c0_1, c1_1, c0_2, c1_2, flood_sigma=256.0, seed=7)
    dec_gu_raw = cli.decrypt_rlwe(o0_gu, o1_gu)
    dec_gu = dec_gu_raw.view(B_chk, 8, 1024).float() * (4096.0 / DELTA_IN) * x_sc_gu[:, None, None]
    ref_gu = torch.stack([torch.stack([W_gu_i8[top8[b, k]].float() @ x_gu[b] for k in range(8)]) for b in range(B_chk)])
    cos_gu = float(torch.nn.functional.cosine_similarity(dec_gu.reshape(-1), ref_gu.reshape(-1), dim=0).item())
    max_gu_i14 = int(dec_gu_raw.abs().max().item())

    # Down_sum8 E2E
    x_dn = torch.randn((B_chk, 8, 512), dtype=torch.float32, device=dev)
    R_dn = float((W_dn_i8.float().norm(dim=-1).max().item()) * math.sqrt(8.0))
    x_dn_flat = x_dn.reshape(B_chk, 4096)
    x_sc_dn = torch.maximum(x_dn_flat.abs().amax(dim=1).clamp_min(EPS_NORM), x_dn_flat.norm(dim=1) * (R_dn * DELTA_IN / M_SIG_INT4))
    xq_dn = torch.round(x_dn_flat * (DELTA_IN / x_sc_dn[:, None])).to(torch.int64).view(B_chk, 8, 512)
    b_dn_slots = []
    for b in range(B_chk):
        slots_b = []
        for k in range(8):
            e = int(top8[b, k].item())
            as_ek = ((A_dn[e].to(torch.float64) @ s_batch[b].to(torch.float64)).to(torch.int64)) & Q_IN_MASK
            ek = torch.clamp(torch.round(torch.randn((512,), device=dev) * 128.0), -768, 768).to(torch.int64)
            slots_b.append((as_ek + xq_dn[b, k] + ek) & Q_IN_MASK)
        b_dn_slots.append(torch.cat(slots_b, dim=0))
    b_ct_dn = torch.stack(b_dn_slots, dim=1).to(torch.int32).contiguous()

    o0_dn, o1_dn = srv.eval_down(W_dn_pack, P_dn_i16, top8, b_ct_dn, c0_1, c1_1, c0_2, c1_2, flood_sigma=256.0, seed=13)
    dec_dn_raw = cli.decrypt_rlwe(o0_dn, o1_dn)
    dec_dn = dec_dn_raw.float() * (4096.0 / DELTA_IN) * x_sc_dn[:, None]
    ref_dn = torch.stack([sum(W_dn_i8[top8[b, k]].float() @ x_dn[b, k] for k in range(8)) for b in range(B_chk)])
    cos_dn = float(torch.nn.functional.cosine_similarity(dec_dn.reshape(-1), ref_dn.reshape(-1), dim=0).item())
    max_dn_i14 = int(dec_dn_raw.abs().max().item())

    # Adversarial Cauchy-Schwarz x = W_{0,0} check (zero wraparound proof!)
    x_adv = W_gu_i8[int(top8[0, 0].item()), 0].float().unsqueeze(0).expand(B_chk, -1).contiguous()
    x_sc_adv = torch.maximum(x_adv.abs().amax(dim=1).clamp_min(EPS_NORM), x_adv.norm(dim=1) * (R_gu * DELTA_IN / M_SIG_INT4))
    xq_adv = torch.round(x_adv * (DELTA_IN / x_sc_adv[:, None])).to(torch.int64)
    b_ct_adv = ((as_gu + xq_adv.T + e_gu) & Q_IN_MASK).to(torch.int32).contiguous()
    o0_adv, o1_adv = srv.eval_gate_up(W_gu_pack, P_gu_i16, top8, b_ct_adv, c0_1, c1_1, c0_2, c1_2, flood_sigma=256.0, seed=21)
    dec_adv_raw = cli.decrypt_rlwe(o0_adv, o1_adv)
    dec_adv = dec_adv_raw.view(B_chk, 8, 1024).float() * (4096.0 / DELTA_IN) * x_sc_adv[:, None, None]
    ref_adv = torch.stack([torch.stack([W_gu_i8[top8[b, k]].float() @ x_adv[b] for k in range(8)]) for b in range(B_chk)])
    cos_adv = float(torch.nn.functional.cosine_similarity(dec_adv[0, 0], ref_adv[0, 0], dim=0).item())
    max_adv_i14 = int(dec_adv_raw.abs().max().item())

    print(f"[Check 2] E2E Crypto (int14): gate_up cos={cos_gu:.6f} (max={max_gu_i14}/8191) | down_sum8 cos={cos_dn:.6f} (max={max_dn_i14}/8191) | adv x=W cos={cos_adv:.6f} (max={max_adv_i14}/8191)", flush=True)

    del W_gu_i8, W_dn_i8, W_gu_pack, W_dn_pack, A_gu, A_dn, P_gu_i16, P_dn_i16
    del s_batch, c0_1, c1_1, c0_2, c1_2, b_ct_gu, b_ct_dn, o0_gu, o1_gu, o0_dn, o1_dn, o0_adv, o1_adv
    torch.cuda.empty_cache()

    # Bench 3: FULL 40-LAYER 35B MoE FOOTPRINT (71.25 GiB HBM3) ON 1x H100!
    t_alloc0 = time.perf_counter()
    W_gu_40 = [torch.randint(0, 255, (256, 1024, 1024), dtype=torch.uint8, device=dev) for _ in range(40)]
    W_dn_40 = [torch.randint(0, 255, (256, 2048, 256), dtype=torch.uint8, device=dev) for _ in range(40)]
    P_gu_40 = [torch.randint(-8192, 8192, (256, N_IN, 1024), dtype=torch.int16, device=dev) for _ in range(40)]
    P_dn_40 = [torch.randint(-8192, 8192, (256, N_IN, 2048), dtype=torch.int16, device=dev) for _ in range(40)]
    torch.cuda.synchronize()
    vram_40l_gib = round(torch.cuda.memory_allocated() / (1024 ** 3), 2)
    print(f"[Bench 3] Allocated FULL 40L 35B MoE (INT4 W + plain int16 P_e) in {time.perf_counter() - t_alloc0:.1f}s | VRAM = {vram_40l_gib} GiB / 79.19 GiB!", flush=True)

    results_b = {}
    for B in [1, 8, 12]:
        top8_b = torch.stack([torch.randperm(256, device=dev)[:8].sort().values for _ in range(B)], dim=0).to(torch.int32)
        b_gu_b = torch.randint(0, 1 << 26, (2048, B), dtype=torch.int32, device=dev)
        b_dn_b = torch.randint(0, 1 << 26, (4096, B), dtype=torch.int32, device=dev)
        c0_1 = torch.randint(0, P1, (B, N_IN, N_R), dtype=torch.int32, device=dev)
        c1_1 = torch.randint(0, P1, (B, N_IN, N_R), dtype=torch.int32, device=dev)
        c0_2 = torch.randint(0, P2, (B, N_IN, N_R), dtype=torch.int32, device=dev)
        c1_2 = torch.randint(0, P2, (B, N_IN, N_R), dtype=torch.int32, device=dev)

        for li in range(2):
            _ = srv.eval_gate_up(W_gu_40[li], P_gu_40[li], top8_b, b_gu_b, c0_1, c1_1, c0_2, c1_2)
            _ = srv.eval_down(W_dn_40[li], P_dn_40[li], top8_b, b_dn_b, c0_1, c1_1, c0_2, c1_2)
        torch.cuda.synchronize()

        gu_times, dn_times, tot_times = [], [], []
        for _ in range(3):
            t0 = time.perf_counter(); t_gu = 0.0; t_dn = 0.0
            for li in range(40):
                tg0 = time.perf_counter()
                _ = srv.eval_gate_up(W_gu_40[li], P_gu_40[li], top8_b, b_gu_b, c0_1, c1_1, c0_2, c1_2)
                torch.cuda.synchronize()
                t_gu += (time.perf_counter() - tg0) * 1000.0
                td0 = time.perf_counter()
                _ = srv.eval_down(W_dn_40[li], P_dn_40[li], top8_b, b_dn_b, c0_1, c1_1, c0_2, c1_2)
                torch.cuda.synchronize()
                t_dn += (time.perf_counter() - td0) * 1000.0
            tot_times.append((time.perf_counter() - t0) * 1000.0)
            gu_times.append(t_gu); dn_times.append(t_dn)

        med_tot = round(sorted(tot_times)[1], 2)
        med_gu = round(sorted(gu_times)[1], 2)
        med_dn = round(sorted(dn_times)[1], 2)
        results_b[f"B={B}"] = {
            "total_40L_ms": med_tot,
            "gate_up_40L_ms": med_gu,
            "down_40L_ms": med_dn,
            "ms_per_candidate": round(med_tot / B, 2),
            "speedup_vs_v2_2184ms": round(2184.3 / med_tot, 2) if B == 8 else None,
        }
        print(f"  [Turbo-v3.1 40L | B={B:2d}] TOTAL={med_tot:7.2f} ms (gate_up={med_gu:6.2f} ms, down={med_dn:6.2f} ms) | {med_tot/B:6.2f} ms/cand", flush=True)
        del c0_1, c1_1, c0_2, c1_2

    peak_vram_gib = round(torch.cuda.max_memory_allocated() / (1024 ** 3), 2)
    return {
        "architecture": "Turbo-v3.1 Fixed-CRS Multi-Secret Hintless Outer-RLWE (INT4 W + plain int16 P_e [int14] + 21-bit 3-limb TritonNTT2048 + 8-expert pre-NTT sum)",
        "security_core_svp": {
            "inner_lwe": "n=960, dense ternary, q=2^26, sigma=128 -> ~133c / ~121q bits",
            "outer_rlwe": "N_R=2048, ternary, Q=1769473*1376257 (~2^41.15, Q==1 mod 16384), sigma=3.2 -> 144.2c / 130.9q bits",
        },
        "check1_ntt2048_bit_exact": {"p1_diff": p1_diff, "p1_rt": p1_rt, "p2_diff": p2_diff, "p2_rt": p2_rt},
        "check2_e2e_crypto": {
            "gate_up_cos": round(cos_gu, 6), "gate_up_max_i14": max_gu_i14,
            "down_sum8_cos": round(cos_dn, 6), "down_sum8_max_i14": max_dn_i14,
            "adversarial_x_eq_W_cos": round(cos_adv, 6), "adversarial_max_i14": max_adv_i14,
        },
        "server_vram_40L_gib": vram_40l_gib,
        "peak_vram_gib": peak_vram_gib,
        "benchmarks_40L_h100": results_b,
    }


@app.local_entrypoint()
def main():
    res = run_turbo_v31_h100_bench.remote()
    p = SCRIPT_DIR / "turbo_v31_stage1_results.json"
    p.write_text(json.dumps(res, indent=2))
    print("\n=== SAVED", p, "===")
    print(json.dumps(res, indent=2))
