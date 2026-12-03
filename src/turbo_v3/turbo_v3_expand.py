#!/usr/bin/env python3
"""Turbo-v3.1 Online Galois Ephemeral-Key Expander (6-level stride-32 Expand + exact RNS ModSwitch).

Compresses B * 960 scalar RLWE(s_j) keys (80 MiB at B=8) down to B * 15 packed seeded RLWE
ciphertexts (1.64 MiB at B=8, 3.28 MiB at B=16) using 6 session Galois keys (~1.5 MiB one-time).
Server runs 6 vectorized levels of Expand in Q_EXP = P1 * P2 * P3 (~54.7 bits) and applies exact
RNS ModSwitch (/ P3) down to Q_OUT = P1 * P2 (~41.15 bits), outputting NTT-domain keys directly
for TurboV3Server.eval_gate_up and eval_down.
"""
from __future__ import annotations

import hashlib
import os
from typing import List, Tuple

import torch

from turbo_v3_rlwe import (
    DELTA_R,
    INV_P1_MOD_P2,
    N_IN,
    N_R,
    P1,
    P2,
    PSI1,
    PSI2,
    Q_OUT,
    TritonNTT2048,
)

P3 = 12289
PSI3 = 41  # 41^2048 == 12288 == -1 (mod 12289)
Q_EXP = Q_OUT * P3  # 29,926,782,365,872,129 (~2^54.73)
INV_Q12_MOD_P3 = pow(Q_OUT % P3, P3 - 2, P3)
INV_P3_MOD_P1 = pow(P3, P1 - 2, P1)
INV_P3_MOD_P2 = pow(P3, P2 - 2, P2)

EXP_LEVELS = 6
EXP_STRIDE = N_R >> EXP_LEVELS  # 32
EXP_N_PACKED = N_IN // (1 << EXP_LEVELS)  # 960 / 64 = 15 exact!
EXP_T_LIST = [(N_R >> (k + 5)) + 1 for k in range(EXP_LEVELS)]  # [65, 33, 17, 9, 5, 3]
EXP_SHIFTS = [EXP_STRIDE << k for k in range(EXP_LEVELS)]       # [32, 64, 128, 256, 512, 1024]

# Balanced base-64 gadget decomposition (10 digits: 60 >= 54.73 bits)
BG_BITS = 6
BG = 1 << BG_BITS  # 64
BG_HALF = BG >> 1  # 32
N_DIGITS = 10

# Pre-scaled plaintext multiplier so (64 * DELTA_EXP) / P3 == DELTA_R
DELTA_EXP = (DELTA_R * P3 + 32) // 64
DELTA_EXP_P1 = DELTA_EXP % P1
DELTA_EXP_P2 = DELTA_EXP % P2
DELTA_EXP_P3 = DELTA_EXP % P3

# Precompute bit-reversal table for 6 bits (0..63)
BITREV6 = [int(f"{i:06b}"[::-1], 2) for i in range(64)]


def _build_automorph_tables(dev: torch.device) -> List[Tuple[torch.Tensor, torch.Tensor]]:
    """Precompute gather indices and signs (+1/-1) for sigma_t on R = Z[X]/(X^2048 + 1)."""
    tables = []
    for t in EXP_T_LIST:
        # sigma_t(sum_j a_j X^j) = sum_j a_j * sign(j) * X^{dest(j)}
        # Equivalently: out[dest] = a[src] * sign_src
        src = [0] * N_R
        sgn = [1] * N_R
        for j in range(N_R):
            q_div, rem = divmod(j * t, N_R)
            src[rem] = j
            sgn[rem] = -1 if (q_div & 1) else 1
        tables.append((
            torch.tensor(src, dtype=torch.long, device=dev),
            torch.tensor(sgn, dtype=torch.int64, device=dev),
        ))
    return tables


def _apply_automorph_rns(
    a1: torch.Tensor, a2: torch.Tensor, a3: torch.Tensor,
    src_idx: torch.Tensor, sgn: torch.Tensor,
) -> Tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
    """Apply sigma_t to batched RNS polynomials [..., N_R] int32."""
    o1 = (a1[..., src_idx].to(torch.int64) * sgn) % P1
    o2 = (a2[..., src_idx].to(torch.int64) * sgn) % P2
    o3 = (a3[..., src_idx].to(torch.int64) * sgn) % P3
    return o1.to(torch.int32), o2.to(torch.int32), o3.to(torch.int32)


