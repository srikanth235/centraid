#!/usr/bin/env python3
"""M5-Hyper: Minimal, Zero-Wrapper, CUDA-Graphable Qwen3.5 Engine.
Directly executes the exact loaded weights of Qwen3.5-0.8B (drafter) or Qwen3.5-35B-A3B
non-MoE backbone (client) with:
  - 0.83 ms Triton causal_conv1d_update (eliminates HF PyTorch fallback)
  - Native FLA fused_recurrent_gated_delta_rule (eliminates HF Python recurrence loop)
  - Static pre-allocated KV + conv + recurrent caches (zero torch.cat, 100% CUDA-Graphable)
  - Exact partial-RoPE via transformers' apply_rotary_pos_emb + precomputed cos/sin tables
"""
from __future__ import annotations

import torch
import torch.nn.functional as F
from fla.ops.gated_delta_rule import fused_recurrent_gated_delta_rule
from transformers.models.qwen3_5.modeling_qwen3_5 import apply_rotary_pos_emb

from triton_causal_conv1d import triton_causal_conv1d_update


class FastQwen35Runner:
    """Zero-wrapper static-cache runner for Qwen3.5 dense (0.8B) or split-MoE (35B client)."""

    def __init__(self, hf_model, max_seq: int = 512, moe_fn=None):
        self.model = hf_model.model
        self.lm_head = hf_model.lm_head
        self.layers = list(self.model.layers)
        self.n_layers = len(self.layers)
        self.cfg = hf_model.config
        self.max_seq = max_seq
        self.moe_fn = moe_fn  # None for dense 0.8B; callable(li, h_normed) -> mlp_out for 35B client
        self.dev = next(self.model.parameters()).device
        self.dtype = next(self.model.parameters()).dtype

        # Identify layer types & pre-allocate static caches
        self.is_linear = [getattr(lay, "block_type", getattr(lay, "layer_type", "")) == "linear_attention" for lay in self.layers]
        self.conv_states: list[torch.Tensor | None] = [None] * self.n_layers
        self.rec_states: list[torch.Tensor | None] = [None] * self.n_layers
        self.k_caches: list[torch.Tensor | None] = [None] * self.n_layers
        self.v_caches: list[torch.Tensor | None] = [None] * self.n_layers

        for li, lay in enumerate(self.layers):
            if self.is_linear[li]:
                la = lay.linear_attn
                c_dim = la.conv1d.weight.shape[0]
                self.conv_states[li] = torch.zeros((1, c_dim, 4), dtype=self.dtype, device=self.dev)
                self.rec_states[li] = torch.zeros(
                    (1, la.num_v_heads, la.head_k_dim, la.head_v_dim), dtype=torch.float32, device=self.dev
                )
            else:
                sa = lay.self_attn
                n_kv = sa.k_proj.weight.shape[0] // sa.head_dim
                self.k_caches[li] = torch.zeros((1, n_kv, max_seq, sa.head_dim), dtype=self.dtype, device=self.dev)
                self.v_caches[li] = torch.zeros((1, n_kv, max_seq, sa.head_dim), dtype=self.dtype, device=self.dev)

        # Precompute full cos/sin tables [1, max_seq, rope_dim] once!
        pos_all = torch.arange(max_seq, device=self.dev, dtype=torch.long).unsqueeze(0)
        dummy_h = torch.zeros((1, max_seq, self.cfg.hidden_size), dtype=self.dtype, device=self.dev)
        cos_all, sin_all = self.model.rotary_emb(dummy_h, pos_all)
        self.cos_table = cos_all.contiguous()  # [1, max_seq, rope_dim]
        self.sin_table = sin_all.contiguous()

        # Precompute static causal mask [max_seq, max_seq] (True = attend)
        self.causal_mask = torch.tril(torch.ones((max_seq, max_seq), dtype=torch.bool, device=self.dev))
        self.cur_pos = 0

        # Static graph state for CUDA-Graphed T=1 decode (used by 0.8B drafter)
        self._g1: torch.cuda.CUDAGraph | None = None
        self._g1_tok: torch.Tensor | None = None
        self._g1_pos: torch.Tensor | None = None
        self._g1_mask: torch.Tensor | None = None
        self._g1_logits: torch.Tensor | None = None

        # Per-layer CUDA Graphs for non-MoE half of 35B client at fixed verify width T_ver
        self._g_mix: dict[int, list[torch.cuda.CUDAGraph]] = {}
        self._g_mix_h_in: dict[int, torch.Tensor] = {}
        self._g_mix_pos: dict[int, torch.Tensor] = {}
        self._g_mix_mask: dict[int, torch.Tensor] = {}
        self._g_mix_h_res: dict[int, torch.Tensor] = {}
        self._g_mix_h_norm: dict[int, torch.Tensor] = {}

        # Pre-allocated reusable snapshot buffers (zero clone() allocs!)
        self._snap_cs = [torch.empty_like(t) if t is not None else None for t in self.conv_states]
        self._snap_rs = [torch.empty_like(t) if t is not None else None for t in self.rec_states]
        self._snap_pos = 0

        # Single 40-layer CUDA Graph for 0-RTT T=1 replay using cached MoE outputs!
        self._g_rep1: torch.cuda.CUDAGraph | None = None
        self._g_rep1_tok: torch.Tensor | None = None
        self._g_rep1_pos: torch.Tensor | None = None
        self._g_rep1_mask: torch.Tensor | None = None
        self._g_rep1_moe: torch.Tensor | None = None  # [n_layers, 1, hidden_size]

    def reset(self):
        self.cur_pos = 0
        for li in range(self.n_layers):
            if self.conv_states[li] is not None:
                self.conv_states[li].zero_()
                self.rec_states[li].zero_()

    def snapshot_recurrent_inplace(self):
        self._snap_pos = self.cur_pos
        for li in range(self.n_layers):
            if self.conv_states[li] is not None:
                self._snap_cs[li].copy_(self.conv_states[li])
                self._snap_rs[li].copy_(self.rec_states[li])

    def restore_recurrent_inplace(self):
        self.cur_pos = self._snap_pos
        for li in range(self.n_layers):
            if self.conv_states[li] is not None:
                self.conv_states[li].copy_(self._snap_cs[li])
                self.rec_states[li].copy_(self._snap_rs[li])

    def snapshot_recurrent(self) -> tuple[int, list[torch.Tensor | None], list[torch.Tensor | None]]:
        return (
            self.cur_pos,
            [t.clone() if t is not None else None for t in self.conv_states],
            [t.clone() if t is not None else None for t in self.rec_states],
        )

    def restore_recurrent(self, snap):
        pos, cs, rs = snap
        self.cur_pos = pos
        for li in range(self.n_layers):
            if cs[li] is not None:
                self.conv_states[li].copy_(cs[li])
                self.rec_states[li].copy_(rs[li])

    def capture_replay_step1(self):
        """Capture ALL 40 layers of T=1 replay (using cached MoE outputs) into ONE CUDA Graph!"""
        self._g_rep1_tok = torch.zeros((1, 1), dtype=torch.long, device=self.dev)
        self._g_rep1_pos = torch.zeros((1,), dtype=torch.long, device=self.dev)
        self._g_rep1_mask = torch.zeros((1, 1, 1, self.max_seq), dtype=torch.bool, device=self.dev)
        self._g_rep1_mask[:, :, :, 0] = True
        self._g_rep1_moe = torch.zeros((self.n_layers, 1, self.cfg.hidden_size), dtype=self.dtype, device=self.dev)

        def rep1_body():
            h = self.model.embed_tokens(self._g_rep1_tok)
            for li, lay in enumerate(self.layers):
                hn = lay.input_layernorm(h)
                if self.is_linear[li]:
                    h = h + self._run_linear_attn(li, hn)
                else:
                    h = h + self._run_full_attn(li, hn, self._g_rep1_pos, self._g_rep1_mask)
                h = h + self._g_rep1_moe[li : li + 1]

        s = torch.cuda.Stream()
        s.wait_stream(torch.cuda.current_stream())
        with torch.cuda.stream(s):
            for _ in range(3):
                rep1_body()
        torch.cuda.current_stream().wait_stream(s)
        self.reset()
        self._g_rep1 = torch.cuda.CUDAGraph()
        with torch.cuda.graph(self._g_rep1):
            rep1_body()
        torch.cuda.synchronize()
        self.reset()

    def replay_tokens_fast(self, tok_list: list[int], moe_cache_40xT: torch.Tensor):
        """Advance 40L recurrent + KV state over accepted tokens via ONE CUDA Graph replay per token!"""
        for t_idx, tid in enumerate(tok_list):
            pos = self.cur_pos
            self._g_rep1_tok.fill_(tid)
            self._g_rep1_pos.fill_(pos)
            self._g_rep1_mask.copy_(self.causal_mask[pos : pos + 1, :self.max_seq].view(1, 1, 1, self.max_seq))
            self._g_rep1_moe.copy_(moe_cache_40xT[:, t_idx : t_idx + 1, :])
            self._g_rep1.replay()
            self.cur_pos = pos + 1

    def _run_linear_attn(self, li: int, h: torch.Tensor) -> torch.Tensor:
        la = self.layers[li].linear_attn
        B, T, _ = h.shape
        mixed_qkv = la.in_proj_qkv(h).transpose(1, 2).contiguous()  # [1, C, T]
        z = la.in_proj_z(h).reshape(B, T, -1, la.head_v_dim)
        beta = la.in_proj_b(h).sigmoid()
        g = -la.A_log.float().exp() * F.softplus(la.in_proj_a(h).float() + la.dt_bias)

        mixed_qkv = triton_causal_conv1d_update(
            mixed_qkv, self.conv_states[li], la.conv1d.weight, la.conv1d.bias, "silu"
        ).transpose(1, 2)

        q, k, v = torch.split(mixed_qkv, [la.key_dim, la.key_dim, la.value_dim], dim=-1)
        q = q.reshape(B, T, la.num_k_heads, la.head_k_dim)
        k = k.reshape(B, T, la.num_k_heads, la.head_k_dim)
        v = v.reshape(B, T, la.num_v_heads, la.head_v_dim)
        if la.num_v_heads > la.num_k_heads:
            rep = la.num_v_heads // la.num_k_heads
            q = q.repeat_interleave(rep, dim=2)
            k = k.repeat_interleave(rep, dim=2)

        core_out, final_state = fused_recurrent_gated_delta_rule(
            q, k, v, g=g, beta=beta,
            initial_state=self.rec_states[li],
            output_final_state=True,
            use_qk_l2norm_in_kernel=True,
        )
        self.rec_states[li].copy_(final_state)
        core_out = la.norm(core_out.reshape(-1, la.head_v_dim), z.reshape(-1, la.head_v_dim)).reshape(B, T, -1)
        return la.out_proj(core_out)

    def _run_full_attn(self, li: int, h: torch.Tensor, pos_idx: torch.Tensor, attn_mask: torch.Tensor) -> torch.Tensor:
        sa = self.layers[li].self_attn
        B, T, _ = h.shape
        q_raw = sa.q_proj(h).view(B, T, -1, sa.head_dim * 2)
        q, gate = torch.chunk(q_raw, 2, dim=-1)
        gate = gate.reshape(B, T, -1)

        q = sa.q_norm(q).transpose(1, 2)  # [1, Hq, T, D]
        k = sa.k_norm(sa.k_proj(h).view(B, T, -1, sa.head_dim)).transpose(1, 2)
        v = sa.v_proj(h).view(B, T, -1, sa.head_dim).transpose(1, 2)

        cos = self.cos_table.index_select(1, pos_idx)
        sin = self.sin_table.index_select(1, pos_idx)
        q, k = apply_rotary_pos_emb(q, k, cos, sin)

        self.k_caches[li].index_copy_(2, pos_idx, k)
        self.v_caches[li].index_copy_(2, pos_idx, v)

        attn_out = F.scaled_dot_product_attention(
            q, self.k_caches[li], self.v_caches[li],
            attn_mask=attn_mask, is_causal=False, scale=sa.scaling, enable_gqa=True,
        )
        attn_out = attn_out.transpose(1, 2).reshape(B, T, -1).contiguous()
        attn_out = attn_out * torch.sigmoid(gate)
        return sa.o_proj(attn_out)

    def _forward_body_dense(self, tok_ids: torch.Tensor, pos_idx: torch.Tensor, attn_mask: torch.Tensor) -> torch.Tensor:
        h = self.model.embed_tokens(tok_ids)
        for li, lay in enumerate(self.layers):
            res = h
            h_n = lay.input_layernorm(h)
            if self.is_linear[li]:
                h = res + self._run_linear_attn(li, h_n)
            else:
                h = res + self._run_full_attn(li, h_n, pos_idx, attn_mask)
            res = h
            h = res + lay.mlp(lay.post_attention_layernorm(h))
        return self.lm_head(self.model.norm(h))

    def forward_prefill(self, inp_ids: torch.Tensor) -> torch.Tensor:
        """Prefill sequence [1, T] from pos=0 (resets state)."""
        self.reset()
        T = inp_ids.shape[1]
        pos_idx = torch.arange(T, device=self.dev, dtype=torch.long)
        attn_mask = self.causal_mask[:T, :self.max_seq].unsqueeze(0).unsqueeze(0)
        if self.moe_fn is None:
            logits = self._forward_body_dense(inp_ids, pos_idx, attn_mask)
        else:
            h = self.model.embed_tokens(inp_ids)
            for li, lay in enumerate(self.layers):
                res = h
                h_n = lay.input_layernorm(h)
                if self.is_linear[li]:
                    h = res + self._run_linear_attn(li, h_n)
                else:
                    h = res + self._run_full_attn(li, h_n, pos_idx, attn_mask)
                res = h
                h = res + self.moe_fn(li, lay.post_attention_layernorm(h))
            logits = self.lm_head(self.model.norm(h))
        self.cur_pos = T
        return logits

    def capture_dense_step1(self):
        """Capture the entire 24-layer T=1 decode step of Qwen3.5-0.8B into ONE CUDA Graph!"""
        assert self.moe_fn is None
        self._g1_tok = torch.zeros((1, 1), dtype=torch.long, device=self.dev)
        self._g1_pos = torch.zeros((1,), dtype=torch.long, device=self.dev)
        self._g1_mask = torch.zeros((1, 1, 1, self.max_seq), dtype=torch.bool, device=self.dev)
        self._g1_mask[:, :, :, 0] = True
        # Warmup on side stream
        s = torch.cuda.Stream()
        s.wait_stream(torch.cuda.current_stream())
        with torch.cuda.stream(s):
            for _ in range(3):
                _ = self._forward_body_dense(self._g1_tok, self._g1_pos, self._g1_mask)
        torch.cuda.current_stream().wait_stream(s)
        self.reset()
        self._g1 = torch.cuda.CUDAGraph()
        with torch.cuda.graph(self._g1):
            self._g1_logits = self._forward_body_dense(self._g1_tok, self._g1_pos, self._g1_mask)
        torch.cuda.synchronize()
        self.reset()

    def step1_dense_fast(self, tok_id: int) -> int:
        """Execute 1 token of Qwen3.5-0.8B via ONE single CUDA Graph replay (~1.2 ms)!"""
        pos = self.cur_pos
        self._g1_tok.fill_(tok_id)
        self._g1_pos.fill_(pos)
        self._g1_mask.copy_(self.causal_mask[pos : pos + 1, :self.max_seq].view(1, 1, 1, self.max_seq))
        self._g1.replay()
        self.cur_pos = pos + 1
        return int(self._g1_logits[0, -1, :].argmax().item())

    def forward_chunk_dense(self, tok_ids: torch.Tensor) -> torch.Tensor:
        """Advance dense drafter by arbitrary chunk [1, T] starting at self.cur_pos."""
        T = tok_ids.shape[1]
        pos = self.cur_pos
        pos_idx = torch.arange(pos, pos + T, device=self.dev, dtype=torch.long)
        attn_mask = self.causal_mask[pos : pos + T, :self.max_seq].unsqueeze(0).unsqueeze(0)
        logits = self._forward_body_dense(tok_ids, pos_idx, attn_mask)
        self.cur_pos = pos + T
        return logits

    def capture_client_verify_graphs(self, T: int):
        """Capture per-layer CUDA Graphs for the non-MoE mixer + layernorms of Qwen3.5-35B at fixed T."""
        assert self.moe_fn is not None
        h_in = torch.zeros((1, T, self.cfg.hidden_size), dtype=self.dtype, device=self.dev)
        pos_idx = torch.arange(T, device=self.dev, dtype=torch.long)
        attn_mask = self.causal_mask[:T, :self.max_seq].unsqueeze(0).unsqueeze(0).clone()
        h_res = torch.empty_like(h_in)
        h_norm = torch.empty_like(h_in)

        def layer_mix(li: int):
            lay = self.layers[li]
            hn = lay.input_layernorm(h_in)
            if self.is_linear[li]:
                mix_out = self._run_linear_attn(li, hn)
            else:
                mix_out = self._run_full_attn(li, hn, pos_idx, attn_mask)
            h_res.copy_(h_in + mix_out)
            h_norm.copy_(lay.post_attention_layernorm(h_res))

        s = torch.cuda.Stream()
        s.wait_stream(torch.cuda.current_stream())
        with torch.cuda.stream(s):
            for li in range(self.n_layers):
                for _ in range(2):
                    layer_mix(li)
        torch.cuda.current_stream().wait_stream(s)
        self.reset()

        mix_pool = torch.cuda.graph_pool_handle()
        graphs = []
        for li in range(self.n_layers):
            g = torch.cuda.CUDAGraph()
            with torch.cuda.graph(g, pool=mix_pool):
                layer_mix(li)
            graphs.append(g)
        torch.cuda.synchronize()
        self.reset()

        self._g_mix[T] = graphs
        self._g_mix_h_in[T] = h_in
        self._g_mix_pos[T] = pos_idx
        self._g_mix_mask[T] = attn_mask
        self._g_mix_h_res[T] = h_res
        self._g_mix_h_norm[T] = h_norm

    def forward_verify_client(self, tok_ids: torch.Tensor) -> torch.Tensor:
        """Run 40-layer speculative verify [1, T] using CUDA-Graphed non-MoE mixers + moe_fn."""
        T = tok_ids.shape[1]
        pos = self.cur_pos
        if T in self._g_mix:
            graphs = self._g_mix[T]
            h_in = self._g_mix_h_in[T]
            pos_idx = self._g_mix_pos[T]
            attn_mask = self._g_mix_mask[T]
            h_res = self._g_mix_h_res[T]
            h_norm = self._g_mix_h_norm[T]
            pos_idx.copy_(torch.arange(pos, pos + T, device=self.dev, dtype=torch.long))
            attn_mask.copy_(self.causal_mask[pos : pos + T, :self.max_seq].unsqueeze(0).unsqueeze(0))
            h_in.copy_(self.model.embed_tokens(tok_ids))
            for li in range(self.n_layers):
                graphs[li].replay()
                mlp_out = self.moe_fn(li, h_norm)
                h_in.copy_(h_res + mlp_out)
            logits = self.lm_head(self.model.norm(h_in))
        else:
            pos_idx = torch.arange(pos, pos + T, device=self.dev, dtype=torch.long)
            attn_mask = self.causal_mask[pos : pos + T, :self.max_seq].unsqueeze(0).unsqueeze(0)
            h = self.model.embed_tokens(tok_ids)
            for li, lay in enumerate(self.layers):
                res = h
                h_n = lay.input_layernorm(h)
                if self.is_linear[li]:
                    h = res + self._run_linear_attn(li, h_n)
                else:
                    h = res + self._run_full_attn(li, h_n, pos_idx, attn_mask)
                res = h
                h = res + self.moe_fn(li, lay.post_attention_layernorm(h))
            logits = self.lm_head(self.model.norm(h))
        self.cur_pos = pos + T
        return logits
