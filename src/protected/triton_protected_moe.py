#!/usr/bin/env python3
"""Triton Kernels for Protected Outer-RLWE Server AND Matched Optimized Plaintext Split Baseline.
1. triton_yb_gate_up / triton_yb_down:
   Computes ONLY Y_b = (W_active @ b_ct) mod 2^32 + truncated Gaussian smudging noise + >>14 modswitch
   in-place on H100 INT8 Tensor Cores (ZERO secret or mask operands!).
2. triton_plain_gate_up / triton_plain_down:
   Matched 1-limb INT8 Tensor-Core MoE kernels for the Apples-to-Apples Plaintext Split Baseline!
"""
from __future__ import annotations

import torch
import triton
import triton.language as tl


@triton.jit
def _split_b_to_limbs16_kernel(
    B_ptr,       # [K, B] int32
    Out_ptr,     # [B, K, 16] int8 (cols 0..3 hold 4 balanced int8 limbs; cols 4..15 = 0 for tl.dot)
    K, B,
    BLOCK_K: tl.constexpr,
):
    pid_b = tl.program_id(0)
    pid_k = tl.program_id(1)
    offs_k = pid_k * BLOCK_K + tl.arange(0, BLOCK_K)
    mask = offs_k < K

    vb = tl.load(B_ptr + offs_k * B + pid_b, mask=mask, other=0).to(tl.int64) & 0xFFFFFFFF
    b0 = vb & 0xFF; c0 = (b0 >= 128).to(tl.int64); lb0 = (b0 - c0 * 256).to(tl.int8)
    u1 = ((vb >> 8) + c0) & 0xFFFFFF; b1 = u1 & 0xFF; c1 = (b1 >= 128).to(tl.int64); lb1 = (b1 - c1 * 256).to(tl.int8)
    u2 = ((u1 >> 8) + c1) & 0xFFFF; b2 = u2 & 0xFF; c2 = (b2 >= 128).to(tl.int64); lb2 = (b2 - c2 * 256).to(tl.int8)
    u3 = ((u2 >> 8) + c2) & 0xFF; c3 = (u3 >= 128).to(tl.int64); lb3 = (u3 - c3 * 256).to(tl.int8)

    base_out = (pid_b * K + offs_k) * 16
    tl.store(Out_ptr + base_out + 0, lb0, mask=mask)
    tl.store(Out_ptr + base_out + 1, lb1, mask=mask)
    tl.store(Out_ptr + base_out + 2, lb2, mask=mask)
    tl.store(Out_ptr + base_out + 3, lb3, mask=mask)
    z = tl.zeros((BLOCK_K,), dtype=tl.int8)
    for c in tl.static_range(4, 16):
        tl.store(Out_ptr + base_out + c, z, mask=mask)