def _mul_x_neg_rns(
    a1: torch.Tensor, a2: torch.Tensor, a3: torch.Tensor, shift: int,
) -> Tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
    """Multiply batched RNS polynomials [..., N_R] by X^{-shift} mod (X^N_R + 1)."""
    def _one(a: torch.Tensor, p: int) -> torch.Tensor:
        hi = a[..., shift:]
        lo = (-a[..., :shift].to(torch.int64)) % p
        return torch.cat([hi, lo.to(torch.int32)], dim=-1)
    return _one(a1, P1), _one(a2, P2), _one(a3, P3)


def _expand_seeded_c1_rns(seed16: bytes, count: int, dev: torch.device) -> Tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
    """Deterministic fast expansion of uniform c1 in Z_{P1} x Z_{P2} x Z_{P3} from 16-byte nonce."""
    # Use deterministic torch Generator seeded via BLAKE2s-256(seed16) for fast GPU generation
    # (client and server share the same public 16-byte nonce).
    h = hashlib.blake2s(seed16, digest_size=8).digest()
    s_int = int.from_bytes(h, "little") & 0x7FFFFFFFFFFFFFFF
    gen = torch.Generator(device="cpu").manual_seed(s_int)
    c1_1 = torch.randint(0, P1, (count, N_R), dtype=torch.int32, generator=gen).to(dev)
    c1_2 = torch.randint(0, P2, (count, N_R), dtype=torch.int32, generator=gen).to(dev)
    c1_3 = torch.randint(0, P3, (count, N_R), dtype=torch.int32, generator=gen).to(dev)
    return c1_1, c1_2, c1_3


def _rns_balanced_decompose(a1: torch.Tensor, a2: torch.Tensor, a3: torch.Tensor) -> torch.Tensor:
    """Reconstruct [..., N_R] RNS -> centered int64 in [-Q_EXP/2, Q_EXP/2) -> [..., N_DIGITS, N_R] int16 in [-32, +31]."""
    a1_64 = a1.to(torch.int64)
    a2_64 = a2.to(torch.int64)
    a3_64 = a3.to(torch.int64)
    t12 = (((a2_64 - a1_64) % P2) * INV_P1_MOD_P2) % P2
    v12 = a1_64 + t12 * P1
    t3 = (((a3_64 - (v12 % P3)) % P3) * INV_Q12_MOD_P3) % P3
    v = v12 + t3 * Q_OUT
    v = torch.where(v >= (Q_EXP >> 1), v - Q_EXP, v)

    digits = []
    cur = v
    for _ in range(N_DIGITS):
        rem = cur & (BG - 1)
        d = torch.where(rem >= BG_HALF, rem - BG, rem)
        digits.append(d.to(torch.int16))
        cur = (cur - d) >> BG_BITS
    return torch.stack(digits, dim=-2).contiguous()


def generate_galois_keys(
    z_poly: torch.Tensor,
    ntt1: TritonNTT2048,
    ntt2: TritonNTT2048,
    ntt3: TritonNTT2048,
    dev: torch.device,
) -> dict:
    """Client-side one-time generation of 6 Galois key-switching keys for Expand."""
    tables = _build_automorph_tables(dev)
    z1 = ntt1.ntt(z_poly.to(torch.int16)).to(torch.int64)
    z2 = ntt2.ntt(z_poly.to(torch.int16)).to(torch.int64)
    z3 = ntt3.ntt(z_poly.to(torch.int16)).to(torch.int64)

    gk_list = []
    bg_pows = [pow(BG, d) for d in range(N_DIGITS)]
    for k in range(EXP_LEVELS):
        src_idx, sgn = tables[k]
        zt = z_poly[src_idx] * sgn  # sigma_t(z) in coeff domain
        zt1 = ntt1.ntt(zt.to(torch.int16)).to(torch.int64)
        zt2 = ntt2.ntt(zt.to(torch.int16)).to(torch.int64)
        zt3 = ntt3.ntt(zt.to(torch.int16)).to(torch.int64)

        # Sample random a_d in NTT domain directly (equivalent to uniform in coeff domain)
        a1 = torch.randint(0, P1, (N_DIGITS, N_R), dtype=torch.int32, device=dev)
        a2 = torch.randint(0, P2, (N_DIGITS, N_R), dtype=torch.int32, device=dev)
        a3 = torch.randint(0, P3, (N_DIGITS, N_R), dtype=torch.int32, device=dev)

        e_r = torch.clamp(torch.round(torch.randn((N_DIGITS, N_R), device=dev) * 3.2), -19, 19).to(torch.int16)
        e1 = ntt1.ntt(e_r).to(torch.int64)
        e2 = ntt2.ntt(e_r).to(torch.int64)
        e3 = ntt3.ntt(e_r).to(torch.int64)

        pows_1 = torch.tensor([p % P1 for p in bg_pows], dtype=torch.int64, device=dev)[:, None]
        pows_2 = torch.tensor([p % P2 for p in bg_pows], dtype=torch.int64, device=dev)[:, None]
        pows_3 = torch.tensor([p % P3 for p in bg_pows], dtype=torch.int64, device=dev)[:, None]

        # gk = (b_d, a_d) where b_d + a_d * z == B_g^d * sigma_t(z) + e_d
        b1 = ((pows_1 * zt1[None, :] + e1 - a1.to(torch.int64) * z1[None, :]) % P1).to(torch.int32)
        b2 = ((pows_2 * zt2[None, :] + e2 - a2.to(torch.int64) * z2[None, :]) % P2).to(torch.int32)
        b3 = ((pows_3 * zt3[None, :] + e3 - a3.to(torch.int64) * z3[None, :]) % P3).to(torch.int32)
        gk_list.append((b1, a1, b2, a2, b3, a3))
    return {"gk": gk_list}


