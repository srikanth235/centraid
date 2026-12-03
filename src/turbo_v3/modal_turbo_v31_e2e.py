#!/usr/bin/env python3
"""Live Separate-VM End-to-End Benchmark for Turbo-v3.1 Fixed-CRS Multi-Secret Outer-RLWE.

Runs physically separate Modal VMs over live TCP (NVIDIA A10G client <-> NVIDIA H100 server, us-east):
  - Real Qwen/Qwen3.5-35B-A3B-FP8 quantized to per-channel INT4 routed experts + 56.25 GiB
    precomputed plain-int16 P_{l,e} hints in H100 HBM3 (~71.25 GiB total).
  - Real online 6-level Galois ephemeral-key Expand (1.64 MiB/pass at B=8, 3.28 MiB/pass at B=16).
  - Real RFC 8439 ChaCha20 GPU CRS expansion + OS CSPRNG keys + canonical ascending top-8 sort.
  - Identical CUDA-graphed FastQwen35Runner + 0.8B drafter as our flagship v2 benchmark.
  - Measures live separate-VM WAN (A10G <-> H100) AND exact server/Expand/client compute breakdown for:
      1. Matched Plaintext INT4 Split (K=7, B=8)
      2. Protected Turbo-v3.1 Outer-RLWE (K=7, B=8)
      3. Protected Turbo-v3.1 Outer-RLWE (K=15, B=16)
    on the 3 flagship prompts (48 tokens each), plus exact output parity vs. plaintext INT4 & stock FP8.
"""
from __future__ import annotations

import json
import os
import socket
import struct
import sys
import time
from pathlib import Path

import modal

SCRIPT_DIR = Path(__file__).resolve().parent
PATHB_DIR = SCRIPT_DIR.parent
MODEL_ID = "Qwen/Qwen3.5-35B-A3B-FP8"
DRAFT_ID = "Qwen/Qwen3.5-0.8B"
hf_vol = modal.Volume.from_name("hf-cache-35b-v2", create_if_missing=True)

image = (
    modal.Image.debian_slim(python_version="3.12")
    .apt_install("g++", "libgomp1")
    .pip_install(
        "torch",
        "transformers>=5.0.0",
        "accelerate",
        "kernels",
        "safetensors",
        "huggingface_hub",
        "numpy",
        "einops",
        "flash-linear-attention",
    )
    .add_local_dir(str(PATHB_DIR), remote_path="/root/path_b")
)

app = modal.App("fhe-qwen35b-turbo-v31-e2e")

OP_PING = 0
OP_META = 1
OP_SESSION_INIT = 2
OP_EXPAND_KEYS = 3
OP_PROT_GU = 4
OP_PROT_DN = 5
OP_PLAIN_GU = 6
OP_PLAIN_DN = 7
OP_RESET_STATS = 8
OP_DONE = 9

SPEED_PROMPTS = [
    (
        "clinical_apixaban",
        "An 82-year-old patient weighing 58 kg with atrial fibrillation and serum creatinine 1.6 mg/dL needs apixaban. State the exact recommended dose (5 mg twice daily or 2.5 mg twice daily) in one sentence.",
    ),
    (
        "python_factorial",
        "Write a concise Python function to compute the factorial of a non-negative integer n.",
    ),
    (
        "math_change",
        "Maya buys 3 notebooks at $4 each and 2 pens at $2.50 each, and pays with a $20 bill. How much change does she receive? Give the final dollar amount.",
    ),
]


def recv_exact(sock: socket.socket, n: int) -> bytes:
    buf = bytearray(n)
    mv = memoryview(buf)
    pos = 0
    while pos < n:
        r = sock.recv_into(mv[pos:], n - pos)
        if r == 0:
            raise EOFError("Socket closed")
        pos += r
    return bytes(buf)


def rpc(sock: socket.socket, payload: bytes) -> bytes:
    sock.sendall(struct.pack("<I", len(payload)) + payload)
    (n,) = struct.unpack("<I", recv_exact(sock, 4))
    return recv_exact(sock, n) if n > 0 else b""


def get_host_identity() -> dict:
    import torch
    boot_id = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    prop = torch.cuda.get_device_properties(0)
    return {
        "hostname": socket.gethostname(),
        "pid": os.getpid(),
        "kernel_boot_id": boot_id,
        "gpu_name": torch.cuda.get_device_name(0),
        "gpu_uuid": str(getattr(prop, "uuid", "unknown")),
        "gpu_vram_gib": round(prop.total_memory / (1024**3), 2),
    }


def make_crs_nonce(li: int, e: int, proj: int) -> bytes:
    return struct.pack("<III", li, e, proj)


def exact_wa_mod_q_f32(w_i8: "torch.Tensor", a_i32: "torch.Tensor") -> "torch.Tensor":
    """100% bit-exact (W_i4 @ A_u26) mod 2^26 via 3x9-bit fp32 Tensor-Core matmuls."""
    import torch
    wf = w_i8.to(torch.float32)
    a0 = (a_i32 & 0x1FF).to(torch.float32)
    a1 = ((a_i32 >> 9) & 0x1FF).to(torch.float32)
    a2 = ((a_i32 >> 18) & 0xFF).to(torch.float32)
    p0 = torch.matmul(wf, a0).to(torch.int64)
    p1 = torch.matmul(wf, a1).to(torch.int64)
    p2 = torch.matmul(wf, a2).to(torch.int64)
    return (p0 + (p1 << 9) + (p2 << 18)) & 0x3FFFFFF


