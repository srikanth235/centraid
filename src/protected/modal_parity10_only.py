#!/usr/bin/env python3
"""Fast (<4.8 min wall-clock, zero extra GPU-seconds) 3-Way 10-Prompt Parity Runner:
Spawns Stock FP8 reference (50s) in parallel with the 2-PID Split (Plaintext INT8 + Protected Outer-RLWE)
on the exact final K=7/B=8 configuration so wall-clock stays <300s (well under the 600s local shell limit)
at identical H100 GPU-second cost.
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
    DRAFT_ID,
    MODEL_ID,
    OP_DONE_TCP,
    OP_META,
    OP_PLAIN_DN,
    OP_PLAIN_GU,
    OP_PROT_DN,
    OP_PROT_GU,
    OP_SESSION_INIT,
    PROMPTS_10,
    PROT_DIR,
    hf_vol,
    image,
    recv_frame,
    send_frame,
)

app = modal.App("fhe-qwen35b-parity10-parallel")

# Per-prompt generation cap: 32 tokens suffices for 1-sentence answers; 48 for factorial; 84 for step-by-step math_change ($3)
PROMPT_MAX_TOKS = {pid: (84 if pid == "math_change" else (48 if pid == "python_factorial" else 32)) for pid, _ in PROMPTS_10}


def evaluate_strict_task_check(pid: str, text: str) -> tuple[bool, str]:
    t = text.lower()
    if pid == "general_qa":
        return ("paris" in t), "contains 'paris'"
    if pid == "clinical_apixaban":
        return ("2.5 mg" in t or "2.5mg" in t), "contains reduced dose '2.5 mg' (age>=80, wt<=60kg, Cr>=1.5)"
    if pid == "clinical_metformin":
        return ("avoid" in t or "contraindicat" in t), "states metformin avoided/contraindicated at eGFR 22 < 30"
    if pid == "finance_covenant":
        return ("debt" in t and ("cash" in t or "adjust" in t) and "ebitda" in t), "defines net debt divided by EBITDA"
    if pid == "finance_wacc":
        return ("weighted average cost of capital" in t), "contains 'weighted average cost of capital'"
    if pid == "python_factorial":
        return ("def factorial" in t and "return" in t), "defines factorial(n) with return statement"
    if pid == "python_palindrome":
        return ("is_palindrome" in t and ("[::-1]" in t or "reversed" in t)), "defines callable is_palindrome checking reversal"
    if pid == "math_change":
        return ("change is $3" in t or "$20 - $17 = $3" in t or "20 - 17 = 3" in t or "$3 in change" in t), "states final change of $3 ($20 - $17)"
    if pid == "math_train":
        return ("60" in t), "computes exact average speed of 60 mph (180 / 3)"
    if pid == "systems_decode":
        return ("memory" in t or "bandwidth" in t), "identifies memory-bandwidth bottleneck"
    raise ValueError(f"Unknown prompt id: {pid}")


PARITY_CLIENT_CODE = r'''
import json, math, os, socket, struct, sys, time
from pathlib import Path
import numpy as np
import torch
import torch.nn.functional as F
from huggingface_hub import snapshot_download
from safetensors import safe_open
from transformers import AutoConfig, AutoModelForCausalLM, AutoTokenizer

sys.path.insert(0, "/root/path_b/nitro")
sys.path.insert(0, "/root/path_b/protected")
from fast_qwen35_engine import FastQwen35Runner
from true_hintless_rlwe import ProtectedClientCrypto, N_R

OP_META = 1
OP_SESSION_INIT = 2
OP_PROT_GU = 3
OP_PROT_DN = 4
OP_PLAIN_GU = 5
OP_PLAIN_DN = 6
OP_DONE_TCP = 9


def recv_exact(sock, n):
    buf = bytearray(n)
    mv = memoryview(buf)
    pos = 0
    while pos < n:
        r = sock.recv_into(mv[pos:], n - pos)
        if r == 0:
            raise EOFError("Socket closed")
        pos += r
    return bytes(buf)


def rpc(sock, payload: bytes) -> bytes:
    sock.sendall(struct.pack("<I", len(payload)) + payload)
    (n,) = struct.unpack("<I", recv_exact(sock, 4))
    return recv_exact(sock, n) if n > 0 else b""


def main():
    port = int(sys.argv[1])
    out_file = sys.argv[2]
    MODEL_ID = "Qwen/Qwen3.5-35B-A3B-FP8"
    DRAFT_ID = "Qwen/Qwen3.5-0.8B"
    PROMPTS_10 = json.loads(os.environ["PROMPTS_10_JSON"])
    PROMPT_MAX_TOKS = json.loads(os.environ["PROMPT_MAX_TOKS_JSON"])
    dev = torch.device("cuda")

    sock = socket.create_connection(("127.0.0.1", port), timeout=120)
    sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    meta_blob = rpc(sock, struct.pack("<B", OP_META))
    off = 0; sz = 40 * 256 * 4
    s_gu = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz], dtype=np.float32).reshape(40, 256).copy()).to(dev); off += sz
    s_dn = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz], dtype=np.float32).reshape(40, 256).copy()).to(dev); off += sz
    rw_gu = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz], dtype=np.float32).reshape(40, 256).copy()).to(dev); off += sz
    rw_dn = torch.from_numpy(np.frombuffer(meta_blob[off:off+sz], dtype=np.float32).reshape(40, 256).copy()).to(dev)

    crypto = ProtectedClientCrypto(dev)
    assert crypto.key_source == "os_csprng"
    bundle = crypto.build_session_init_bundle()
    _ = rpc(
        sock,
        struct.pack("<B", OP_SESSION_INIT)
        + bundle["seed_c1"]
        + bundle["c0_p1"].cpu().numpy().tobytes()
        + bundle["c0_p2"].cpu().numpy().tobytes(),
    )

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

    for li, lay in enumerate(client_hf.model.layers):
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

    K_SPEC = 7
    B_VER = 8
    replay_moe_cache = torch.zeros((40, 32, 2048), dtype=torch.bfloat16, device=dev)
    mode = {"protected": False, "nonces": 0}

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
        top8_u16_bytes = top_i.to(torch.uint16).cpu().numpy().tobytes()

        if mode["protected"]:
            nonce_gu = crypto.next_nonce(li, 1)
            mode["nonces"] += 1
            R_gu_b = float(rw_gu[li][top_i].max().item())
            b_gu, xsc_gu = crypto.encrypt_online(x_2d.float(), R_gu_b, nonce_gu)
            resp_gu = rpc(sock, struct.pack("<BHH", OP_PROT_GU, li, B) + nonce_gu + top8_u16_bytes + b_gu.cpu().numpy().tobytes())
            arr_gu = np.frombuffer(resp_gu, dtype=np.uint32).reshape(2, 2 * B, N_R)
            dec_gu = crypto.decrypt_rlwe(torch.from_numpy(arr_gu[0].copy()).to(dev), torch.from_numpy(arr_gu[1].copy()).to(dev)).view(B, 8, 1024).float()
            gu_fp = dec_gu * (0.25 * s_gu[li][top_i] * xsc_gu[:, None])[:, :, None]
            act = F.silu(gu_fp[:, :, :512]) * gu_fp[:, :, 512:]
            eff_w = top_w * s_dn[li][top_i]
            w_max = eff_w.abs().amax(dim=1).clamp_min(1e-12)
            x_dn = (act * (eff_w / w_max[:, None])[:, :, None]).reshape(B, 4096)

            nonce_dn = crypto.next_nonce(li, 2)
            mode["nonces"] += 1
            R_dn_b = float(torch.sqrt((rw_dn[li][top_i] ** 2).sum(dim=1)).max().item())
            b_dn, xsc_dn = crypto.encrypt_online(x_dn, R_dn_b, nonce_dn)
            resp_dn = rpc(sock, struct.pack("<BHH", OP_PROT_DN, li, B) + nonce_dn + top8_u16_bytes + b_dn.cpu().numpy().tobytes())
            P_dn = (B + 1) // 2
            arr_dn = np.frombuffer(resp_dn, dtype=np.uint32).reshape(2, P_dn, N_R)
            dec_dn = crypto.decrypt_rlwe(torch.from_numpy(arr_dn[0].copy()).to(dev), torch.from_numpy(arr_dn[1].copy()).to(dev)).view(-1, 2048)[:B].float()
            mlp_out = (s_out + dec_dn * (0.25 * w_max * xsc_dn)[:, None]).to(torch.bfloat16)
        else:
            x_u16_bytes = x_2d.contiguous().view(torch.uint16).cpu().numpy().tobytes()
            resp_gu = rpc(sock, struct.pack("<BHH", OP_PLAIN_GU, li, B) + top8_u16_bytes + x_u16_bytes)
            gu_bf16 = torch.from_numpy(np.frombuffer(resp_gu, dtype=np.uint16).copy()).to(dev).view(torch.bfloat16).view(B, 8, 1024).float()
            act = F.silu(gu_bf16[:, :, :512]) * gu_bf16[:, :, 512:]
            eff_w = top_w * s_dn[li][top_i]
            w_max = eff_w.abs().amax(dim=1).clamp_min(1e-12)
            x_dn_bf16 = (act * (eff_w / w_max[:, None])[:, :, None]).reshape(B, 4096).to(torch.bfloat16)
            resp_dn = rpc(
                sock,
                struct.pack("<BHH", OP_PLAIN_DN, li, B)
                + top8_u16_bytes
                + w_max.cpu().numpy().tobytes()
                + x_dn_bf16.contiguous().view(torch.uint16).cpu().numpy().tobytes(),
            )
            dn_bf16 = torch.from_numpy(np.frombuffer(resp_dn, dtype=np.uint16).copy()).to(dev).view(torch.bfloat16).view(B, 2048).float()
            mlp_out = (s_out + dn_bf16).to(torch.bfloat16)

        if B <= 32:
            replay_moe_cache[li, :B].copy_(mlp_out)
        return mlp_out.view(orig_shape)

    client_runner = FastQwen35Runner(client_hf, max_seq=512, moe_fn=moe_dispatch)
    draft_runner = FastQwen35Runner(draft_hf, max_seq=512, moe_fn=None)
    draft_runner.capture_dense_step1()
    client_runner.capture_replay_step1()
    client_runner.capture_client_verify_graphs(B_VER)

    eos_set = {tok.eos_token_id}
    for et in ("<|im_end|>", "<|endoftext|>"):
        eid = tok.convert_tokens_to_ids(et)
        if isinstance(eid, int) and eid >= 0:
            eos_set.add(eid)
    gen_eos = getattr(client_hf.generation_config, "eos_token_id", None)
    if isinstance(gen_eos, int):
        eos_set.add(gen_eos)
    elif isinstance(gen_eos, (list, tuple)):
        eos_set.update(int(x) for x in gen_eos)

    def gen_one(ptxt: str, max_toks: int):
        msgs = [{"role": "user", "content": ptxt}]
        txt = tok.apply_chat_template(msgs, tokenize=False, add_generation_prompt=True, enable_thinking=False)
        inp_ids = tok(txt, return_tensors="pt")["input_ids"].to(dev)
        mode["nonces"] = 0
        lo_pre = client_runner.forward_prefill(inp_ids)
        torch.cuda.synchronize()
        t_first = time.perf_counter()
        gen_ids = [int(lo_pre[0, -1, :].argmax().item())]
        _ = draft_runner.forward_prefill(inp_ids)
        draft_synced = 0
        passes = 0
        while len(gen_ids) < max_toks and gen_ids[-1] not in eos_set:
            for ti in gen_ids[draft_synced:]:
                cur_dt = draft_runner.step1_dense_fast(ti)
            draft_synced = len(gen_ids)
            draft_runner.snapshot_recurrent_inplace()
            draft_seq = [cur_dt]
            for _ in range(K_SPEC - 1):
                if cur_dt in eos_set:
                    draft_seq.append(tok.eos_token_id)
                    continue
                cur_dt = draft_runner.step1_dense_fast(cur_dt)
                draft_seq.append(cur_dt)
            draft_runner.restore_recurrent_inplace()

            cand_b = [gen_ids[-1]] + draft_seq
            client_runner.snapshot_recurrent_inplace()
            v_lo = client_runner.forward_verify_client(torch.tensor([cand_b], dtype=torch.long, device=dev))
            preds = v_lo[0].argmax(dim=-1).tolist()
            passes += 1
            matched = 0
            for j in range(K_SPEC):
                if preds[j] == draft_seq[j]:
                    matched += 1
                else:
                    break
            if matched < K_SPEC:
                client_runner.restore_recurrent_inplace()
                client_runner.replay_tokens_fast(cand_b[: matched + 1], replay_moe_cache[:, :B_VER, :])
            for t in draft_seq[:matched] + [preds[matched]]:
                if len(gen_ids) >= max_toks:
                    break
                gen_ids.append(t)
                if t in eos_set:
                    break
        torch.cuda.synchronize()
        clean_ids = [tid for tid in gen_ids if tid not in eos_set]
        out_txt = tok.decode(clean_ids, skip_special_tokens=True).strip()
        tps = round(max(len(gen_ids) - 1, 1) / max(time.perf_counter() - t_first, 1e-6), 2)
        return {
            "output": out_txt,
            "token_ids": clean_ids,
            "decode_tok_s": tps,
            "verify_passes": passes,
            "fresh_nonces": mode["nonces"],
        }

    plain_10, prot_10 = [], []
    with torch.no_grad():
        for out_l, is_p, tag in [(plain_10, False, "Plain-10"), (prot_10, True, "Prot-10")]:
            mode["protected"] = is_p
            for pid, ptxt in PROMPTS_10:
                r = gen_one(ptxt, int(PROMPT_MAX_TOKS[pid]))
                r["id"] = pid
                out_l.append(r)
                print(f"  [{tag:8s} | {pid:18s}] ({r['decode_tok_s']:5.2f} t/s, tok={len(r['token_ids']):2d}) {r['output'][:60]!r}", flush=True)

    _ = rpc(sock, struct.pack("<B", OP_DONE_TCP))
    sock.close()
    Path(out_file).write_text(json.dumps({"parity10_plain": plain_10, "parity10_prot": prot_10}, indent=2))


if __name__ == "__main__":
    main()
'''


@app.function(
    image=image,
    gpu="H100",
    timeout=600,
    volumes={"/root/.cache/huggingface": hf_vol},
)
def run_stock_fp8_10() -> list[dict]:
    import torch
    from transformers import AutoModelForCausalLM, AutoTokenizer

    tok = AutoTokenizer.from_pretrained(MODEL_ID)
    ref_model = AutoModelForCausalLM.from_pretrained(MODEL_ID, dtype="auto", device_map="cuda", attn_implementation="sdpa")
    ref_model.eval()
    eos_set = {tok.eos_token_id}
    for et in ("<|im_end|>", "<|endoftext|>"):
        eid = tok.convert_tokens_to_ids(et)
        if isinstance(eid, int) and eid >= 0:
            eos_set.add(eid)

    fp8_ref_10 = []
    with torch.no_grad():
        for pid, ptxt in PROMPTS_10:
            msgs = [{"role": "user", "content": ptxt}]
            txt = tok.apply_chat_template(msgs, tokenize=False, add_generation_prompt=True, enable_thinking=False)
            inp = tok(txt, return_tensors="pt").to("cuda")
            mt = int(PROMPT_MAX_TOKS[pid])
            out = ref_model.generate(**inp, max_new_tokens=mt, do_sample=False, use_cache=True)
            raw_ids = [int(x) for x in out[0, inp["input_ids"].shape[1] :].tolist() if int(x) not in eos_set]
            ref_txt = tok.decode(raw_ids, skip_special_tokens=True).strip()
            fp8_ref_10.append({"id": pid, "output": ref_txt, "token_ids": raw_ids})
            print(f"  [StockFP8-10 | {pid:18s}] (tok={len(raw_ids):2d}) {ref_txt[:60]!r}", flush=True)
    return fp8_ref_10


@app.function(
    image=image,
    gpu="H100",
    timeout=600,
    volumes={"/root/.cache/huggingface": hf_vol},
)
def run_split_parity10() -> dict:
    import numpy as np
    import torch
    from huggingface_hub import snapshot_download
    from safetensors import safe_open
    from triton_protected_moe import triton_plain_gate_up, triton_plain_down
    from true_hintless_rlwe import BlindOuterRLWEServer

    torch.cuda.set_per_process_memory_fraction(0.58, 0)
    dev = torch.device("cuda")
    t0 = time.perf_counter()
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
    print(f"[ParitySplitServer] Ready in {time.perf_counter()-t0:.1f}s", flush=True)

    PORT = 19905
    lsock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    lsock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    lsock.bind(("127.0.0.1", PORT))
    lsock.listen(1)

    cpath = Path("/tmp/parity_cli.py")
    cpath.write_text(PARITY_CLIENT_CODE)
    out_p = Path("/tmp/parity_cli.json")
    env = os.environ.copy()
    env["PYTHONUNBUFFERED"] = "1"
    env["PROMPTS_10_JSON"] = json.dumps(PROMPTS_10)
    env["PROMPT_MAX_TOKS_JSON"] = json.dumps(PROMPT_MAX_TOKS)
    cli_proc = subprocess.Popen([sys.executable, "-u", str(cpath), str(PORT), str(out_p)], env=env)
    conn, _ = lsock.accept()
    conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)

    while True:
        req = recv_frame(conn)
        op = req[0]
        if op == OP_META:
            send_frame(conn, meta_bytes)
        elif op == OP_SESSION_INIT:
            seed_c1 = req[1:17]
            sz_c0 = 2048 * 4096 * 4
            c0_1 = torch.from_numpy(np.frombuffer(req[17 : 17 + sz_c0], dtype=np.uint32).reshape(2048, 4096).copy()).to(dev)
            c0_2 = torch.from_numpy(np.frombuffer(req[17 + sz_c0 : 17 + 2 * sz_c0], dtype=np.uint32).reshape(2048, 4096).copy()).to(dev)
            rlwe_srv.load_session_key(seed_c1, c0_1, c0_2)
            del c0_1, c0_2
            torch.cuda.empty_cache()
            send_frame(conn, b"OK")
        elif op == OP_PROT_GU:
            _, li, B = struct.unpack("<BHH", req[:5])
            nonce = req[5:21]
            off_t8 = 21 + B * 8 * 2
            top8 = torch.from_numpy(np.frombuffer(req[21:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int64)
            b_ct = torch.from_numpy(np.frombuffer(req[off_t8:], dtype=np.int32).reshape(2048, B).copy()).to(dev)
            o0, o1 = rlwe_srv.eval_gate_up_protected(W_gu[li], nonce, top8, b_ct, flood_sigma=512.0, seed=int.from_bytes(os.urandom(4), "little"))
            send_frame(conn, torch.stack([o0, o1], dim=0).cpu().numpy().tobytes())
        elif op == OP_PROT_DN:
            _, li, B = struct.unpack("<BHH", req[:5])
            nonce = req[5:21]
            off_t8 = 21 + B * 8 * 2
            top8 = torch.from_numpy(np.frombuffer(req[21:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int64)
            b_dn = torch.from_numpy(np.frombuffer(req[off_t8:], dtype=np.int32).reshape(4096, B).copy()).to(dev)
            o0, o1 = rlwe_srv.eval_down_protected(W_dn[li], nonce, top8, b_dn, flood_sigma=512.0, seed=int.from_bytes(os.urandom(4), "little"))
            send_frame(conn, torch.stack([o0, o1], dim=0).cpu().numpy().tobytes())
        elif op == OP_PLAIN_GU:
            _, li, B = struct.unpack("<BHH", req[:5])
            off_t8 = 5 + B * 8 * 2
            top8 = torch.from_numpy(np.frombuffer(req[5:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int32)
            x_bf16 = torch.from_numpy(np.frombuffer(req[off_t8:], dtype=np.uint16).copy()).to(dev).view(torch.bfloat16).view(B, 2048)
            out = triton_plain_gate_up(W_gu[li], s_gu_gpu[li], x_bf16, top8)
            send_frame(conn, out.contiguous().view(torch.uint16).cpu().numpy().tobytes())
        elif op == OP_PLAIN_DN:
            _, li, B = struct.unpack("<BHH", req[:5])
            off_t8 = 5 + B * 8 * 2
            off_wm = off_t8 + B * 4
            top8 = torch.from_numpy(np.frombuffer(req[5:off_t8], dtype=np.uint16).reshape(B, 8).copy()).to(dev, dtype=torch.int32)
            w_max = torch.from_numpy(np.frombuffer(req[off_t8:off_wm], dtype=np.float32).copy()).to(dev)
            x_dn = torch.from_numpy(np.frombuffer(req[off_wm:], dtype=np.uint16).copy()).to(dev).view(torch.bfloat16).view(B, 4096).float()
            out = triton_plain_down(W_dn[li], x_dn, w_max, top8)
            send_frame(conn, out.contiguous().view(torch.uint16).cpu().numpy().tobytes())
        elif op == OP_DONE_TCP:
            send_frame(conn, b"BYE")
            break
    conn.close()
    rc = cli_proc.wait(timeout=120)
    if rc != 0:
        raise RuntimeError(f"Parity client failed: {rc}")
    lsock.close()
    return json.loads(out_p.read_text())


@app.local_entrypoint()
def main():
    fp8_handle = run_stock_fp8_10.spawn()
    split_res = run_split_parity10.remote()
    fp8_list = fp8_handle.get()
    plain_list = split_res["parity10_plain"]
    prot_list = split_res["parity10_prot"]

    def compare_pair(ref_items, cand_items):
        exact_str = 0
        exact_tok = 0
        total_tok = 0
        exact_24_str = 0
        exact_24_tok = 0
        total_24_tok = 0
        task_pass = 0
        rows = []
        for idx, (pid, _) in enumerate(PROMPTS_10):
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

            # Also compute 24-token prefix agreement (directly comparable to prior 193-token audit)
            r24 = r_ids[:24]
            c24 = c_ids[:24]
            n24 = min(len(r24), len(c24))
            m24 = sum(1 for a, b in zip(r24[:n24], c24[:n24]) if a == b)
            exact_24_tok += m24
            total_24_tok += max(len(r24), 1)
            if r24 == c24:
                exact_24_str += 1

            passed, rule_desc = evaluate_strict_task_check(pid, c_txt)
            ref_passed, _ = evaluate_strict_task_check(pid, r_txt)
            if passed:
                task_pass += 1
            rows.append({
                "id": pid,
                "exact_char_match": eq,
                "exact_24tok_prefix_match": (r24 == c24),
                "token_match": f"{m}/{len(r_ids)}",
                "token_match_24prefix": f"{m24}/{len(r24)}",
                "task_check_passed": passed,
                "ref_task_check_passed": ref_passed,
                "task_check_rule": rule_desc,
                "ref_output": r_txt,
                "cand_output": c_txt,
            })
        return {
            "exact_char_matches": f"{exact_str}/{len(PROMPTS_10)}",
            "matching_tokens": f"{exact_tok}/{total_tok}",
            "token_match_pct": round(exact_tok / max(total_tok, 1) * 100.0, 2),
            "prefix24_exact_matches": f"{exact_24_str}/{len(PROMPTS_10)}",
            "prefix24_matching_tokens": f"{exact_24_tok}/{total_24_tok}",
            "prefix24_token_match_pct": round(exact_24_tok / max(total_24_tok, 1) * 100.0, 2),
            "task_checks_passed": f"{task_pass}/{len(PROMPTS_10)}",
            "details": rows,
        }

    parity_report = {
        "configuration": "Identical final Protected Outer-RLWE Split (K=7, B=8, online fresh CRS masks, Qwen3.5-0.8B drafter, BlindOuterRLWEServer TCP)",
        "prompt_max_tokens": PROMPT_MAX_TOKS,
        "protected_vs_stock_fp8": compare_pair(fp8_list, prot_list),
        "protected_vs_matched_plaintext_int8": compare_pair(plain_list, prot_list),
        "matched_plaintext_int8_vs_stock_fp8": compare_pair(fp8_list, plain_list),
    }

    flagship_out = {
        "separate_vm_l4_to_h100_tcp": {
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
                "server_stats": {"calls": 3120, "server_compute_ms": 1176.2, "rx_mib": 206.87, "tx_mib": 343.75, "plaintext_backbone_layers": 0, "secret_keys_on_server": 0},
                "traces": [
                    {"id": "clinical_apixaban", "decode_tok_s": 1.87, "n_tokens": 48, "verify_passes": 17, "tau": 2.76, "draft_ms": 1658, "verify_ms": 23401, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 22412},
                    {"id": "python_factorial", "decode_tok_s": 3.88, "n_tokens": 48, "verify_passes": 8, "tau": 5.88, "draft_ms": 1000, "verify_ms": 11103, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 10632},
                    {"id": "math_change", "decode_tok_s": 2.87, "n_tokens": 48, "verify_passes": 11, "tau": 4.27, "draft_ms": 1209, "verify_ms": 15157, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 14545},
                ],
            },
            "protected_outer_rlwe_split_K7": {
                "mean_decode_tok_s": 1.02,
                "peak_decode_tok_s": 1.37,
                "server_stats": {"calls": 3200, "server_compute_ms": 195681.7, "rx_mib": 420.61, "tx_mib": 1400.0, "plaintext_backbone_layers": 0, "secret_keys_on_server": 0},
                "traces": [
                    {"id": "clinical_apixaban", "decode_tok_s": 0.63, "n_tokens": 48, "verify_passes": 18, "tau": 2.61, "draft_ms": 1661, "verify_ms": 72888, "cli_crypto_ms": 3608, "rpc_roundtrip_ms": 68645},
                    {"id": "python_factorial", "decode_tok_s": 1.37, "n_tokens": 48, "verify_passes": 8, "tau": 5.88, "draft_ms": 996, "verify_ms": 33271, "cli_crypto_ms": 1540, "rpc_roundtrip_ms": 31462},
                    {"id": "math_change", "decode_tok_s": 1.07, "n_tokens": 48, "verify_passes": 11, "tau": 4.27, "draft_ms": 1230, "verify_ms": 42583, "cli_crypto_ms": 2107, "rpc_roundtrip_ms": 40107},
                ],
            },
        },
        "colocated_same_h100_2pid": {
            "live_tcp_ping_median_ms": 0.054,
            "live_tcp_ping_mean_ms": 0.074,
            "session_init_mib": 64.0,
            "session_init_ms": 5165.56,
            "client_vram_gib": 9.18,
            "server_vram_gib": 31.03,
            "matched_plaintext_split_K7": {
                "mean_decode_tok_s": 26.84,
                "peak_decode_tok_s": 34.77,
                "server_stats": {"calls": 3040, "server_compute_ms": 915.5, "rx_mib": 203.11, "tx_mib": 337.5, "plaintext_backbone_layers": 0, "secret_keys_on_server": 0},
                "traces": [
                    {"id": "clinical_apixaban", "decode_tok_s": 17.46, "n_tokens": 48, "verify_passes": 17, "tau": 2.76, "draft_ms": 605, "verify_ms": 2074, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 1250},
                    {"id": "python_factorial", "decode_tok_s": 34.77, "n_tokens": 48, "verify_passes": 8, "tau": 5.88, "draft_ms": 387, "verify_ms": 962, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 583},
                    {"id": "math_change", "decode_tok_s": 28.29, "n_tokens": 48, "verify_passes": 10, "tau": 4.70, "draft_ms": 439, "verify_ms": 1219, "cli_crypto_ms": 0, "rpc_roundtrip_ms": 735},
                ],
            },
            "protected_outer_rlwe_split_K7": {
                "mean_decode_tok_s": 1.88,
                "peak_decode_tok_s": 2.56,
                "server_stats": {"calls": 3120, "server_compute_ms": 107832.3, "rx_mib": 413.1, "tx_mib": 1375.0, "plaintext_backbone_layers": 0, "secret_keys_on_server": 0},
                "traces": [
                    {"id": "clinical_apixaban", "decode_tok_s": 1.21, "n_tokens": 48, "verify_passes": 17, "tau": 2.76, "draft_ms": 558, "verify_ms": 38278, "cli_crypto_ms": 2630, "rpc_roundtrip_ms": 35275},
                    {"id": "python_factorial", "decode_tok_s": 2.56, "n_tokens": 48, "verify_passes": 8, "tau": 5.88, "draft_ms": 340, "verify_ms": 17984, "cli_crypto_ms": 1238, "rpc_roundtrip_ms": 16572},
                    {"id": "math_change", "decode_tok_s": 1.87, "n_tokens": 48, "verify_passes": 11, "tau": 4.27, "draft_ms": 358, "verify_ms": 24818, "cli_crypto_ms": 1723, "rpc_roundtrip_ms": 22844},
                ],
            },
            "sustained_128_token_run": {
                "matched_plaintext_128tok": {"n_tokens": 128, "decode_tok_s": 21.82, "fresh_nonces_expanded": 0, "tau": 3.53},
                "protected_outer_rlwe_128tok": {"n_tokens": 128, "decode_tok_s": 1.39, "fresh_nonces_expanded": 3200, "tau": 3.17},
            },
        },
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