def pack_encrypt_ephemeral_secrets(
    s_batch: torch.Tensor,  # [B, 960] int64 in {-1, 0, 1}
    z_poly: torch.Tensor,   # [2048] int64 in {-1, 0, 1}
    ntt1: TritonNTT2048,
    ntt2: TritonNTT2048,
    ntt3: TritonNTT2048,
    dev: torch.device,
) -> Tuple[bytes, torch.Tensor, torch.Tensor, torch.Tensor]:
    """Client packs [B, 960] ternary secrets into [B * 15, 2048] seeded RLWE ciphertexts over Q_EXP.
    Returns (seed16, c0_1, c0_2, c0_3) in coefficient domain (total wire size ~1.64 MiB for B=8).
    """
    B = s_batch.shape[0]
    count = B * EXP_N_PACKED
    seed16 = os.urandom(16)
    c1_1, c1_2, c1_3 = _expand_seeded_c1_rns(seed16, count, dev)

    # Place s[b, 64*c + bitrev(r)] at coeff r * 32
    s_view = s_batch.view(B, EXP_N_PACKED, 64)
    bitrev_t = torch.tensor(BITREV6, dtype=torch.long, device=dev)
    s_perm = s_view[:, :, bitrev_t].reshape(count, 64)

    m_poly = torch.zeros((count, N_R), dtype=torch.int64, device=dev)
    m_poly[:, 0::EXP_STRIDE] = s_perm

    # c0 = Delta_exp * m(X) + e(X) - c1(X) * z(X) in coeff domain
    e_r = torch.clamp(torch.round(torch.randn((count, N_R), device=dev) * 3.2), -19, 19).to(torch.int64)

    z1_n = ntt1.ntt(z_poly.to(torch.int16)).to(torch.int64)
    z2_n = ntt2.ntt(z_poly.to(torch.int16)).to(torch.int64)
    z3_n = ntt3.ntt(z_poly.to(torch.int16)).to(torch.int64)

    c1z_1 = ntt1.intt(((ntt1.ntt(c1_1).to(torch.int64) * z1_n[None, :]) % P1).to(torch.int32)).to(torch.int64)
    c1z_2 = ntt2.intt(((ntt2.ntt(c1_2).to(torch.int64) * z2_n[None, :]) % P2).to(torch.int32)).to(torch.int64)
    c1z_3 = ntt3.intt(((ntt3.ntt(c1_3).to(torch.int64) * z3_n[None, :]) % P3).to(torch.int32)).to(torch.int64)

    c0_1 = ((m_poly * DELTA_EXP_P1 + e_r - c1z_1) % P1).to(torch.int32)
    c0_2 = ((m_poly * DELTA_EXP_P2 + e_r - c1z_2) % P2).to(torch.int32)
    c0_3 = ((m_poly * DELTA_EXP_P3 + e_r - c1z_3) % P3).to(torch.int32)
    return seed16, c0_1, c0_2, c0_3