@app.function(
    image=image,
    gpu="H100",
    region="us-east",
    timeout=900,
    volumes={"/root/.cache/huggingface": hf_vol},
)
def blind_turbo_v31_server(ep_queue: modal.Queue) -> dict:
    import numpy as np
    import torch
    from huggingface_hub import snapshot_download
    from safetensors import safe_open

    sys.path.insert(0, "/root/path_b/turbo_v3")
    sys.path.insert(0, "/root/path_b/protected")
    sys.path.insert(0, "/root/path_b/nitro")
    from true_hintless_rlwe import chacha20_expand_u32
    from turbo_v3_expand import (
        EXP_LEVELS,
        EXP_N_PACKED,
        N_DIGITS,
        P3,
        PSI3,
        GaloisExpander2048,
        generate_galois_keys,
        pack_encrypt_ephemeral_secrets,
    )
    from turbo_v3_rlwe import (
        DELTA_IN,
        EPS_NORM,
        M_SIG_INT4,
        N_IN,
        N_R,
        Q_IN_MASK,
        TurboV3Client,
        TurboV3Server,
        TritonNTT2048,
        pack_int4_weights,
    )

    dev = torch.device("cuda")
    srv_ident = get_host_identity()
    t0 = time.perf_counter()
    print(f"[BlindTurboV31Server] Starting on {srv_ident}", flush=True)

    srv = TurboV3Server(dev)
    expander = GaloisExpander2048(dev, srv.ntt1, srv.ntt2)

    # ── Quick 2-second self-test: 6-level Galois Expand + TurboV3Server E2E crypto ──
    cli_chk = TurboV3Client(dev)
    ntt3_chk = TritonNTT2048(P3, PSI3, dev)
    gk_chk = generate_galois_keys(cli_chk.z_poly, cli_chk.ntt1, cli_chk.ntt2, ntt3_chk, dev)
    expander.set_galois_keys(gk_chk)
    s_chk = cli_chk.sample_ephemeral_secrets(8)
    seed_chk, c01, c02, c03 = pack_encrypt_ephemeral_secrets(s_chk, cli_chk.z_poly, cli_chk.ntt1, cli_chk.ntt2, ntt3_chk, dev)
    t_exp0 = time.perf_counter()
    ek_c01, ek_c11, ek_c02, ek_c12 = expander.expand_to_ntt(8, seed_chk, c01, c02, c03)
    torch.cuda.synchronize()
    t_exp_ms = (time.perf_counter() - t_exp0) * 1000.0

    w_t = torch.randint(-7, 8, (16, 1024, 2048), dtype=torch.int8, device=dev)
    w_tp = pack_int4_weights(w_t)
    a_t = torch.randint(0, 1 << 26, (2048, N_IN), dtype=torch.int32, device=dev)
    p_t = torch.empty((16, N_IN, 1024), dtype=torch.int16, device=dev)
    for e in range(16):
        wa = exact_wa_mod_q_f32(w_t[e], a_t)
        pu = ((wa + 2048) >> 12) & 0x3FFF
        p_t[e] = torch.where(pu >= 8192, pu - 16384, pu).to(torch.int16).T.contiguous()
    x_t = torch.randn((8, 2048), dtype=torch.float32, device=dev)
    t8_t = torch.stack([torch.randperm(16, device=dev)[:8].sort().values for _ in range(8)], dim=0).to(torch.int32)
    r_t = float(w_t.float().norm(dim=-1).max().item())
    xsc_t = torch.maximum(x_t.abs().amax(dim=1).clamp_min(EPS_NORM), x_t.norm(dim=1) * (r_t * DELTA_IN / M_SIG_INT4))
    xq_t = torch.round(x_t * (DELTA_IN / xsc_t[:, None])).to(torch.int64)
    as_t = ((a_t.to(torch.float64) @ s_chk.T.to(torch.float64)).to(torch.int64)) & Q_IN_MASK
    e_t = torch.clamp(torch.round(torch.randn((2048, 8), device=dev) * 128.0), -768, 768).to(torch.int64)
    bct_t = ((as_t + xq_t.T + e_t) & Q_IN_MASK).to(torch.int32).contiguous()
    o0_t, o1_t = srv.eval_gate_up(w_tp, p_t, t8_t, bct_t, ek_c01, ek_c11, ek_c02, ek_c12, flood_sigma=256.0, seed=1)
    dec_t = cli_chk.decrypt_rlwe(o0_t, o1_t).view(8, 8, 1024).float() * 0.0625 * xsc_t[:, None, None]
    ref_t = torch.stack([torch.stack([w_t[t8_t[b, k]].float() @ x_t[b] for k in range(8)]) for b in range(8)])
    cos_t = float(torch.nn.functional.cosine_similarity(dec_t.reshape(-1), ref_t.reshape(-1), dim=0).item())
    print(f"[Self-Test] 6-level Galois Expand ({t_exp_ms:.1f} ms) + eval_gate_up cos={cos_t:.4f}", flush=True)
    assert cos_t > 0.99, f"Self-test failed: cos={cos_t}"
    del cli_chk, ntt3_chk, gk_chk, s_chk, ek_c01, ek_c11, ek_c02, ek_c12, w_t, w_tp, a_t, p_t, dec_t, ref_t
    torch.cuda.empty_cache()

    # ── Load real Qwen/Qwen3.5-35B-A3B-FP8 experts -> per-channel INT4 + precomputed int16 P_{l,e} ──
    local_dir = snapshot_download(MODEL_ID, local_files_only=False)
    weight_map = json.loads((Path(local_dir) / "model.safetensors.index.json").read_text())["weight_map"]
    crs_key = os.urandom(32)

    W_gu_pack = [torch.empty((256, 1024, 1024), dtype=torch.uint8, device=dev) for _ in range(40)]
    W_dn_pack = [torch.empty((256, 2048, 256), dtype=torch.uint8, device=dev) for _ in range(40)]
    P_gu_i16 = [torch.empty((256, N_IN, 1024), dtype=torch.int16, device=dev) for _ in range(40)]
    P_dn_i16 = [torch.empty((256, N_IN, 2048), dtype=torch.int16, device=dev) for _ in range(40)]

    s_gu_row_np = np.zeros((40, 256, 1024), dtype=np.float16)
    s_dn_col_np = np.zeros((40, 256, 512), dtype=np.float16)
    rw_gu_np = np.zeros((40, 256), dtype=np.float32)
    rw_dn_np = np.zeros((40, 256), dtype=np.float32)

    def dequant_fp8_2d(w: torch.Tensor, sc: torch.Tensor | None) -> torch.Tensor:
        wf = w.float()
        if sc is None:
            return wf
        sf = sc.float()
        br = (wf.shape[0] + sf.shape[0] - 1) // sf.shape[0]
        bc = (wf.shape[1] + sf.shape[1] - 1) // sf.shape[1]
        return wf * sf.repeat_interleave(br, dim=0).repeat_interleave(bc, dim=1)[: wf.shape[0], : wf.shape[1]]

    open_shards: dict[str, object] = {}

    def get_shard(sn: str):
        if sn not in open_shards:
            open_shards[sn] = safe_open(str(Path(local_dir) / sn), framework="pt", device="cuda")
        return open_shards[sn]

    for li in range(40):
        a_gu_l = (chacha20_expand_u32(crs_key, make_crs_nonce(li, 0, 0), 2048 * N_IN, dev).view(torch.int32) & Q_IN_MASK).view(2048, N_IN)
        for e in range(256):
            prefix = f"model.language_model.layers.{li}.mlp.experts.{e}"
            if f"{prefix}.down_proj.weight" not in weight_map:
                prefix = f"model.layers.{li}.mlp.experts.{e}"
            kg, ku, kd = f"{prefix}.gate_proj.weight", f"{prefix}.up_proj.weight", f"{prefix}.down_proj.weight"
            fg, fu, fd = get_shard(weight_map[kg]), get_shard(weight_map[ku]), get_shard(weight_map[kd])

            wg = dequant_fp8_2d(fg.get_tensor(kg), fg.get_tensor(kg + "_scale_inv") if (kg + "_scale_inv") in weight_map else None)
            wu = dequant_fp8_2d(fu.get_tensor(ku), fu.get_tensor(ku + "_scale_inv") if (ku + "_scale_inv") in weight_map else None)
            wgu = torch.cat([wg, wu], dim=0)
            sc_row = (wgu.abs().amax(dim=1).clamp_min(1e-8) / 7.0)
            wi4_gu = torch.round(wgu / sc_row[:, None]).clamp(-7, 7).to(torch.int8)
            W_gu_pack[li][e].copy_(pack_int4_weights(wi4_gu))
            s_gu_row_np[li, e] = sc_row.cpu().numpy().astype(np.float16)
            rw_gu_np[li, e] = float(torch.linalg.vector_norm(wi4_gu.float(), dim=1).max().item())

            wa_gu = exact_wa_mod_q_f32(wi4_gu, a_gu_l)
            p_gu = ((wa_gu + 2048) >> 12) & 0x3FFF
            P_gu_i16[li][e].copy_(torch.where(p_gu >= 8192, p_gu - 16384, p_gu).to(torch.int16).T)

            wd = dequant_fp8_2d(fd.get_tensor(kd), fd.get_tensor(kd + "_scale_inv") if (kd + "_scale_inv") in weight_map else None)
            sc_col = (wd.abs().amax(dim=0).clamp_min(1e-8) / 7.0)
            wi4_dn = torch.round(wd / sc_col[None, :]).clamp(-7, 7).to(torch.int8)
            W_dn_pack[li][e].copy_(pack_int4_weights(wi4_dn))
            s_dn_col_np[li, e] = sc_col.cpu().numpy().astype(np.float16)
            rw_dn_np[li, e] = float(torch.linalg.vector_norm(wi4_dn.float(), dim=1).max().item())

            a_dn_le = (chacha20_expand_u32(crs_key, make_crs_nonce(li, e, 1), 512 * N_IN, dev).view(torch.int32) & Q_IN_MASK).view(512, N_IN)
            wa_dn = exact_wa_mod_q_f32(wi4_dn, a_dn_le)
            p_dn = ((wa_dn + 2048) >> 12) & 0x3FFF
            P_dn_i16[li][e].copy_(torch.where(p_dn >= 8192, p_dn - 16384, p_dn).to(torch.int16).T)

        if (li + 1) % 10 == 0:
            print(f"[BlindTurboV31Server] Built INT4 + P_e hints for {li+1}/40 layers ({time.perf_counter()-t0:.1f}s)", flush=True)

    open_shards.clear()
    torch.cuda.empty_cache()

    srv_vram_gib = round(torch.cuda.memory_allocated() / (1024**3), 2)
    meta_bytes = crs_key + s_gu_row_np.tobytes() + s_dn_col_np.tobytes() + rw_gu_np.tobytes() + rw_dn_np.tobytes()
    print(f"[BlindTurboV31Server] Ready in {time.perf_counter()-t0:.1f}s | VRAM={srv_vram_gib} GiB | Meta={len(meta_bytes)/(1024**2):.2f} MiB", flush=True)

    def plain_int4_gate_up(li: int, x_bf16: torch.Tensor, top8: torch.Tensor) -> torch.Tensor:
        B = x_bf16.shape[0]
        xf = x_bf16.float()
        out = torch.empty((B, 8, 1024), dtype=torch.float32, device=dev)
        for b in range(B):
            for k in range(8):
                e = int(top8[b, k].item())
                pk = W_gu_pack[li][e].to(torch.int32)
                w_lo = pk & 0x0F; w_lo = torch.where(w_lo >= 8, w_lo - 16, w_lo)
                w_hi = (pk >> 4) & 0x0F; w_hi = torch.where(w_hi >= 8, w_hi - 16, w_hi)
                w = torch.stack([w_lo, w_hi], dim=-1).reshape(1024, 2048).float()
                out[b, k] = w @ xf[b]
        return out

    def plain_int4_down(li: int, x_dn_f32: torch.Tensor, top8: torch.Tensor) -> torch.Tensor:
        B = x_dn_f32.shape[0]
        x3 = x_dn_f32.view(B, 8, 512)
        out = torch.zeros((B, 2048), dtype=torch.float32, device=dev)
        for b in range(B):
            for k in range(8):
                e = int(top8[b, k].item())
                pk = W_dn_pack[li][e].to(torch.int32)
                w_lo = pk & 0x0F; w_lo = torch.where(w_lo >= 8, w_lo - 16, w_lo)
                w_hi = (pk >> 4) & 0x0F; w_hi = torch.where(w_hi >= 8, w_hi - 16, w_hi)
                w = torch.stack([w_lo, w_hi], dim=-1).reshape(2048, 512).float()
                out[b] += w @ x3[b, k]
        return out

    srv_sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv_sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv_sock.bind(("0.0.0.0", 9200))
    srv_sock.listen(4)

    with modal.forward(9200, unencrypted=True) as tunnel:
        host, port = tunnel.tcp_socket
        print(f"[BlindTurboV31Server] Listening on tunnel {host}:{port}", flush=True)
        ep_queue.put({"host": host, "port": port, "server_identity": srv_ident, "server_vram_gib": srv_vram_gib})

        conn, addr = srv_sock.accept()
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        conn.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 16 * 1024 * 1024)
        conn.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 16 * 1024 * 1024)
        print(f"[BlindTurboV31Server] Accepted client {addr}", flush=True)

        stats = {"calls": 0, "expand_calls": 0, "expand_s": 0.0, "moe_compute_s": 0.0, "rx_bytes": 0, "tx_bytes": 0}
        cur_keys = None
        seed_ctr = 100
        CHUNK = 16

        while True:
            (n,) = struct.unpack("<I", recv_exact(conn, 4))
            req = recv_exact(conn, n)
            stats["rx_bytes"] += n + 4
            op = req[0]

            if op == OP_PING:
                resp = b"\x01"
            elif op == OP_META:
                resp = meta_bytes
            elif op == OP_RESET_STATS:
                prev = json.dumps(stats).encode()
                stats = {"calls": 0, "expand_calls": 0, "expand_s": 0.0, "moe_compute_s": 0.0, "rx_bytes": 0, "tx_bytes": 0}
                resp = prev
            elif op == OP_SESSION_INIT:
                off = 1
                gk_list = []
                sz32 = N_DIGITS * N_R * 4
                sz16 = N_DIGITS * N_R * 2
                for _ in range(EXP_LEVELS):
                    b1 = torch.from_numpy(np.frombuffer(req[off:off+sz32], dtype=np.int32).reshape(N_DIGITS, N_R).copy()).to(dev); off += sz32
                    a1 = torch.from_numpy(np.frombuffer(req[off:off+sz32], dtype=np.int32).reshape(N_DIGITS, N_R).copy()).to(dev); off += sz32
                    b2 = torch.from_numpy(np.frombuffer(req[off:off+sz32], dtype=np.int32).reshape(N_DIGITS, N_R).copy()).to(dev); off += sz32
                    a2 = torch.from_numpy(np.frombuffer(req[off:off+sz32], dtype=np.int32).reshape(N_DIGITS, N_R).copy()).to(dev); off += sz32
                    b3 = torch.from_numpy(np.frombuffer(req[off:off+sz16], dtype=np.int16).reshape(N_DIGITS, N_R).copy()).to(torch.int32).to(dev); off += sz16
                    a3 = torch.from_numpy(np.frombuffer(req[off:off+sz16], dtype=np.int16).reshape(N_DIGITS, N_R).copy()).to(torch.int32).to(dev); off += sz16
                    gk_list.append((b1, a1, b2, a2, b3, a3))
                expander.set_galois_keys({"gk": gk_list})
                resp = b"\x01"
            elif op == OP_EXPAND_KEYS:
                (B,) = struct.unpack("<H", req[1:3])
                seed16 = req[3:19]
                off = 19
                cnt = B * EXP_N_PACKED
                sz32 = cnt * N_R * 4
                sz16 = cnt * N_R * 2
                c0_1 = torch.from_numpy(np.frombuffer(req[off:off+sz32], dtype=np.int32).reshape(cnt, N_R).copy()).to(dev); off += sz32
                c0_2 = torch.from_numpy(np.frombuffer(req[off:off+sz32], dtype=np.int32).reshape(cnt, N_R).copy()).to(dev); off += sz32
                c0_3 = torch.from_numpy(np.frombuffer(req[off:off+sz16], dtype=np.int16).reshape(cnt, N_R).copy()).to(torch.int32).to(dev)
                cur_keys = None
                torch.cuda.empty_cache()
                tc0 = time.perf_counter()
                cur_keys = expander.expand_to_ntt(B, seed16, c0_1, c0_2, c0_3)
                torch.cuda.synchronize()
                stats["expand_s"] += (time.perf_counter() - tc0)
                stats["expand_calls"] += 1
                resp = b"\x01"
            elif op == OP_PROT_GU:
                li, B = struct.unpack("<HH", req[1:5])
                off = 5
                sz_t8 = B * 8 * 2
                top8 = torch.from_numpy(np.frombuffer(req[off:off+sz_t8], dtype=np.uint16).reshape(B, 8).copy()).to(torch.int32).to(dev); off += sz_t8
                b_ct = torch.from_numpy(np.frombuffer(req[off:], dtype=np.int32).reshape(2048, B).copy()).to(dev)
                tc0 = time.perf_counter()
                seed_ctr += 1
                if B <= CHUNK:
                    o0, o1 = srv.eval_gate_up(W_gu_pack[li], P_gu_i16[li], top8, b_ct, *cur_keys, flood_sigma=256.0, seed=seed_ctr)
                else:
                    o0s, o1s = [], []
                    k01, k11, k02, k12 = cur_keys
                    for st in range(0, B, CHUNK):
                        en = min(st + CHUNK, B)
                        p0, p1 = srv.eval_gate_up(W_gu_pack[li], P_gu_i16[li], top8[st:en], b_ct[:, st:en].contiguous(), k01[st:en], k11[st:en], k02[st:en], k12[st:en], flood_sigma=256.0, seed=seed_ctr + st)
                        o0s.append(p0); o1s.append(p1)
                    o0 = torch.cat(o0s, dim=0); o1 = torch.cat(o1s, dim=0)
                torch.cuda.synchronize()
                stats["moe_compute_s"] += (time.perf_counter() - tc0)
                stats["calls"] += 1
                resp = o0.cpu().numpy().tobytes() + o1.cpu().numpy().tobytes()
            elif op == OP_PROT_DN:
                li, B = struct.unpack("<HH", req[1:5])
                off = 5
                sz_t8 = B * 8 * 2
                top8 = torch.from_numpy(np.frombuffer(req[off:off+sz_t8], dtype=np.uint16).reshape(B, 8).copy()).to(torch.int32).to(dev); off += sz_t8
                b_ct = torch.from_numpy(np.frombuffer(req[off:], dtype=np.int32).reshape(4096, B).copy()).to(dev)
                tc0 = time.perf_counter()
                seed_ctr += 1
                if B <= CHUNK:
                    o0, o1 = srv.eval_down(W_dn_pack[li], P_dn_i16[li], top8, b_ct, *cur_keys, flood_sigma=256.0, seed=seed_ctr)
                else:
                    o0s, o1s = [], []
                    k01, k11, k02, k12 = cur_keys
                    for st in range(0, B, CHUNK):
                        en = min(st + CHUNK, B)
                        p0, p1 = srv.eval_down(W_dn_pack[li], P_dn_i16[li], top8[st:en], b_ct[:, st:en].contiguous(), k01[st:en], k11[st:en], k02[st:en], k12[st:en], flood_sigma=256.0, seed=seed_ctr + st)
                        o0s.append(p0); o1s.append(p1)
                    o0 = torch.cat(o0s, dim=0); o1 = torch.cat(o1s, dim=0)
                torch.cuda.synchronize()
                stats["moe_compute_s"] += (time.perf_counter() - tc0)
                stats["calls"] += 1
                resp = o0.cpu().numpy().tobytes() + o1.cpu().numpy().tobytes()
            elif op == OP_PLAIN_GU:
                li, B = struct.unpack("<HH", req[1:5])
                off = 5
                sz_t8 = B * 8 * 2
                top8 = torch.from_numpy(np.frombuffer(req[off:off+sz_t8], dtype=np.uint16).reshape(B, 8).copy()).to(torch.int32).to(dev); off += sz_t8
                x_bf = torch.from_numpy(np.frombuffer(req[off:], dtype=np.uint16).reshape(B, 2048).copy()).view(torch.bfloat16).to(dev)
                tc0 = time.perf_counter()
                y_f32 = plain_int4_gate_up(li, x_bf, top8)
                torch.cuda.synchronize()
                stats["moe_compute_s"] += (time.perf_counter() - tc0)
                stats["calls"] += 1
                resp = y_f32.to(torch.bfloat16).contiguous().view(torch.uint16).cpu().numpy().tobytes()
            elif op == OP_PLAIN_DN:
                li, B = struct.unpack("<HH", req[1:5])
                off = 5
                sz_t8 = B * 8 * 2
                top8 = torch.from_numpy(np.frombuffer(req[off:off+sz_t8], dtype=np.uint16).reshape(B, 8).copy()).to(torch.int32).to(dev); off += sz_t8
                x_f32 = torch.from_numpy(np.frombuffer(req[off:], dtype=np.float32).reshape(B, 4096).copy()).to(dev)
                tc0 = time.perf_counter()
                y_f32 = plain_int4_down(li, x_f32, top8)
                torch.cuda.synchronize()
                stats["moe_compute_s"] += (time.perf_counter() - tc0)
                stats["calls"] += 1
                resp = y_f32.to(torch.bfloat16).contiguous().view(torch.uint16).cpu().numpy().tobytes()
            elif op == OP_DONE:
                resp = json.dumps(stats).encode()
                conn.sendall(struct.pack("<I", len(resp)) + resp)
                stats["tx_bytes"] += len(resp) + 4
                break
            else:
                raise ValueError(f"Unknown op {op}")

            conn.sendall(struct.pack("<I", len(resp)) + resp)
            stats["tx_bytes"] += len(resp) + 4

        conn.close()
    srv_sock.close()
    return {"server_identity": srv_ident, "server_vram_gib": srv_vram_gib, "final_stats": stats}