@triton.jit
def _yb_gate_up_kernel(
    W_ptr,       # [256, 1024, 2048] int8
    L_ptr,       # [B, 2048, 16] int8
    Top8_ptr,    # [B, 8] int32
    Out_ptr,     # [B, 8, 1024] uint16 (ONLY Y_b_u16 — NO unmasking!)
    seed,
    flood_sigma,
    M: tl.constexpr,
    K: tl.constexpr,
    BLOCK_M: tl.constexpr,
    BLOCK_K: tl.constexpr,
):
    pid_bk = tl.program_id(0)
    pid_m = tl.program_id(1)
    b = pid_bk // 8
    e = tl.load(Top8_ptr + pid_bk).to(tl.int64)

    offs_m = pid_m * BLOCK_M + tl.arange(0, BLOCK_M)
    offs_n = tl.arange(0, 16)
    offs_k = tl.arange(0, BLOCK_K)

    w_base = W_ptr + e * (M * K) + offs_m[:, None] * K
    l_base = L_ptr + b * (K * 16) + offs_n[None, :]

    acc = tl.zeros((BLOCK_M, 16), dtype=tl.int32)
    for k0 in range(0, K, BLOCK_K):
        w_tile = tl.load(w_base + (k0 + offs_k[None, :]))
        l_tile = tl.load(l_base + (k0 + offs_k[:, None]) * 16)
        acc = tl.dot(w_tile, l_tile, acc=acc, out_dtype=tl.int32)

    col_idx = tl.arange(0, 16)
    yb0 = tl.sum(tl.where(col_idx[None, :] == 0, acc, 0), axis=1).to(tl.int64)
    yb1 = tl.sum(tl.where(col_idx[None, :] == 1, acc, 0), axis=1).to(tl.int64)
    yb2 = tl.sum(tl.where(col_idx[None, :] == 2, acc, 0), axis=1).to(tl.int64)
    yb3 = tl.sum(tl.where(col_idx[None, :] == 3, acc, 0), axis=1).to(tl.int64)
    yb = (yb0 + (yb1 << 8) + (yb2 << 16) + (yb3 << 24)) & 0xFFFFFFFF

    rng_off = pid_bk * M + offs_m
    noise = tl.randn(seed, rng_off) * flood_sigma
    flood = tl.minimum(tl.maximum(tl.extra.cuda.libdevice.llrint(noise), -3072), 3072).to(tl.int64)
    yb_u16 = (((yb + flood + 8192) >> 14) & 0xFFFF).to(tl.uint16)
    tl.store(Out_ptr + pid_bk * M + offs_m, yb_u16)


@triton.jit
def _yb_down_kernel(
    W_ptr,       # [256, 2048, 512] int8
    L_ptr,       # [B, 4096, 16] int8
    Top8_ptr,    # [B, 8] int32
    Out_ptr,     # [B, 2048] uint16 (row-major [B, 2048] ready for 2-tok RLWE packing!)
    seed,
    flood_sigma,
    M: tl.constexpr,
    K_EX: tl.constexpr,
    BLOCK_M: tl.constexpr,
    BLOCK_K: tl.constexpr,
):
    pid_b = tl.program_id(0)
    pid_m = tl.program_id(1)
    offs_m = pid_m * BLOCK_M + tl.arange(0, BLOCK_M)
    offs_n = tl.arange(0, 16)
    offs_k = tl.arange(0, BLOCK_K)

    acc = tl.zeros((BLOCK_M, 16), dtype=tl.int32)
    for slot in range(8):
        e = tl.load(Top8_ptr + pid_b * 8 + slot).to(tl.int64)
        w_base = W_ptr + e * (M * K_EX) + offs_m[:, None] * K_EX
        l_base = L_ptr + (pid_b * 8 + slot) * (K_EX * 16) + offs_n[None, :]
        for k0 in range(0, K_EX, BLOCK_K):
            w_tile = tl.load(w_base + (k0 + offs_k[None, :]))
            l_tile = tl.load(l_base + (k0 + offs_k[:, None]) * 16)
            acc = tl.dot(w_tile, l_tile, acc=acc, out_dtype=tl.int32)

    col_idx = tl.arange(0, 16)
    yb0 = tl.sum(tl.where(col_idx[None, :] == 0, acc, 0), axis=1).to(tl.int64)
    yb1 = tl.sum(tl.where(col_idx[None, :] == 1, acc, 0), axis=1).to(tl.int64)
    yb2 = tl.sum(tl.where(col_idx[None, :] == 2, acc, 0), axis=1).to(tl.int64)
    yb3 = tl.sum(tl.where(col_idx[None, :] == 3, acc, 0), axis=1).to(tl.int64)
    yb = (yb0 + (yb1 << 8) + (yb2 << 16) + (yb3 << 24)) & 0xFFFFFFFF

    rng_off = pid_b * M + offs_m
    noise = tl.randn(seed, rng_off) * flood_sigma
    flood = tl.minimum(tl.maximum(tl.extra.cuda.libdevice.llrint(noise), -3072), 3072).to(tl.int64)
    yb_u16 = (((yb + flood + 8192) >> 14) & 0xFFFF).to(tl.uint16)
    tl.store(Out_ptr + pid_b * M + offs_m, yb_u16)