class GaloisExpander2048:
    """Server-side 6-level vectorized Galois Expand + exact RNS ModSwitch -> NTT keys for TurboV3Server."""

    def __init__(self, dev: torch.device, ntt1: TritonNTT2048, ntt2: TritonNTT2048):
        self.dev = dev
        self.ntt1 = ntt1
        self.ntt2 = ntt2
        self.ntt3 = TritonNTT2048(P3, PSI3, dev)
        self.tables = _build_automorph_tables(dev)
        self.gk_list = None

    def set_galois_keys(self, gk_dict: dict):
        self.gk_list = gk_dict["gk"]

    def _key_switch(
        self, c1_1: torch.Tensor, c1_2: torch.Tensor, c1_3: torch.Tensor, level: int,
    ) -> Tuple[torch.Tensor, torch.Tensor, torch.Tensor, torch.Tensor, torch.Tensor, torch.Tensor]:
        """Key-switch sigma_t(c1) from key sigma_t(z) back to z. Returns (ks0_1, ks1_1, ks0_2, ks1_2, ks0_3, ks1_3) in coeff domain."""
        b1, a1, b2, a2, b3, a3 = self.gk_list[level]
        M = c1_1.shape[0]
        dig = _rns_balanced_decompose(c1_1, c1_2, c1_3)  # [M, N_DIGITS, N_R] int16

        d1 = self.ntt1.ntt(dig).to(torch.int64)
        ks0_1_n = (d1 * b1[None, :, :].to(torch.int64)).sum(dim=1) % P1
        ks1_1_n = (d1 * a1[None, :, :].to(torch.int64)).sum(dim=1) % P1
        del d1
        ks0_1 = self.ntt1.intt(ks0_1_n.to(torch.int32))
        ks1_1 = self.ntt1.intt(ks1_1_n.to(torch.int32))
        del ks0_1_n, ks1_1_n

        d2 = self.ntt2.ntt(dig).to(torch.int64)
        ks0_2_n = (d2 * b2[None, :, :].to(torch.int64)).sum(dim=1) % P2
        ks1_2_n = (d2 * a2[None, :, :].to(torch.int64)).sum(dim=1) % P2
        del d2
        ks0_2 = self.ntt2.intt(ks0_2_n.to(torch.int32))
        ks1_2 = self.ntt2.intt(ks1_2_n.to(torch.int32))
        del ks0_2_n, ks1_2_n

        d3 = self.ntt3.ntt(dig).to(torch.int64)
        del dig
        ks0_3_n = (d3 * b3[None, :, :].to(torch.int64)).sum(dim=1) % P3
        ks1_3_n = (d3 * a3[None, :, :].to(torch.int64)).sum(dim=1) % P3
        del d3
        ks0_3 = self.ntt3.intt(ks0_3_n.to(torch.int32))
        ks1_3 = self.ntt3.intt(ks1_3_n.to(torch.int32))
        del ks0_3_n, ks1_3_n
        return ks0_1, ks1_1, ks0_2, ks1_2, ks0_3, ks1_3

    @torch.no_grad()
    def expand_to_ntt(
        self, B: int, seed16: bytes, c0_1: torch.Tensor, c0_2: torch.Tensor, c0_3: torch.Tensor,
    ) -> Tuple[torch.Tensor, torch.Tensor, torch.Tensor, torch.Tensor]:
        """Expand [B * 15, N_R] packed RLWE -> [B, 960, N_R] NTT-domain RLWE over Q_OUT = P1 * P2."""
        assert self.gk_list is not None, "Call set_galois_keys first"
        count = B * EXP_N_PACKED
        c1_1_all, c1_2_all, c1_3_all = _expand_seeded_c1_rns(seed16, count, self.dev)

        CHUNK_B = 4
        out_c0_n1, out_c1_n1, out_c0_n2, out_c1_n2 = [], [], [], []
        for b_st in range(0, B, CHUNK_B):
            b_en = min(b_st + CHUNK_B, B)
            cb = b_en - b_st
            s0 = b_st * EXP_N_PACKED
            s1 = b_en * EXP_N_PACKED
            cur0_1, cur0_2, cur0_3 = c0_1[s0:s1], c0_2[s0:s1], c0_3[s0:s1]
            cur1_1, cur1_2, cur1_3 = c1_1_all[s0:s1], c1_2_all[s0:s1], c1_3_all[s0:s1]

            for k in range(EXP_LEVELS):
                src_idx, sgn = self.tables[k]
                shift = EXP_SHIFTS[k]

                s0_1, s0_2, s0_3 = _apply_automorph_rns(cur0_1, cur0_2, cur0_3, src_idx, sgn)
                s1_1, s1_2, s1_3 = _apply_automorph_rns(cur1_1, cur1_2, cur1_3, src_idx, sgn)

                ks0_1, ks1_1, ks0_2, ks1_2, ks0_3, ks1_3 = self._key_switch(s1_1, s1_2, s1_3, k)
                sc0_1 = ((s0_1.to(torch.int64) + ks0_1.to(torch.int64)) % P1).to(torch.int32)
                sc0_2 = ((s0_2.to(torch.int64) + ks0_2.to(torch.int64)) % P2).to(torch.int32)
                sc0_3 = ((s0_3.to(torch.int64) + ks0_3.to(torch.int64)) % P3).to(torch.int32)
                sc1_1, sc1_2, sc1_3 = ks1_1, ks1_2, ks1_3

                e0_1 = ((cur0_1.to(torch.int64) + sc0_1.to(torch.int64)) % P1).to(torch.int32)
                e0_2 = ((cur0_2.to(torch.int64) + sc0_2.to(torch.int64)) % P2).to(torch.int32)
                e0_3 = ((cur0_3.to(torch.int64) + sc0_3.to(torch.int64)) % P3).to(torch.int32)
                e1_1 = ((cur1_1.to(torch.int64) + sc1_1.to(torch.int64)) % P1).to(torch.int32)
                e1_2 = ((cur1_2.to(torch.int64) + sc1_2.to(torch.int64)) % P2).to(torch.int32)
                e1_3 = ((cur1_3.to(torch.int64) + sc1_3.to(torch.int64)) % P3).to(torch.int32)

                d0_1 = ((cur0_1.to(torch.int64) - sc0_1.to(torch.int64)) % P1).to(torch.int32)
                d0_2 = ((cur0_2.to(torch.int64) - sc0_2.to(torch.int64)) % P2).to(torch.int32)
                d0_3 = ((cur0_3.to(torch.int64) - sc0_3.to(torch.int64)) % P3).to(torch.int32)
                d1_1 = ((cur1_1.to(torch.int64) - sc1_1.to(torch.int64)) % P1).to(torch.int32)
                d1_2 = ((cur1_2.to(torch.int64) - sc1_2.to(torch.int64)) % P2).to(torch.int32)
                d1_3 = ((cur1_3.to(torch.int64) - sc1_3.to(torch.int64)) % P3).to(torch.int32)
                o0_1, o0_2, o0_3 = _mul_x_neg_rns(d0_1, d0_2, d0_3, shift)
                o1_1, o1_2, o1_3 = _mul_x_neg_rns(d1_1, d1_2, d1_3, shift)

                cur0_1 = torch.stack([e0_1, o0_1], dim=1).reshape(-1, N_R)
                cur0_2 = torch.stack([e0_2, o0_2], dim=1).reshape(-1, N_R)
                cur0_3 = torch.stack([e0_3, o0_3], dim=1).reshape(-1, N_R)
                cur1_1 = torch.stack([e1_1, o1_1], dim=1).reshape(-1, N_R)
                cur1_2 = torch.stack([e1_2, o1_2], dim=1).reshape(-1, N_R)
                cur1_3 = torch.stack([e1_3, o1_3], dim=1).reshape(-1, N_R)

            def _ms(a1: torch.Tensor, a2: torch.Tensor, a3: torch.Tensor) -> Tuple[torch.Tensor, torch.Tensor]:
                a3_64 = a3.to(torch.int64)
                r3 = torch.where(a3_64 > (P3 >> 1), a3_64 - P3, a3_64)
                m1 = (((a1.to(torch.int64) - r3) % P1) * INV_P3_MOD_P1) % P1
                m2 = (((a2.to(torch.int64) - r3) % P2) * INV_P3_MOD_P2) % P2
                return m1.to(torch.int32), m2.to(torch.int32)

            ms0_1, ms0_2 = _ms(cur0_1, cur0_2, cur0_3)
            ms1_1, ms1_2 = _ms(cur1_1, cur1_2, cur1_3)

            out_c0_n1.append(self.ntt1.ntt(ms0_1).view(cb, N_IN, N_R))
            out_c1_n1.append(self.ntt1.ntt(ms1_1).view(cb, N_IN, N_R))
            out_c0_n2.append(self.ntt2.ntt(ms0_2).view(cb, N_IN, N_R))
            out_c1_n2.append(self.ntt2.ntt(ms1_2).view(cb, N_IN, N_R))

        return (
            torch.cat(out_c0_n1, dim=0).contiguous(),
            torch.cat(out_c1_n1, dim=0).contiguous(),
            torch.cat(out_c0_n2, dim=0).contiguous(),
            torch.cat(out_c1_n2, dim=0).contiguous(),
        )