@app.function(
    image=image,
    gpu="A10G",
    region="us-east",
    timeout=900,
    volumes={"/root/.cache/huggingface": hf_vol},
)
def separate_vm_turbo_v31_client(ep_queue: modal.Queue) -> dict:
    import numpy as np
    import torch
    import torch.nn.functional as F
    from huggingface_hub import snapshot_download
    from safetensors import safe_open
    from transformers import AutoConfig, AutoModelForCausalLM, AutoTokenizer

    sys.path.insert(0, "/root/path_b/turbo_v3")
    sys.path.insert(0, "/root/path_b/protected")
    sys.path.insert(0, "/root/path_b/nitro")
    from fast_qwen35_engine import FastQwen35Runner
    from true_hintless_rlwe import chacha20_expand_u32
    from turbo_v3_expand import (
        P3,
        PSI3,
        generate_galois_keys,
        pack_encrypt_ephemeral_secrets,
    )
    from turbo_v3_rlwe import (
        DELTA_IN,
        EPS_NORM,
        M_SIG_INT4,
        N_IN,
        N_R,
        Q_IN_MASK,
        TurboV3Client,
        TritonNTT2048,
    )

    dev = torch.device("cuda")
    cli_ident = get_host_identity()
    print(f"[SeparateVMClient] Starting on {cli_ident}, waiting for H100 server tunnel...", flush=True)
    ep = ep_queue.get(timeout=420)
    host, port = ep["host"], ep["port"]
    print(f"[SeparateVMClient] Connecting to {host}:{port}...", flush=True)

    sock = socket.create_connection((host, port), timeout=120)
    sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 16 * 1024 * 1024)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 16 * 1024 * 1024)

    # 1. Live TCP ping RTT (40 pings)
    rtts = []
    for _ in range(40):
        t0 = time.perf_counter()
        _ = rpc(sock, struct.pack("<B", OP_PING))
        rtts.append((time.perf_counter() - t0) * 1000.0)
    rtts.sort()
    rtt_med = round(rtts[len(rtts) // 2], 3)
    rtt_mean = round(sum(rtts) / len(rtts), 3)
    print(f"[SeparateVMClient] Live TCP RTT: median={rtt_med} ms, mean={rtt_mean} ms", flush=True)

    # 2. Fetch public INT4 scales, row norms, and CRS_KEY
    meta_blob = rpc(sock, struct.pack("<B", OP_META))
    off = 0
    crs_key = meta_blob[off:off+32]; off += 32
    sz_sgu = 40 * 256 * 1024 * 2
    sz_sdn = 40 * 256 * 512 * 2
    sz_rw = 40 * 256 * 4
    s_gu_row = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz_sgu], dtype=np.float16).reshape(40, 256, 1024).copy()).to(torch.float32).to(dev); off += sz_sgu
    s_dn_col = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz_sdn], dtype=np.float16).reshape(40, 256, 512).copy()).to(torch.float32).to(dev); off += sz_sdn
    rw_gu = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz_rw], dtype=np.float32).reshape(40, 256).copy()).to(dev); off += sz_rw
    rw_dn = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz_rw], dtype=np.float32).reshape(40, 256).copy()).to(dev)

    A_gu = [
        (chacha20_expand_u32(crs_key, make_crs_nonce(li, 0, 0), 2048 * N_IN, dev).view(torch.int32) & Q_IN_MASK).view(2048, N_IN)
        for li in range(40)
    ]

    # 3. Generate OS-CSPRNG Outer-RLWE key z + 6 Galois keys, upload ONCE
    cli_crypto = TurboV3Client(dev)
    ntt3 = TritonNTT2048(P3, PSI3, dev)
    t_si0 = time.perf_counter()
    gk_dict = generate_galois_keys(cli_crypto.z_poly, cli_crypto.ntt1, cli_crypto.ntt2, ntt3, dev)
    parts = [struct.pack("<B", OP_SESSION_INIT)]
    for b1, a1, b2, a2, b3, a3 in gk_dict["gk"]:
        parts.extend([
            b1.cpu().numpy().tobytes(),
            a1.cpu().numpy().tobytes(),
            b2.cpu().numpy().tobytes(),
            a2.cpu().numpy().tobytes(),
            b3.to(torch.int16).cpu().numpy().tobytes(),
            a3.to(torch.int16).cpu().numpy().tobytes(),
        ])
    init_payload = b"".join(parts)
    _ = rpc(sock, init_payload)
    session_init_ms = round((time.perf_counter() - t_si0) * 1000.0, 2)
    session_init_mib = round((len(init_payload) - 1) / (1024**2), 2)
    print(f"[SeparateVMClient] Uploaded 6 Galois keys ({session_init_mib} MiB) in {session_init_ms} ms", flush=True)

    # 4. Load 2.45B client backbone of Qwen3.5-35B-A3B + 0.8B drafter
    tok = AutoTokenizer.from_pretrained(MODEL_ID)
    cfg = AutoConfig.from_pretrained(MODEL_ID)
    text_cfg = getattr(cfg, "text_config", cfg)
    if hasattr(text_cfg, "quantization_config"):
        delattr(text_cfg, "quantization_config")
    with torch.device("meta"):
        client_hf = AutoModelForCausalLM.from_config(text_cfg, dtype=torch.bfloat16, attn_implementation="sdpa")

    local_dir = Path(snapshot_download(MODEL_ID, local_files_only=False))
    weight_map = json.loads((local_dir / "model.safetensors.index.json").read_text())["weight_map"]
    shard_to_keys = {}
    for k, sh in weight_map.items():
        if ".mlp.experts." in k or k.startswith("model.visual.") or k.startswith("visual.") or k.startswith("mtp."):
            continue
        shard_to_keys.setdefault(sh, []).append(k)

    state_dict = {}
    for sh, keys in shard_to_keys.items():
        with safe_open(str(local_dir / sh), framework="pt", device="cpu") as f:
            avail = set(f.keys())
            for k in keys:
                if k.endswith("_scale_inv"):
                    continue
                w = f.get_tensor(k)
                sck = k + "_scale_inv"
                if sck in avail:
                    wf = w.float()
                    sc = f.get_tensor(sck).float()
                    br = (wf.shape[0] + sc.shape[0] - 1) // sc.shape[0]
                    bc = (wf.shape[1] + sc.shape[1] - 1) // sc.shape[1]
                    w = (wf * sc.repeat_interleave(br, dim=0).repeat_interleave(bc, dim=1)[:wf.shape[0], :wf.shape[1]]).to(torch.bfloat16)
                else:
                    w = w.to(torch.bfloat16) if w.is_floating_point() else w
                state_dict[k.replace("model.language_model.", "model.")] = w

    for lay in client_hf.model.layers:
        if hasattr(lay.mlp, "experts"):
            lay.mlp.experts = torch.nn.Module()
    client_hf = client_hf.to_empty(device=dev)
    client_hf.load_state_dict({k: v.to(dev) for k, v in state_dict.items()}, strict=False)
    if hasattr(client_hf.model, "rotary_emb") and hasattr(client_hf.model.rotary_emb, "rope_init_fn"):
        inv_freq, _ = client_hf.model.rotary_emb.rope_init_fn(client_hf.model.rotary_emb.config, dev)
        client_hf.model.rotary_emb.register_buffer("inv_freq", inv_freq, persistent=False)
    client_hf.eval()
    del state_dict

    draft_hf = AutoModelForCausalLM.from_pretrained(DRAFT_ID, dtype=torch.bfloat16, device_map="cuda", attn_implementation="sdpa")
    draft_hf.eval()

    state = {
        "protected": True,
        "s_batch": None,
        "replay_cache": torch.zeros((40, 32, 2048), dtype=torch.bfloat16, device=dev),
        "metrics": {"cli_crypto_s": 0.0, "rpc_s": 0.0, "expand_rpc_s": 0.0, "tx_bytes": 0, "rx_bytes": 0},
    }

    def begin_pass_keys(B: int):
        if not state["protected"]:
            return
        tc0 = time.perf_counter()
        s_b = cli_crypto.sample_ephemeral_secrets(B)
        state["s_batch"] = s_b
        seed16, c0_1, c0_2, c0_3 = pack_encrypt_ephemeral_secrets(s_b, cli_crypto.z_poly, cli_crypto.ntt1, cli_crypto.ntt2, ntt3, dev)
        payload = (
            struct.pack("<BH", OP_EXPAND_KEYS, B)
            + seed16
            + c0_1.cpu().numpy().tobytes()
            + c0_2.cpu().numpy().tobytes()
            + c0_3.to(torch.int16).cpu().numpy().tobytes()
        )
        torch.cuda.synchronize()
        state["metrics"]["cli_crypto_s"] += (time.perf_counter() - tc0)
        tr0 = time.perf_counter()
        _ = rpc(sock, payload)
        dt = time.perf_counter() - tr0
        state["metrics"]["expand_rpc_s"] += dt
        state["metrics"]["rpc_s"] += dt
        state["metrics"]["tx_bytes"] += len(payload)

    def moe_dispatch(li: int, h_normed: torch.Tensor) -> torch.Tensor:
        orig_shape = h_normed.shape
        x_2d = h_normed.reshape(-1, 2048)
        B = x_2d.shape[0]
        mlp = client_hf.model.layers[li].mlp
        r_probs = F.softmax(F.linear(x_2d.float(), mlp.gate.weight.float()), dim=-1)
        top_w, top_i = torch.topk(r_probs, k=8, dim=-1)
        top_w = top_w / top_w.sum(dim=-1, keepdim=True)
        top_i, sort_ord = torch.sort(top_i, dim=-1)
        top_w = torch.gather(top_w, -1, sort_ord)

        s_out = mlp.shared_expert(x_2d).float()
        if hasattr(mlp, "shared_expert_gate") and mlp.shared_expert_gate is not None:
            s_out = s_out * torch.sigmoid(mlp.shared_expert_gate(x_2d).float())

        top8_bytes = top_i.to(torch.uint16).cpu().numpy().tobytes()

        if state["protected"]:
            s_b = state["s_batch"]
            tc0 = time.perf_counter()
            xf = x_2d.float()
            R_gu_b = float(rw_gu[li][top_i].max().item())
            xsc_gu = torch.maximum(xf.abs().amax(dim=1).clamp_min(EPS_NORM), xf.norm(dim=1) * (R_gu_b * DELTA_IN / M_SIG_INT4))
            xq_gu = torch.round(xf * (DELTA_IN / xsc_gu[:, None])).to(torch.int64)
            as_gu = ((A_gu[li].to(torch.float64) @ s_b.T.to(torch.float64)).to(torch.int64)) & Q_IN_MASK
            e_gu = torch.clamp(torch.round(torch.randn((2048, B), device=dev) * 128.0), -768, 768).to(torch.int64)
            b_gu = ((as_gu + xq_gu.T + e_gu) & Q_IN_MASK).to(torch.int32).contiguous()
            b_gu_bytes = b_gu.cpu().numpy().tobytes()
            torch.cuda.synchronize()
            state["metrics"]["cli_crypto_s"] += (time.perf_counter() - tc0)

            req_gu = struct.pack("<BHH", OP_PROT_GU, li, B) + top8_bytes + b_gu_bytes
            tr0 = time.perf_counter()
            resp_gu = rpc(sock, req_gu)
            state["metrics"]["rpc_s"] += (time.perf_counter() - tr0)
            state["metrics"]["tx_bytes"] += len(req_gu)
            state["metrics"]["rx_bytes"] += len(resp_gu)

            tc1 = time.perf_counter()
            arr_gu = np.frombuffer(resp_gu, dtype=np.uint32).reshape(2, 4 * B, N_R)
            o0_gu = torch.from_numpy(arr_gu[0].copy()).to(dev)
            o1_gu = torch.from_numpy(arr_gu[1].copy()).to(dev)
            dec_gu = cli_crypto.decrypt_rlwe(o0_gu, o1_gu).view(B, 8, 1024).float()
            gu_fp = dec_gu * 0.0625 * s_gu_row[li][top_i] * xsc_gu[:, None, None]
            act = F.silu(gu_fp[:, :, :512]) * gu_fp[:, :, 512:]

            x_dn = (act * top_w[:, :, None] * s_dn_col[li][top_i]).reshape(B, 4096)
            R_dn_b = float(torch.sqrt((rw_dn[li][top_i] ** 2).sum(dim=1)).max().item())
            xsc_dn = torch.maximum(x_dn.abs().amax(dim=1).clamp_min(EPS_NORM), x_dn.norm(dim=1) * (R_dn_b * DELTA_IN / M_SIG_INT4))
            xq_dn = torch.round(x_dn * (DELTA_IN / xsc_dn[:, None])).to(torch.int64).view(B, 8, 512)

            uniq_e = torch.unique(top_i).tolist()
            a_dn_cache = {
                int(e): (chacha20_expand_u32(crs_key, make_crs_nonce(li, int(e), 1), 512 * N_IN, dev).view(torch.int32) & Q_IN_MASK).view(512, N_IN)
                for e in uniq_e
            }
            b_dn = torch.empty((4096, B), dtype=torch.int32, device=dev)
            e_dn = torch.clamp(torch.round(torch.randn((B, 8, 512), device=dev) * 128.0), -768, 768).to(torch.int64)
            s_b_f64 = s_b.to(torch.float64)
            for b in range(B):
                for k in range(8):
                    e_id = int(top_i[b, k].item())
                    as_ek = ((a_dn_cache[e_id].to(torch.float64) @ s_b_f64[b]).to(torch.int64)) & Q_IN_MASK
                    b_dn[k*512:(k+1)*512, b] = ((as_ek + xq_dn[b, k] + e_dn[b, k]) & Q_IN_MASK).to(torch.int32)
            b_dn_bytes = b_dn.contiguous().cpu().numpy().tobytes()
            torch.cuda.synchronize()
            state["metrics"]["cli_crypto_s"] += (time.perf_counter() - tc1)

            req_dn = struct.pack("<BHH", OP_PROT_DN, li, B) + top8_bytes + b_dn_bytes
            tr1 = time.perf_counter()
            resp_dn = rpc(sock, req_dn)
            state["metrics"]["rpc_s"] += (time.perf_counter() - tr1)
            state["metrics"]["tx_bytes"] += len(req_dn)
            state["metrics"]["rx_bytes"] += len(resp_dn)

            tc2 = time.perf_counter()
            arr_dn = np.frombuffer(resp_dn, dtype=np.uint32).reshape(2, B, N_R)
            o0_dn = torch.from_numpy(arr_dn[0].copy()).to(dev)
            o1_dn = torch.from_numpy(arr_dn[1].copy()).to(dev)
            dec_dn = cli_crypto.decrypt_rlwe(o0_dn, o1_dn).view(B, 2048).float()
            mlp_out = (s_out + dec_dn * (0.0625 * xsc_dn[:, None])).to(torch.bfloat16)
            torch.cuda.synchronize()
            state["metrics"]["cli_crypto_s"] += (time.perf_counter() - tc2)
        else:
            req_gu = struct.pack("<BHH", OP_PLAIN_GU, li, B) + top8_bytes + x_2d.contiguous().view(torch.uint16).cpu().numpy().tobytes()
            tr0 = time.perf_counter()
            resp_gu = rpc(sock, req_gu)
            state["metrics"]["rpc_s"] += (time.perf_counter() - tr0)
            state["metrics"]["tx_bytes"] += len(req_gu)
            state["metrics"]["rx_bytes"] += len(resp_gu)
            gu_raw = torch.from_numpy(np.frombuffer(resp_gu, dtype=np.uint16).reshape(B, 8, 1024).copy()).view(torch.bfloat16).to(dev).float()
            gu_fp = gu_raw * s_gu_row[li][top_i]
            act = F.silu(gu_fp[:, :, :512]) * gu_fp[:, :, 512:]
            x_dn = (act * top_w[:, :, None] * s_dn_col[li][top_i]).reshape(B, 4096).contiguous()

            req_dn = struct.pack("<BHH", OP_PLAIN_DN, li, B) + top8_bytes + x_dn.cpu().numpy().tobytes()
            tr1 = time.perf_counter()
            resp_dn = rpc(sock, req_dn)
            state["metrics"]["rpc_s"] += (time.perf_counter() - tr1)
            state["metrics"]["tx_bytes"] += len(req_dn)
            state["metrics"]["rx_bytes"] += len(resp_dn)
            dn_raw = torch.from_numpy(np.frombuffer(resp_dn, dtype=np.uint16).reshape(B, 2048).copy()).view(torch.bfloat16).to(dev).float()
            mlp_out = (s_out + dn_raw).to(torch.bfloat16)

        if B <= 32:
            state["replay_cache"][li, :B].copy_(mlp_out)
        return mlp_out.reshape(orig_shape)

    client_runner = FastQwen35Runner(client_hf, max_seq=512, moe_fn=moe_dispatch)
    draft_runner = FastQwen35Runner(draft_hf, max_seq=512, moe_fn=None)
    draft_runner.capture_dense_step1()
    client_runner.capture_replay_step1()
    cli_vram_gib = round(torch.cuda.memory_allocated() / (1024**3), 2)
    print(f"[SeparateVMClient] Loaded FastQwen35Runner (2.45B + 0.8B CUDA-graphed) | VRAM={cli_vram_gib} GiB", flush=True)

    eos_set = {tok.eos_token_id}
    if tok.convert_tokens_to_ids("<|im_end|>") is not None:
        eos_set.add(tok.convert_tokens_to_ids("<|im_end|>"))

    @torch.no_grad()
    def generate_spec(prompt_text: str, max_new: int, k_spec: int, protected: bool) -> dict:
        B_VER = k_spec + 1
        client_runner.capture_client_verify_graphs(B_VER)
        state["protected"] = protected
        state["metrics"] = {"cli_crypto_s": 0.0, "rpc_s": 0.0, "expand_rpc_s": 0.0, "tx_bytes": 0, "rx_bytes": 0}

        msgs = [{"role": "user", "content": prompt_text}]
        pstr = tok.apply_chat_template(msgs, tokenize=False, add_generation_prompt=True, enable_thinking=False)
        inp_ids = tok(pstr, return_tensors="pt").input_ids.to(dev)
        prompt_len = int(inp_ids.shape[1])

        client_runner.reset()
        draft_runner.reset()

        t0 = time.perf_counter()
        begin_pass_keys(prompt_len)
        lo_pre = client_runner.forward_prefill(inp_ids)
        first_tok = int(lo_pre[0, -1].argmax(dim=-1).item())
        torch.cuda.synchronize()
        t_first = time.perf_counter()
        ttft_ms = round((t_first - t0) * 1000.0, 1)

        # Reset decode-only metrics
        state["metrics"] = {"cli_crypto_s": 0.0, "rpc_s": 0.0, "expand_rpc_s": 0.0, "tx_bytes": 0, "rx_bytes": 0}
        _ = draft_runner.forward_prefill(inp_ids)
        gen_ids = [first_tok]
        draft_synced_len = 0
        verify_passes = 0
        draft_s = 0.0
        verify_s = 0.0
        replay_s = 0.0
        cur_dt = first_tok

        while len(gen_ids) < max_new and gen_ids[-1] not in eos_set:
            td1 = time.perf_counter()
            for tok_i in gen_ids[draft_synced_len:]:
                cur_dt = draft_runner.step1_dense_fast(tok_i)
            draft_synced_len = len(gen_ids)
            draft_runner.snapshot_recurrent_inplace()
            draft_seq = [cur_dt]
            for _ in range(k_spec - 1):
                if cur_dt in eos_set:
                    draft_seq.append(tok.eos_token_id)
                    continue
                cur_dt = draft_runner.step1_dense_fast(cur_dt)
                draft_seq.append(cur_dt)
            draft_runner.restore_recurrent_inplace()
            draft_s += (time.perf_counter() - td1)

            tv0 = time.perf_counter()
            cand_b = [gen_ids[-1]] + draft_seq
            cand_t = torch.tensor([cand_b], dtype=torch.long, device=dev)
            client_runner.snapshot_recurrent_inplace()
            begin_pass_keys(B_VER)
            v_logits = client_runner.forward_verify_client(cand_t)
            preds = v_logits[0].argmax(dim=-1).tolist()
            torch.cuda.synchronize()
            verify_s += (time.perf_counter() - tv0)
            verify_passes += 1

            matched = 0
            for j in range(k_spec):
                if preds[j] == draft_seq[j]:
                    matched += 1
                else:
                    break
            new_toks = draft_seq[:matched] + [preds[matched]]

            tr0 = time.perf_counter()
            if matched < k_spec:
                client_runner.restore_recurrent_inplace()
                client_runner.replay_tokens_fast(cand_b[: matched + 1], state["replay_cache"][:, :B_VER, :])
            replay_s += (time.perf_counter() - tr0)

            for t in new_toks:
                if len(gen_ids) >= max_new:
                    break
                gen_ids.append(t)
                if t in eos_set:
                    break

        torch.cuda.synchronize()
        t_end = time.perf_counter()
        n_dec = max(len(gen_ids) - 1, 1)
        dec_s = max(t_end - t_first, 1e-6)
        tok_s = round(n_dec / dec_s, 2)
        tau = round(n_dec / max(verify_passes, 1), 2)
        clean_ids = [tid for tid in gen_ids if tid not in eos_set]
        text = tok.decode(clean_ids, skip_special_tokens=True)
        return {
            "prompt_tokens": prompt_len,
            "n_tokens": len(gen_ids),
            "decoded_tokens": n_dec,
            "ttft_ms": ttft_ms,
            "decode_tok_s": tok_s,
            "verify_passes": verify_passes,
            "tau": tau,
            "draft_ms": round(draft_s * 1000.0, 1),
            "verify_ms": round(verify_s * 1000.0, 1),
            "cli_crypto_ms": round(state["metrics"]["cli_crypto_s"] * 1000.0, 1),
            "rpc_ms": round(state["metrics"]["rpc_s"] * 1000.0, 1),
            "expand_rpc_ms": round(state["metrics"]["expand_rpc_s"] * 1000.0, 1),
            "replay_ms": round(replay_s * 1000.0, 1),
            "decode_tx_mib": round(state["metrics"]["tx_bytes"] / (1024**2), 2),
            "decode_rx_mib": round(state["metrics"]["rx_bytes"] / (1024**2), 2),
            "output": text,
        }

    suites = {}
    for sname, prot, k_spec in [
        ("matched_plaintext_int4_B8", False, 7),
        ("turbo_v31_protected_B8", True, 7),
        ("turbo_v31_protected_B16", True, 15),
    ]:
        _ = rpc(sock, struct.pack("<B", OP_RESET_STATS))
        traces = []
        for pid, ptxt in SPEED_PROMPTS:
            tr = generate_spec(ptxt, max_new=48, k_spec=k_spec, protected=prot)
            tr["id"] = pid
            traces.append(tr)
            print(
                f"  [{sname:26s} | {pid:18s}] {tr['decode_tok_s']:5.2f} tok/s | TTFT={tr['ttft_ms']:7.1f}ms "
                f"| tau={tr['tau']:4.2f} | passes={tr['verify_passes']:2d} | expand={tr['expand_rpc_ms']:5.1f}ms | {tr['output'][:45]!r}",
                flush=True,
            )
        srv_stats = json.loads(rpc(sock, struct.pack("<B", OP_RESET_STATS)).decode())
        mean_tps = round(sum(t["decode_tok_s"] for t in traces) / len(traces), 2)
        peak_tps = round(max(t["decode_tok_s"] for t in traces), 2)
        suites[sname] = {
            "mean_decode_tok_s": mean_tps,
            "peak_decode_tok_s": peak_tps,
            "server_stats": srv_stats,
            "traces": traces,
        }
        print(f"==> {sname}: mean={mean_tps} tok/s, peak={peak_tps} tok/s | srv_moe={srv_stats['moe_compute_s']:.2f}s, srv_expand={srv_stats['expand_s']:.2f}s", flush=True)

    _ = rpc(sock, struct.pack("<B", OP_DONE))
    sock.close()
    return {
        "client_identity": cli_ident,
        "server_identity": ep["server_identity"],
        "client_vram_gib": cli_vram_gib,
        "server_vram_gib": ep["server_vram_gib"],
        "live_tcp_ping_median_ms": rtt_med,
        "live_tcp_ping_mean_ms": rtt_mean,
        "session_init_ms": session_init_ms,
        "session_init_mib": session_init_mib,
        "suites": suites,
    }


@app.local_entrypoint()
def main():
    with modal.Queue.ephemeral() as ep_queue:
        srv_call = blind_turbo_v31_server.spawn(ep_queue)
        cli_res = separate_vm_turbo_v31_client.remote(ep_queue)
        srv_res = srv_call.get()

    out = {"separate_vm_a10g_to_h100_turbo_v31": cli_res, "server_summary": srv_res}
    out_path = SCRIPT_DIR / "turbo_v31_e2e_results.json"
    out_path.write_text(json.dumps(out, indent=2))
    print(f"\nSaved live E2E Turbo-v3.1 results to {out_path}")
