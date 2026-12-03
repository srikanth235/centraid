#!/usr/bin/env python3
"""Pure-Triton depthwise causal_conv1d (kernel_size=4) + SiLU for Qwen3.5 GatedDeltaNet.
Eliminates HuggingFace's slow PyTorch fallback with zero C++/nvcc wheel build time!
Supports both single-step decode (T=1) and multi-token speculative verify (T=2..32) with in-place state update.
"""
from __future__ import annotations

import torch
import triton
import triton.language as tl


@triton.jit
def _causal_conv1d_update_k4_kernel(
    X_ptr,       # [B, C, T] bf16/fp16/fp32
    State_ptr,   # [B, C, 4] same dtype (updated in-place to last 4 inputs!)
    W_ptr,       # [C, 4]
    Bias_ptr,    # [C] or dummy if HAS_BIAS=False
    Out_ptr,     # [B, C, T]
    stride_xb, stride_xc, stride_xt,
    stride_sb, stride_sc, stride_sk,
    stride_wc, stride_wk,
    stride_ob, stride_oc, stride_ot,
    C, T,
    HAS_BIAS: tl.constexpr,
    APPLY_SILU: tl.constexpr,
    BLOCK_C: tl.constexpr,
):
    pid_b = tl.program_id(0)
    pid_c = tl.program_id(1)
    offs_c = pid_c * BLOCK_C + tl.arange(0, BLOCK_C)
    mask = offs_c < C

    # Load 4 conv weights [BLOCK_C]
    w0 = tl.load(W_ptr + offs_c * stride_wc + 0 * stride_wk, mask=mask, other=0.0).to(tl.float32)
    w1 = tl.load(W_ptr + offs_c * stride_wc + 1 * stride_wk, mask=mask, other=0.0).to(tl.float32)
    w2 = tl.load(W_ptr + offs_c * stride_wc + 2 * stride_wk, mask=mask, other=0.0).to(tl.float32)
    w3 = tl.load(W_ptr + offs_c * stride_wc + 3 * stride_wk, mask=mask, other=0.0).to(tl.float32)
    bias = tl.load(Bias_ptr + offs_c, mask=mask, other=0.0).to(tl.float32) if HAS_BIAS else 0.0

    # Load previous 4 state elements (state[:, :, 0..3])
    s_base = State_ptr + pid_b * stride_sb + offs_c * stride_sc
    s0 = tl.load(s_base + 0 * stride_sk, mask=mask, other=0.0).to(tl.float32)
    s1 = tl.load(s_base + 1 * stride_sk, mask=mask, other=0.0).to(tl.float32)
    s2 = tl.load(s_base + 2 * stride_sk, mask=mask, other=0.0).to(tl.float32)
    s3 = tl.load(s_base + 3 * stride_sk, mask=mask, other=0.0).to(tl.float32)

    x_base = X_ptr + pid_b * stride_xb + offs_c * stride_xc
    o_base = Out_ptr + pid_b * stride_ob + offs_c * stride_oc

    for t in range(T):
        xt = tl.load(x_base + t * stride_xt, mask=mask, other=0.0).to(tl.float32)
        y = s1 * w0 + s2 * w1 + s3 * w2 + xt * w3 + bias
        if APPLY_SILU:
            y = y * tl.sigmoid(y)
        tl.store(o_base + t * stride_ot, y, mask=mask)
        s0 = s1
        s1 = s2
        s2 = s3
        s3 = xt

    # Write updated 4-tap conv state [s0, s1, s2, s3] back in-place!
    tl.store(s_base + 0 * stride_sk, s0, mask=mask)
    tl.store(s_base + 1 * stride_sk, s1, mask=mask)
    tl.store(s_base + 2 * stride_sk, s2, mask=mask)
    tl.store(s_base + 3 * stride_sk, s3, mask=mask)


def triton_causal_conv1d_update(
    x: torch.Tensor,          # [B, C] or [B, C, T]
    conv_state: torch.Tensor, # [B, C, 4] (modified in-place!)
    weight: torch.Tensor,     # [C, 4] or [C, 1, 4]
    bias: torch.Tensor | None = None,
    activation: str | None = "silu",
    **kwargs,
) -> torch.Tensor:
    squeeze_t = (x.ndim == 2)
    x3 = x.unsqueeze(-1) if squeeze_t else x
    B, C, T = x3.shape
    w = weight.squeeze(1) if weight.ndim == 3 else weight
    assert w.shape == (C, 4) and conv_state.shape[-1] == 4
    out = torch.empty_like(x3)
    has_bias = bias is not None
    b_ptr = bias if has_bias else w
    BLOCK_C = 128
    grid = (B, triton.cdiv(C, BLOCK_C))
    _causal_conv1d_update_k4_kernel[grid](
        x3, conv_state, w, b_ptr, out,
        x3.stride(0), x3.stride(1), x3.stride(2),
        conv_state.stride(0), conv_state.stride(1), conv_state.stride(2),
        w.stride(0), w.stride(1),
        out.stride(0), out.stride(1), out.stride(2),
        C, T,
        HAS_BIAS=has_bias,
        APPLY_SILU=(activation in ("silu", "swish")),
        BLOCK_C=BLOCK_C,
    )
    return out.squeeze(-1) if squeeze_t else out