def triton_yb_gate_up(
    W_gu: torch.Tensor, b_ct: torch.Tensor, top8: torch.Tensor,
    limbs_buf: torch.Tensor, out_u16: torch.Tensor, seed: int = 1, flood_sigma: float = 512.0
) -> torch.Tensor:
    B = b_ct.shape[1]
    _split_b_to_limbs16_kernel[(B, 2048 // 64)](b_ct, limbs_buf, 2048, B, BLOCK_K=64)
    _yb_gate_up_kernel[(B * 8, 1024 // 64)](
        W_gu, limbs_buf, top8, out_u16, seed, flood_sigma,
        M=1024, K=2048, BLOCK_M=64, BLOCK_K=64, num_warps=4, num_stages=3,
    )
    return out_u16


def triton_yb_down(
    W_dn: torch.Tensor, b_dn: torch.Tensor, top8: torch.Tensor,
    limbs_buf: torch.Tensor, out_u16: torch.Tensor, seed: int = 2, flood_sigma: float = 512.0
) -> torch.Tensor:
    B = b_dn.shape[1]
    _split_b_to_limbs16_kernel[(B, 4096 // 64)](b_dn, limbs_buf, 4096, B, BLOCK_K=64)
    _yb_down_kernel[(B, 2048 // 64)](
        W_dn, limbs_buf, top8, out_u16, seed, flood_sigma,
        M=2048, K_EX=512, BLOCK_M=64, BLOCK_K=64, num_warps=4, num_stages=3,
    )
    return out_u16


# ==============================================================================
# Matched Plaintext 1-Limb INT8 Tensor-Core MoE Kernels (Apples-to-Apples Baseline)
# ==============================================================================
@triton.jit
def _plain_gate_up_kernel(
    W_ptr,       # [256, 1024, 2048] int8
    X_ptr,       # [B, 2048, 16] int8 (col 0 holds quantized x_i8; cols 1..15 = 0)
    WScale_ptr,  # [256] float32
    XScale_ptr,  # [B] float32
    Top8_ptr,    # [B, 8] int32
    Out_ptr,     # [B, 8, 1024] bfloat16
    M: tl.constexpr,
    K: tl.constexpr,
    BLOCK_M: tl.constexpr,
    BLOCK_K: tl.constexpr,
):
    pid_bk = tl.program_id(0)
    pid_m = tl.program_id(1)
    b = pid_bk // 8
    e = tl.load(Top8_ptr + pid_bk).to(tl.int64)
    ws = tl.load(WScale_ptr + e)
    xs = tl.load(XScale_ptr + b)

    offs_m = pid_m * BLOCK_M + tl.arange(0, BLOCK_M)
    offs_n = tl.arange(0, 16)
    offs_k = tl.arange(0, BLOCK_K)
    w_base = W_ptr + e * (M * K) + offs_m[:, None] * K
    x_base = X_ptr + b * (K * 16) + offs_n[None, :]

    acc = tl.zeros((BLOCK_M, 16), dtype=tl.int32)
    for k0 in range(0, K, BLOCK_K):
        w_tile = tl.load(w_base + (k0 + offs_k[None, :]))
        x_tile = tl.load(x_base + (k0 + offs_k[:, None]) * 16)
        acc = tl.dot(w_tile, x_tile, acc=acc, out_dtype=tl.int32)

    col_idx = tl.arange(0, 16)
    y = tl.sum(tl.where(col_idx[None, :] == 0, acc, 0), axis=1).to(tl.float32) * (ws * xs)
    tl.store(Out_ptr + pid_bk * M + offs_m, y.to(tl.bfloat16))


@triton.jit
def _plain_down_kernel(
    W_ptr,       # [256, 2048, 512] int8
    X_ptr,       # [B, 4096, 16] int8 (col 0 holds quantized x_dn_i8)
    XScale_ptr,  # [B] float32 (already includes w_max!)
    Top8_ptr,    # [B, 8] int32
    Out_ptr,     # [B, 2048] bfloat16
    M: tl.constexpr,
    K_EX: tl.constexpr,
    BLOCK_M: tl.constexpr,
    BLOCK_K: tl.constexpr,
):
    pid_b = tl.program_id(0)
    pid_m = tl.program_id(1)
    xs = tl.load(XScale_ptr + pid_b)
    offs_m = pid_m * BLOCK_M + tl.arange(0, BLOCK_M)
    offs_n = tl.arange(0, 16)
    offs_k = tl.arange(0, BLOCK_K)

    acc = tl.zeros((BLOCK_M, 16), dtype=tl.int32)
    for slot in range(8):
        e = tl.load(Top8_ptr + pid_b * 8 + slot).to(tl.int64)
        w_base = W_ptr + e * (M * K_EX) + offs_m[:, None] * K_EX
        x_base = X_ptr + (pid_b * 8 + slot) * (K_EX * 16) + offs_n[None, :]
        for k0 in range(0, K_EX, BLOCK_K):
            w_tile = tl.load(w_base + (k0 + offs_k[None, :]))
            x_tile = tl.load(x_base + (k0 + offs_k[:, None]) * 16)
            acc = tl.dot(w_tile, x_tile, acc=acc, out_dtype=tl.int32)

    col_idx = tl.arange(0, 16)
    y = tl.sum(tl.where(col_idx[None, :] == 0, acc, 0), axis=1).to(tl.float32) * xs
    tl.store(Out_ptr + pid_b * M + offs_m, y.to(tl.bfloat16))


def triton_plain_gate_up(
    W_gu: torch.Tensor, s_gu: torch.Tensor, x_bf16: torch.Tensor, top8: torch.Tensor
) -> torch.Tensor:
    B, K = x_bf16.shape
    xf = x_bf16.float()
    xs = (xf.abs().amax(dim=1).clamp_min(1e-6) / 127.0)  # [B]
    xi8 = torch.round(xf / xs[:, None]).clamp(-127, 127).to(torch.int8)
    x_pad = torch.zeros((B, K, 16), dtype=torch.int8, device=W_gu.device)
    x_pad[:, :, 0] = xi8
    out = torch.empty((B, 8, 1024), dtype=torch.bfloat16, device=W_gu.device)
    _plain_gate_up_kernel[(B * 8, 1024 // 64)](
        W_gu, x_pad, s_gu, xs, top8, out,
        M=1024, K=2048, BLOCK_M=64, BLOCK_K=64, num_warps=4, num_stages=3,
    )
    return out


def triton_plain_down(
    W_dn: torch.Tensor, x_dn_fp: torch.Tensor, w_max: torch.Tensor, top8: torch.Tensor
) -> torch.Tensor:
    B, K = x_dn_fp.shape
    xs_raw = (x_dn_fp.abs().amax(dim=1).clamp_min(1e-6) / 127.0)
    xi8 = torch.round(x_dn_fp / xs_raw[:, None]).clamp(-127, 127).to(torch.int8)
    x_pad = torch.zeros((B, K, 16), dtype=torch.int8, device=W_dn.device)
    x_pad[:, :, 0] = xi8
    xs_eff = xs_raw * w_max
    out = torch.empty((B, 2048), dtype=torch.bfloat16, device=W_dn.device)
    _plain_down_kernel[(B, 2048 // 64)](
        W_dn, x_pad, xs_eff, top8, out,
        M=2048, K_EX=512, BLOCK_M=64, BLOCK_K=64, num_warps=4, num_stages=3,
    )
    return out
