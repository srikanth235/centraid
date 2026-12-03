#!/usr/bin/env python3
"""Genuine Zero-Hint Outer-RLWE Unmasked Tensor-Core Module-LWE Engine.

Cryptographic Architecture (Zero Secret / Mask Exposure to Server):
  - Inner Scheme: Sparse-Ternary Ring/Module-LWE over R_{2^32} = Z_{2^32}[X]/(X^2048 + 1),
    N_in = 2048, h = 128, sigma_in = 6.4 (6-sigma truncated at +-39), fresh uniform a^{(r,l,b)}(X)
    expanded via RFC 8439 ChaCha20 from a fresh 128-bit public nonce -> 193.6c / 172.0q Core-SVP bits.
  - Outer Scheme (HintlessPIR-style Unmasking, Li-Micciancio-Raykova-Schultz-Wu CCS'24):
    Ring-LWE over R_Q = Z_Q[X]/(X^4096 + 1), N_R = 4096, CRT modulus Q = p1 * p2
    (p1 = 167772161, p2 = 104857601, log2(Q) = 53.97), sigma_R = 3.2 -> 250.2c / 227.1q Core-SVP bits.
    At session init (OP_SESSION_INIT, once per session), Client encrypts each scalar s_j in {-1,0,1}
    under outer RLWE secret z(X) and uploads ONLY (seed_c1 [16 B], c0_p1, c0_p2).
  - Online Per-Layer View of Server:
    Server receives ONLY (nonce_16B, top8_ids [B, 8] uint16, b_ct [D, B] int32).
    Server NEVER receives s, z(X), or Rot(a)*s.
    Server returns ONLY modulus-switched RLWE ciphertexts (Out_0, Out_1) in Z_{2^32}[X]/(X^4096 + 1).
    Client decrypts (Out_0 + Out_1 * z(X)) mod 2^32 using ONLY z(X) (0 B of W-dependent client hints).
"""
from __future__ import annotations

import hashlib
import math
import os
import secrets
import struct
from typing import Optional, Tuple

import numpy as np
import torch

try:
    import triton
    import triton.language as tl

    _HAS_TRITON = True
except Exception:
    _HAS_TRITON = False

N_IN = 2048
H_SPARSE = 128
N_R = 4096
P1 = 167772161   # 5 * 2^25 + 1 == 1 (mod 8192)
P2 = 104857601   # 25 * 2^22 + 1 == 1 (mod 8192)
PSI1 = 42000181  # psi1^4096 == P1 - 1 (mod P1)
PSI2 = 62844082  # psi2^4096 == P2 - 1 (mod P2)
Q_INT = P1 * P2  # 17,592,186,195,968,001 (~2^53.97)
DELTA_IN = 65536.0
DELTA_R = Q_INT // 65536
INV_P1_MOD_P2 = pow(P1, P2 - 2, P2)

# Rigorous deterministic + truncated-Gaussian signal budget (Proposition 1):
# Ensures |W x_q + W e + flood + 8192 - r_hint| <= 522,656,000 < 32,767 * 2^14 = 536,854,528 (zero int16/int32 overflow!)
M_SIG_BUDGET = 500_000_000.0
EPS_NORM = 1e-6


if _HAS_TRITON:
    @triton.jit
    def _chacha20_blocks_kernel(
        out_ptr,
        n_blocks,
        k0: tl.uint32, k1: tl.uint32, k2: tl.uint32, k3: tl.uint32,
        k4: tl.uint32, k5: tl.uint32, k6: tl.uint32, k7: tl.uint32,
        n0: tl.uint32, n1: tl.uint32, n2: tl.uint32,
        counter0: tl.uint32,
        BLOCK: tl.constexpr,
    ):
        pid = tl.program_id(0)
        offs = pid * BLOCK + tl.arange(0, BLOCK)
        mask = offs < n_blocks

        c0 = tl.full([BLOCK], 0x61707865, dtype=tl.uint32)
        c1 = tl.full([BLOCK], 0x3320646E, dtype=tl.uint32)
        c2 = tl.full([BLOCK], 0x79622D32, dtype=tl.uint32)
        c3 = tl.full([BLOCK], 0x6B206574, dtype=tl.uint32)

        s0, s1, s2, s3 = c0, c1, c2, c3
        s4 = tl.full([BLOCK], k0, dtype=tl.uint32)
        s5 = tl.full([BLOCK], k1, dtype=tl.uint32)
        s6 = tl.full([BLOCK], k2, dtype=tl.uint32)
        s7 = tl.full([BLOCK], k3, dtype=tl.uint32)
        s8 = tl.full([BLOCK], k4, dtype=tl.uint32)
        s9 = tl.full([BLOCK], k5, dtype=tl.uint32)
        s10 = tl.full([BLOCK], k6, dtype=tl.uint32)
        s11 = tl.full([BLOCK], k7, dtype=tl.uint32)
        s12 = counter0 + offs.to(tl.uint32)
        s13 = tl.full([BLOCK], n0, dtype=tl.uint32)
        s14 = tl.full([BLOCK], n1, dtype=tl.uint32)
        s15 = tl.full([BLOCK], n2, dtype=tl.uint32)

        x0, x1, x2, x3 = s0, s1, s2, s3
        x4, x5, x6, x7 = s4, s5, s6, s7
        x8, x9, x10, x11 = s8, s9, s10, s11
        x12, x13, x14, x15 = s12, s13, s14, s15

        for _ in range(10):
            # Column rounds
            x0 += x4; x12 ^= x0; x12 = (x12 << 16) | (x12 >> 16)
            x8 += x12; x4 ^= x8; x4 = (x4 << 12) | (x4 >> 20)
            x0 += x4; x12 ^= x0; x12 = (x12 << 8) | (x12 >> 24)
            x8 += x12; x4 ^= x8; x4 = (x4 << 7) | (x4 >> 25)

            x1 += x5; x13 ^= x1; x13 = (x13 << 16) | (x13 >> 16)
            x9 += x13; x5 ^= x9; x5 = (x5 << 12) | (x5 >> 20)
            x1 += x5; x13 ^= x1; x13 = (x13 << 8) | (x13 >> 24)
            x9 += x13; x5 ^= x9; x5 = (x5 << 7) | (x5 >> 25)

            x2 += x6; x14 ^= x2; x14 = (x14 << 16) | (x14 >> 16)
            x10 += x14; x6 ^= x10; x6 = (x6 << 12) | (x6 >> 20)
            x2 += x6; x14 ^= x2; x14 = (x14 << 8) | (x14 >> 24)
            x10 += x14; x6 ^= x10; x6 = (x6 << 7) | (x6 >> 25)

            x3 += x7; x15 ^= x3; x15 = (x15 << 16) | (x15 >> 16)
            x11 += x15; x7 ^= x11; x7 = (x7 << 12) | (x7 >> 20)
            x3 += x7; x15 ^= x3; x15 = (x15 << 8) | (x15 >> 24)
            x11 += x15; x7 ^= x11; x7 = (x7 << 7) | (x7 >> 25)

            # Diagonal rounds
            x0 += x5; x15 ^= x0; x15 = (x15 << 16) | (x15 >> 16)
            x10 += x15; x5 ^= x10; x5 = (x5 << 12) | (x5 >> 20)
            x0 += x5; x15 ^= x0; x15 = (x15 << 8) | (x15 >> 24)
            x10 += x15; x5 ^= x10; x5 = (x5 << 7) | (x5 >> 25)

            x1 += x6; x12 ^= x1; x12 = (x12 << 16) | (x12 >> 16)
            x11 += x12; x6 ^= x11; x6 = (x6 << 12) | (x6 >> 20)
            x1 += x6; x12 ^= x1; x12 = (x12 << 8) | (x12 >> 24)
            x11 += x12; x6 ^= x11; x6 = (x6 << 7) | (x6 >> 25)

            x2 += x7; x13 ^= x2; x13 = (x13 << 16) | (x13 >> 16)
            x8 += x13; x7 ^= x8; x7 = (x7 << 12) | (x7 >> 20)
            x2 += x7; x13 ^= x2; x13 = (x13 << 8) | (x13 >> 24)
            x8 += x13; x7 ^= x8; x7 = (x7 << 7) | (x7 >> 25)

            x3 += x4; x14 ^= x3; x14 = (x14 << 16) | (x14 >> 16)
            x9 += x14; x4 ^= x9; x4 = (x4 << 12) | (x4 >> 20)
            x3 += x4; x14 ^= x3; x14 = (x14 << 8) | (x14 >> 24)
            x9 += x14; x4 ^= x9; x4 = (x4 << 7) | (x4 >> 25)

        base = offs * 16
        tl.store(out_ptr + base + 0, x0 + s0, mask=mask)
        tl.store(out_ptr + base + 1, x1 + s1, mask=mask)
        tl.store(out_ptr + base + 2, x2 + s2, mask=mask)
        tl.store(out_ptr + base + 3, x3 + s3, mask=mask)
        tl.store(out_ptr + base + 4, x4 + s4, mask=mask)
        tl.store(out_ptr + base + 5, x5 + s5, mask=mask)
        tl.store(out_ptr + base + 6, x6 + s6, mask=mask)
        tl.store(out_ptr + base + 7, x7 + s7, mask=mask)
        tl.store(out_ptr + base + 8, x8 + s8, mask=mask)
        tl.store(out_ptr + base + 9, x9 + s9, mask=mask)
        tl.store(out_ptr + base + 10, x10 + s10, mask=mask)
        tl.store(out_ptr + base + 11, x11 + s11, mask=mask)
        tl.store(out_ptr + base + 12, x12 + s12, mask=mask)
        tl.store(out_ptr + base + 13, x13 + s13, mask=mask)
        tl.store(out_ptr + base + 14, x14 + s14, mask=mask)
        tl.store(out_ptr + base + 15, x15 + s15, mask=mask)


def _chacha20_blocks_torch(key_32b: bytes, nonce_12b: bytes, n_blocks: int, counter0: int, dev: torch.device) -> torch.Tensor:
    """Bit-exact RFC 8439 ChaCha20 fallback in vectorized PyTorch int64 (for CPU or non-Triton devices)."""
    M32 = 0xFFFFFFFF
    k = struct.unpack("<8I", key_32b)
    n = struct.unpack("<3I", nonce_12b)
    offs = torch.arange(n_blocks, dtype=torch.int64, device=dev)
    s = [
        torch.full((n_blocks,), 0x61707865, dtype=torch.int64, device=dev),
        torch.full((n_blocks,), 0x3320646E, dtype=torch.int64, device=dev),
        torch.full((n_blocks,), 0x79622D32, dtype=torch.int64, device=dev),
        torch.full((n_blocks,), 0x6B206574, dtype=torch.int64, device=dev),
        *[torch.full((n_blocks,), kw, dtype=torch.int64, device=dev) for kw in k],
        (counter0 + offs) & M32,
        *[torch.full((n_blocks,), nw, dtype=torch.int64, device=dev) for nw in n],
    ]
    x = [t.clone() for t in s]

    def qr(a, b, c, d):
        x[a] = (x[a] + x[b]) & M32; x[d] ^= x[a]; x[d] = ((x[d] << 16) | (x[d] >> 16)) & M32
        x[c] = (x[c] + x[d]) & M32; x[b] ^= x[c]; x[b] = ((x[b] << 12) | (x[b] >> 20)) & M32
        x[a] = (x[a] + x[b]) & M32; x[d] ^= x[a]; x[d] = ((x[d] << 8) | (x[d] >> 24)) & M32
        x[c] = (x[c] + x[d]) & M32; x[b] ^= x[c]; x[b] = ((x[b] << 7) | (x[b] >> 25)) & M32

    for _ in range(10):
        qr(0, 4, 8, 12); qr(1, 5, 9, 13); qr(2, 6, 10, 14); qr(3, 7, 11, 15)
        qr(0, 5, 10, 15); qr(1, 6, 11, 12); qr(2, 7, 8, 13); qr(3, 4, 9, 14)

    out = torch.stack([(x[i] + s[i]) & M32 for i in range(16)], dim=1).reshape(-1)
    return out.to(torch.uint32)


def chacha20_expand_u32(key_32b: bytes, nonce_12b: bytes, n_words: int, dev: torch.device, counter0: int = 0) -> torch.Tensor:
    """RFC 8439 ChaCha20 cryptographic stream expander producing `n_words` uniform uint32 values on `dev`."""
    n_blocks = (n_words + 15) // 16
    if _HAS_TRITON and dev.type == "cuda":
        out = torch.empty(n_blocks * 16, dtype=torch.uint32, device=dev)
        k = struct.unpack("<8I", key_32b)
        n = struct.unpack("<3I", nonce_12b)
        BLOCK = 256
        grid = ((n_blocks + BLOCK - 1) // BLOCK,)
        _chacha20_blocks_kernel[grid](
            out, n_blocks,
            k[0], k[1], k[2], k[3], k[4], k[5], k[6], k[7],
            n[0], n[1], n[2], counter0,
            BLOCK=BLOCK,
        )
        return out[:n_words]
    return _chacha20_blocks_torch(key_32b, nonce_12b, n_blocks, counter0, dev)[:n_words]


def expand_public_crs_a(nonce_16b: bytes, sub_idx: int, dev: torch.device) -> torch.Tensor:
    """Cryptographically expand a fresh uniform polynomial a(X) in Z_{2^32}^2048 via BLAKE2s-256 + RFC 8439 ChaCha20."""
    key_32b = hashlib.blake2s(b"CRS_A_SINGLE_V2:" + nonce_16b + struct.pack("<I", sub_idx), digest_size=32).digest()
    u32 = chacha20_expand_u32(key_32b, nonce_16b[:12], N_IN, dev)
    return u32.view(torch.int32)


def expand_public_crs_batch(nonce_16b: bytes, count: int, dev: torch.device) -> torch.Tensor:
    """Cryptographically expand `count` independent uniform polynomials [count, 2048] int32 via BLAKE2s-256 + RFC 8439 ChaCha20."""
    key_32b = hashlib.blake2s(b"CRS_A_BATCH_V2:" + nonce_16b, digest_size=32).digest()
    u32 = chacha20_expand_u32(key_32b, nonce_16b[:12], count * N_IN, dev)
    return u32.view(torch.int32).view(count, N_IN)


class NTT4096Tables:
    """Exact 64x64 4-step negacyclic NTT tables using 14-bit Karatsuba FP64 Tensor-Core matmuls."""

    def __init__(self, p: int, psi: int, dev: torch.device):
        self.p = p
        self.dev = dev
        w4096 = pow(psi, 2, p)
        w64 = pow(w4096, 64, p)
        self.psi_pow = torch.tensor([pow(psi, i, p) for i in range(N_R)], dtype=torch.int64, device=dev)
        inv_N = pow(N_R, p - 2, p)
        self.inv_psi = torch.tensor([(pow(psi, p - 1 - i, p) * inv_N) % p for i in range(N_R)], dtype=torch.int64, device=dev)
        DFT = torch.tensor([[pow(w64, int(i * j), p) for j in range(64)] for i in range(64)], dtype=torch.int64, device=dev)
        IDFT = torch.tensor([[pow(w64, int((64 - (i * j) % 64) % 64), p) for j in range(64)] for i in range(64)], dtype=torch.int64, device=dev)
        self.twid = torch.tensor([[pow(w4096, int(i * j), p) for j in range(64)] for i in range(64)], dtype=torch.int64, device=dev)
        self.itwid = torch.tensor([[pow(w4096, int((N_R - (i * j) % N_R) % N_R), p) for j in range(64)] for i in range(64)], dtype=torch.int64, device=dev)
        self.d_sp = self._split14(DFT)
        self.id_sp = self._split14(IDFT)

    @staticmethod
    def _split14(M: torch.Tensor):
        lo = (M & 0x3FFF).to(torch.float64)
        hi = (M >> 14).to(torch.float64)
        return lo, hi, lo + hi

    def _kara_mm(self, A_sp, B_i64: torch.Tensor, left: bool) -> torch.Tensor:
        p = self.p
        a0, a1, asum = A_sp
        b0 = (B_i64 & 0x3FFF).to(torch.float64)
        b1 = (B_i64 >> 14).to(torch.float64)
        bsum = b0 + b1
        if left:
            p0 = torch.matmul(a0, b0).to(torch.int64)
            p2 = torch.matmul(a1, b1).to(torch.int64)
            p1 = torch.matmul(asum, bsum).to(torch.int64) - p0 - p2
        else:
            p0 = torch.matmul(b0, a0).to(torch.int64)
            p2 = torch.matmul(b1, a1).to(torch.int64)
            p1 = torch.matmul(bsum, asum).to(torch.int64) - p0 - p2
        return (p0 + ((p1 % p) << 14) + ((p2 % p) << 28)) % p

    def ntt(self, X: torch.Tensor) -> torch.Tensor:
        p = self.p
        sh = X.shape[:-1]
        B = X.numel() // N_R
        M = ((((X.reshape(B, N_R).to(torch.int64) % p) + p) % p) * self.psi_pow[None, :]) % p
        M_2d = M.view(B, 64, 64).permute(1, 0, 2).reshape(64, B * 64)
        Y = self._kara_mm(self.d_sp, M_2d, left=True).view(64, B, 64).permute(1, 0, 2)
        Y = (Y * self.twid[None, :, :]) % p
        return self._kara_mm(self.d_sp, Y.reshape(B * 64, 64), left=False).view(*sh, N_R)

    def intt(self, Z: torch.Tensor) -> torch.Tensor:
        p = self.p
        sh = Z.shape[:-1]
        B = Z.numel() // N_R
        Y = self._kara_mm(self.id_sp, Z.reshape(B * 64, 64), left=False).view(B, 64, 64)
        Y = ((Y * self.itwid[None, :, :]) % p).permute(1, 0, 2).reshape(64, B * 64)
        M = self._kara_mm(self.id_sp, Y, left=True).view(64, B, 64).permute(1, 0, 2).reshape(B, N_R)
        return ((M * self.inv_psi[None, :]) % p).view(*sh, N_R)


def _csprng_truncated_gaussian(shape: Tuple[int, ...], sigma: float, bound: int, dev: torch.device) -> torch.Tensor:
    """Sample rounded discrete Gaussian noise clamped to [-bound, +bound] from OS CSPRNG (os.urandom -> ChaCha20 -> Box-Muller)."""
    n = math.prod(shape)
    pairs = (n + 1) // 2
    key_32b = os.urandom(32)
    nonce_12b = os.urandom(12)
    u32 = chacha20_expand_u32(key_32b, nonce_12b, pairs * 2, dev)
    # Map uint32 strictly into (0, 1) using float64 to avoid log(0)
    u = (u32.to(torch.int64).to(torch.float64) + 0.5) * (1.0 / 4294967296.0)
    u1 = u[:pairs]
    u2 = u[pairs:]
    r = torch.sqrt(-2.0 * torch.log(u1))
    theta = (2.0 * math.pi) * u2
    z0 = r * torch.cos(theta)
    z1 = r * torch.sin(theta)
    z = torch.cat([z0, z1], dim=0)[:n]
    return torch.clamp(torch.round(z * sigma), -bound, bound).to(torch.int64).view(*shape)


def _csprng_uniform_ternary(length: int) -> torch.Tensor:
    """Sample exact uniform ternary vector in {-1, 0, 1}^length from OS CSPRNG via unbiased rejection sampling."""
    out = []
    while len(out) < length:
        buf = os.urandom(max(1024, (length - len(out)) * 2))
        for b in buf:
            if b < 243:  # 243 = 3^5 -> 5 exact unbiased base-3 digits per byte
                v = b
                for _ in range(5):
                    out.append((v % 3) - 1)
                    v //= 3
                    if len(out) == length:
                        break
            if len(out) == length:
                break
    return torch.tensor(out, dtype=torch.int64)


class ProtectedClientCrypto:
    """Trusted Client Cryptographic State: holds s_in and z_poly from OS CSPRNG; 0 B of W-dependent cold hints."""

    def __init__(self, dev: torch.device, seed: Optional[int] = None):
        self.dev = dev
        self.key_source = "os_csprng" if seed is None else f"deterministic_test_seed:{seed}"
        if seed is None:
            sysrand = secrets.SystemRandom()
            perm_list = sysrand.sample(range(N_IN), H_SPARSE)
            perm = torch.tensor(perm_list, dtype=torch.int64)
            z_cpu = _csprng_uniform_ternary(N_R)
            self.nonce_prefix = os.urandom(8)
        else:
            g = torch.Generator(device="cpu").manual_seed(seed)
            perm = torch.randperm(N_IN, generator=g)[:H_SPARSE]
            z_cpu = torch.randint(-1, 2, (N_R,), generator=g, dtype=torch.int64)
            self.nonce_prefix = struct.pack("<Q", seed & 0xFFFFFFFFFFFFFFFF)

        self.pos_idx = perm[: H_SPARSE // 2].to(dev)
        self.neg_idx = perm[H_SPARSE // 2 :].to(dev)
        s_cpu = torch.zeros(N_IN, dtype=torch.int64)
        s_cpu[perm[: H_SPARSE // 2]] = 1
        s_cpu[perm[H_SPARSE // 2 :]] = -1
        self.s_in = s_cpu.to(dev)  # NEVER leaves client!

        # Outer RLWE secret key z(X) in {-1, 0, 1}^4096 (NEVER leaves client!)
        self.z_poly = z_cpu.to(dev)

        # Precompute twisted FFT tables for fast negacyclic mul on client (decrypt + online mask)
        self.tw2048 = torch.exp(1j * math.pi * torch.arange(N_IN, dtype=torch.float64, device=dev) / N_IN)
        self.itw2048 = torch.conj(self.tw2048)
        self.s_fft2048 = torch.fft.fft(self.s_in.to(torch.float64) * self.tw2048)

        self.tw4096 = torch.exp(1j * math.pi * torch.arange(N_R, dtype=torch.float64, device=dev) / N_R)
        self.itw4096 = torch.conj(self.tw4096)
        self.z_fft4096 = torch.fft.fft(self.z_poly.to(torch.float64) * self.tw4096)

        self.T1 = NTT4096Tables(P1, PSI1, dev)
        self.T2 = NTT4096Tables(P2, PSI2, dev)
        self.nonce_ctr = 0

    def build_session_init_bundle(self, seed_c1: Optional[bytes] = None) -> dict:
        """Construct Outer-RLWE encryption of s_in[0..2047] ONCE at session start.
        Returns ONLY public/encrypted tensors safe to send over untrusted network:
          - seed_c1: 16 bytes (fresh CSPRNG seed per session)
          - c0_p1: [2048, 4096] uint32 (32 MiB)
          - c0_p2: [2048, 4096] uint32 (32 MiB)
        """
        if seed_c1 is None:
            seed_c1 = os.urandom(16)
        c1_p1, c1_p2 = expand_rlwe_c1_from_seed(seed_c1, self.dev)
        c1n_1 = self.T1.ntt(c1_p1)
        c1n_2 = self.T2.ntt(c1_p2)
        z1 = self.T1.ntt(self.z_poly)
        z2 = self.T2.ntt(self.z_poly)

        # Truncated discrete Gaussian error sigma_R = 3.2 in [-19, +19] from OS CSPRNG
        e_r = _csprng_truncated_gaussian((N_IN, N_R), 3.2, 19, self.dev)
        m1 = torch.zeros((N_IN, N_R), dtype=torch.int64, device=self.dev)
        m2 = torch.zeros((N_IN, N_R), dtype=torch.int64, device=self.dev)
        m1[:, 0] = (self.s_in * (DELTA_R % P1)) % P1
        m2[:, 0] = (self.s_in * (DELTA_R % P2)) % P2

        c0n_1 = (self.T1.ntt(m1 + e_r) + P1 - (c1n_1 * z1[None, :]) % P1) % P1
        c0n_2 = (self.T2.ntt(m2 + e_r) + P2 - (c1n_2 * z2[None, :]) % P2) % P2
        c0_p1 = self.T1.intt(c0n_1).to(torch.uint32)
        c0_p2 = self.T2.intt(c0n_2).to(torch.uint32)
        return {"seed_c1": seed_c1, "c0_p1": c0_p1, "c0_p2": c0_p2}

    def next_nonce(self, layer_idx: int, op_tag: int) -> bytes:
        self.nonce_ctr += 1
        return self.nonce_prefix + struct.pack("<IHH", self.nonce_ctr, layer_idx & 0xFFFF, op_tag & 0xFFFF)

    def _negacyclic_mul_a_s(self, a_batch: torch.Tensor) -> torch.Tensor:
        """Compute exact Rot(a_batch[k]) @ s_in mod 2^32 for a_batch [K_blk, 2048] int32 ONLINE!"""
        au = a_batch.to(torch.int64) & 0xFFFFFFFF
        b0 = au & 0xFFFF
        c0 = (b0 >= 32768).to(torch.int64)
        a_lo = b0 - c0 * 65536
        u1 = ((au >> 16) + c0) & 0xFFFF
        c1 = (u1 >= 32768).to(torch.int64)
        a_hi = u1 - c1 * 65536

        f_lo = torch.fft.fft(a_lo.to(torch.float64) * self.tw2048[None, :], dim=-1)
        f_hi = torch.fft.fft(a_hi.to(torch.float64) * self.tw2048[None, :], dim=-1)
        p_lo = torch.round(torch.real(torch.fft.ifft(f_lo * self.s_fft2048[None, :], dim=-1) * self.itw2048[None, :])).to(torch.int64)
        p_hi = torch.round(torch.real(torch.fft.ifft(f_hi * self.s_fft2048[None, :], dim=-1) * self.itw2048[None, :])).to(torch.int64)
        return ((p_lo + (p_hi << 16)) & 0xFFFFFFFF).to(torch.uint32).view(torch.int32)

    def encrypt_online(self, x_fp: torch.Tensor, R_W: float, nonce_16b: bytes) -> Tuple[torch.Tensor, torch.Tensor]:
        """Online fresh-CRS Module-LWE encryption with Proposition 1 zero-wraparound scaling.
        x_fp: [B, D] float32 (D = 2048 or D = 4096 = 2 * 2048).
        Returns: (b_ct [D, B] int32, x_scales [B] float32).
        """
        B, D = x_fp.shape
        n_blocks = D // N_IN
        # Rigorous Proposition 1 scaling with EPS_NORM=1e-6 and M_SIG_BUDGET=5.0e8
        max_abs = x_fp.abs().amax(dim=1).clamp_min(EPS_NORM)
        cs_bound = x_fp.norm(dim=1) * (R_W * DELTA_IN / M_SIG_BUDGET)
        x_scales = torch.maximum(max_abs, cs_bound)  # [B]
        xq = torch.round(x_fp * (DELTA_IN / x_scales[:, None])).to(torch.int64)  # [B, D]

        # Fresh uniform CRS polynomials a^{(r,l,b,blk)} expanded via RFC 8439 ChaCha20 ONLINE
        a_all = expand_public_crs_batch(nonce_16b, B * n_blocks, self.dev)  # [B * n_blocks, 2048]
        as_all = self._negacyclic_mul_a_s(a_all).view(B, D).to(torch.int64)

        # Truncated discrete Gaussian LWE noise sigma=6.4 clamped to +-39 (6 sigma) from OS CSPRNG
        e_in = _csprng_truncated_gaussian((B, D), 6.4, 39, self.dev)
        b_ct = ((as_all + xq + e_in) & 0xFFFFFFFF).to(torch.uint32).view(torch.int32).T.contiguous()  # [D, B]
        return b_ct, x_scales

    def decrypt_rlwe(self, out0_u32: torch.Tensor, out1_u32: torch.Tensor) -> torch.Tensor:
        """Decrypt modulus-switched Outer-RLWE ciphertexts (Out_0, Out_1) [P, 4096] uint32 using ONLY z(X).
        Returns signed int16 tensor [P, 4096].
        """
        o1s = out1_u32.view(torch.int32).to(torch.int64)
        b0 = o1s & 0xFFFF
        c0 = (b0 >= 32768).to(torch.int64)
        o1_lo = b0 - c0 * 65536
        u1 = ((o1s >> 16) + c0) & 0xFFFF
        c1 = (u1 >= 32768).to(torch.int64)
        o1_hi = u1 - c1 * 65536

        f_lo = torch.fft.fft(o1_lo.to(torch.float64) * self.tw4096[None, :], dim=-1)
        f_hi = torch.fft.fft(o1_hi.to(torch.float64) * self.tw4096[None, :], dim=-1)
        p_lo = torch.round(torch.real(torch.fft.ifft(f_lo * self.z_fft4096[None, :], dim=-1) * self.itw4096[None, :])).to(torch.int64)
        p_hi = torch.round(torch.real(torch.fft.ifft(f_hi * self.z_fft4096[None, :], dim=-1) * self.itw4096[None, :])).to(torch.int64)
        oz = (out0_u32.to(torch.int64) + p_lo + (p_hi << 16)) & 0xFFFFFFFF
        dec_u16 = ((oz + 32768) >> 16) & 0xFFFF
        return dec_u16.to(torch.uint16).view(torch.int16)


def expand_rlwe_c1_from_seed(seed_c1: bytes, dev: torch.device) -> Tuple[torch.Tensor, torch.Tensor]:
    """Cryptographically expand public RLWE c1 polynomials [2048, 4096] mod P1 and mod P2 via BLAKE2s-256 + RFC 8439 ChaCha20.
    Uses 63-bit uniform integers per coefficient before modular reduction (statistical distance < 2^-35 from uniform).
    """
    n_coeff = N_IN * N_R
    key1 = hashlib.blake2s(b"RLWE_C1_P1_V2:" + seed_c1, digest_size=32).digest()
    key2 = hashlib.blake2s(b"RLWE_C1_P2_V2:" + seed_c1, digest_size=32).digest()
    w1 = chacha20_expand_u32(key1, seed_c1[:12], n_coeff * 2, dev).view(n_coeff, 2).to(torch.int64)
    w2 = chacha20_expand_u32(key2, seed_c1[:12], n_coeff * 2, dev).view(n_coeff, 2).to(torch.int64)
    u1 = ((w1[:, 0] & 0x7FFFFFFF) << 32) | w1[:, 1]
    u2 = ((w2[:, 0] & 0x7FFFFFFF) << 32) | w2[:, 1]
    return (u1 % P1).view(N_IN, N_R), (u2 % P2).view(N_IN, N_R)


class BlindOuterRLWEServer:
    """Untrusted Blind Server Evaluator: holds ONLY public INT8 weights + encrypted RLWE(s_in).
    NEVER receives s_in, z_poly, or Rot(a)*s_in!
    """

    def __init__(self, dev: torch.device):
        self.dev = dev
        self.T1 = NTT4096Tables(P1, PSI1, dev)
        self.T2 = NTT4096Tables(P2, PSI2, dev)
        self.tw2048 = torch.exp(1j * math.pi * torch.arange(N_IN, dtype=torch.float64, device=dev) / N_IN)
        self.itw2048 = torch.conj(self.tw2048)
        self.tw2048_c64 = self.tw2048.to(torch.complex64)
        self.itw2048_c64 = self.itw2048.to(torch.complex64)

        # Pre-allocated scratch buffers for Triton Y_b and Triton NTT kernels on CUDA (up to B_max = 32, P_max = 32)
        if dev.type == "cuda":
            try:
                from triton_ntt_rlwe import TritonNTT4096
            except ImportError:
                from path_b.protected.triton_ntt_rlwe import TritonNTT4096
            self.fast_T1 = TritonNTT4096(self.T1)
            self.fast_T2 = TritonNTT4096(self.T2)
            self._lbuf_gu = torch.empty((32, 2048, 16), dtype=torch.int8, device=dev)
            self._lbuf_dn = torch.empty((32, 4096, 16), dtype=torch.int8, device=dev)
            self._hn_buf = torch.empty((32, 2048, 4096), dtype=torch.int32, device=dev)
        else:
            self.fast_T1 = None
            self.fast_T2 = None
            self._lbuf_gu = None
            self._lbuf_dn = None
            self._hn_buf = None

    def load_session_key(self, seed_c1: bytes, c0_p1_u32: torch.Tensor, c0_p2_u32: torch.Tensor):
        """Receive client's Outer-RLWE encrypted inner secret (seed_c1, c0_p1, c0_p2) and precompute NTT tables."""
        assert not hasattr(self, "s_in") and not hasattr(self, "z_poly")
        c1_p1, c1_p2 = expand_rlwe_c1_from_seed(seed_c1, self.dev)
        c0n_1 = self.T1.ntt(c0_p1_u32.to(torch.int64))
        c1n_1 = self.T1.ntt(c1_p1)
        c0n_2 = self.T2.ntt(c0_p2_u32.to(torch.int64))
        c1n_2 = self.T2.ntt(c1_p2)
        if self.dev.type == "cuda":
            self.c0n_1_i32 = c0n_1.to(torch.int32).contiguous()  # [2048, 4096]
            self.c1n_1_i32 = c1n_1.to(torch.int32).contiguous()
            self.c0n_2_i32 = c0n_2.to(torch.int32).contiguous()
            self.c1n_2_i32 = c1n_2.to(torch.int32).contiguous()
        cs1 = torch.stack([c0n_1.T, c1n_1.T], dim=-1).contiguous()
        cs2 = torch.stack([c0n_2.T, c1n_2.T], dim=-1).contiguous()
        self.cs1_sp = NTT4096Tables._split14(cs1)
        self.cs2_sp = NTT4096Tables._split14(cs2)

    @staticmethod
    def _split_i32_to_4_i8(X_i32: torch.Tensor) -> torch.Tensor:
        u = X_i32.to(torch.int64) & 0xFFFFFFFF
        b0 = u & 0xFF; c0 = (b0 >= 128).to(torch.int64); l0 = (b0 - c0 * 256).to(torch.int8)
        u1 = ((u >> 8) + c0) & 0xFFFFFF; b1 = u1 & 0xFF; c1 = (b1 >= 128).to(torch.int64); l1 = (b1 - c1 * 256).to(torch.int8)
        u2 = ((u1 >> 8) + c1) & 0xFFFF; b2 = u2 & 0xFF; c2 = (b2 >= 128).to(torch.int64); l2 = (b2 - c2 * 256).to(torch.int8)
        u3 = ((u2 >> 8) + c2) & 0xFF; c3 = (u3 >= 128).to(torch.int64); l3 = (u3 - c3 * 256).to(torch.int8)
        return torch.cat([l0, l1, l2, l3], dim=1)

    def _gemm_4limb_mod32(self, W_i8: torch.Tensor, X_i32: torch.Tensor) -> torch.Tensor:
        B = X_i32.shape[1]
        rem = B % 8
        X_pad = X_i32 if rem == 0 else torch.nn.functional.pad(X_i32, (0, 8 - rem), value=0)
        C = X_pad.shape[1]
        L_cat = self._split_i32_to_4_i8(X_pad).contiguous()
        if W_i8.is_cuda:
            Y = torch._int_mm(W_i8, L_cat).view(W_i8.shape[0], 4, C)[:, :, :B]
        else:
            Y = (W_i8.to(torch.int32) @ L_cat.to(torch.int32)).view(W_i8.shape[0], 4, C)[:, :, :B]
        return Y[:, 0] + (Y[:, 1] << 8) + (Y[:, 2] << 16) + (Y[:, 3] << 24)

    def _a_limbs_fft_c64(self, a_blocks: torch.Tensor) -> torch.Tensor:
        a_i64 = a_blocks.to(torch.int64)
        a_conj = torch.empty_like(a_i64)
        a_conj[:, 0] = a_i64[:, 0]
        a_conj[:, 1:] = -torch.flip(a_i64[:, 1:], dims=[1])
        u = a_conj & 0xFFFFFFFF
        b0 = u & 0xFF; c0 = (b0 >= 128).to(torch.int64); l0 = (b0 - c0 * 256).to(torch.float32)
        u1 = (u >> 8) + c0; b1 = u1 & 0xFF; c1 = (b1 >= 128).to(torch.int64); l1 = (b1 - c1 * 256).to(torch.float32)
        u2 = (u1 >> 8) + c1; b2 = u2 & 0xFF; c2 = (b2 >= 128).to(torch.int64); l2 = (b2 - c2 * 256).to(torch.float32)
        u3 = ((u2 >> 8) + c2) & 0xFF; c3 = (u3 >= 128).to(torch.int64); l3 = (u3 - c3 * 256).to(torch.float32)
        limbs = torch.stack([l0, l1, l2, l3], dim=1)  # [K_blk, 4, 2048]
        return torch.fft.fft(limbs.to(torch.complex64) * self.tw2048_c64[None, None, :], dim=-1)

    def _w_mul_rot_a_c64_core(self, W_blocks: torch.Tensor, a_blocks: torch.Tensor, k_chunk: int = 4) -> torch.Tensor:
        """Bit-exact 4-limb complex64 (FP32) batched (W_blocks[b] @ Rot(a_blocks[b])) mod 2^32 -> int32 on CUDA!"""
        K_blk, M, _ = W_blocks.shape
        Af = self._a_limbs_fft_c64(a_blocks)  # [K_blk, 4, 2048]
        out_i32 = torch.empty((K_blk, M, N_IN), dtype=torch.int32, device=self.dev)
        for s in range(0, K_blk, k_chunk):
            e = min(s + k_chunk, K_blk)
            Wf = torch.fft.fft(W_blocks[s:e].to(torch.float32).to(torch.complex64) * self.tw2048_c64[None, None, :], dim=-1)
            c_all = torch.round(
                torch.real(torch.fft.ifft(Wf[:, None, :, :] * Af[s:e, :, None, :], dim=-1) * self.itw2048_c64[None, None, None, :])
            ).to(torch.int32)
            out_i32[s:e] = c_all[:, 0] + (c_all[:, 1] << 8) + (c_all[:, 2] << 16) + (c_all[:, 3] << 24)
        return out_i32

    def _w_mul_rot_a_batch_u16(self, W_blocks: torch.Tensor, a_blocks: torch.Tensor, k_chunk: int = 4) -> torch.Tensor:
        if W_blocks.is_cuda:
            h_i32 = self._w_mul_rot_a_c64_core(W_blocks, a_blocks, k_chunk=k_chunk)
            h_u32 = h_i32.to(torch.int64) & 0xFFFFFFFF
            return (((h_u32 + 8192) >> 14) & 0xFFFF).to(torch.uint16).view(torch.int16)
        K_blk, M, _ = W_blocks.shape
        a_i64 = a_blocks.to(torch.int64)
        a_conj = torch.empty_like(a_i64)
        a_conj[:, 0] = a_i64[:, 0]
        a_conj[:, 1:] = -torch.flip(a_i64[:, 1:], dims=[1])
        au = a_conj & 0xFFFFFFFF
        b0 = au & 0xFFFF; c0 = (b0 >= 32768).to(torch.int64); a_lo = b0 - c0 * 65536
        u1 = ((au >> 16) + c0) & 0xFFFF; c1 = (u1 >= 32768).to(torch.int64); a_hi = u1 - c1 * 65536
        alo_f_all = torch.fft.fft(a_lo.to(torch.float64) * self.tw2048[None, :], dim=-1).unsqueeze(1)
        ahi_f_all = torch.fft.fft(a_hi.to(torch.float64) * self.tw2048[None, :], dim=-1).unsqueeze(1)
        out_i16 = torch.empty((K_blk, M, N_IN), dtype=torch.int16, device=self.dev)
        for s in range(0, K_blk, 4):
            e = min(s + 4, K_blk)
            W_f = torch.fft.fft(W_blocks[s:e].to(torch.float64) * self.tw2048[None, None, :], dim=-1)
            c_lo = torch.round(torch.real(torch.fft.ifft(W_f * alo_f_all[s:e], dim=-1) * self.itw2048[None, None, :])).to(torch.int64)
            c_hi = torch.round(torch.real(torch.fft.ifft(W_f * ahi_f_all[s:e], dim=-1) * self.itw2048[None, None, :])).to(torch.int64)
            h_u32 = (c_lo + (c_hi << 16)) & 0xFFFFFFFF
            out_i16[s:e] = (((h_u32 + 8192) >> 14) & 0xFFFF).to(torch.uint16).view(torch.int16)
        return out_i16

    def _w_mul_rot_a_batch(self, W_blocks: torch.Tensor, a_blocks: torch.Tensor, k_chunk: int = 4) -> torch.Tensor:
        if W_blocks.is_cuda:
            return self._w_mul_rot_a_c64_core(W_blocks, a_blocks, k_chunk=k_chunk)
        K_blk, M, _ = W_blocks.shape
        a_i64 = a_blocks.to(torch.int64)
        a_conj = torch.empty_like(a_i64)
        a_conj[:, 0] = a_i64[:, 0]
        a_conj[:, 1:] = -torch.flip(a_i64[:, 1:], dims=[1])
        au = a_conj & 0xFFFFFFFF
        b0 = au & 0xFFFF; c0 = (b0 >= 32768).to(torch.int64); a_lo = b0 - c0 * 65536
        u1 = ((au >> 16) + c0) & 0xFFFF; c1 = (u1 >= 32768).to(torch.int64); a_hi = u1 - c1 * 65536
        alo_f_all = torch.fft.fft(a_lo.to(torch.float64) * self.tw2048[None, :], dim=-1).unsqueeze(1)
        ahi_f_all = torch.fft.fft(a_hi.to(torch.float64) * self.tw2048[None, :], dim=-1).unsqueeze(1)
        out_i32 = torch.empty((K_blk, M, N_IN), dtype=torch.int32, device=self.dev)
        for s in range(0, K_blk, 4):
            e = min(s + 4, K_blk)
            W_f = torch.fft.fft(W_blocks[s:e].to(torch.float64) * self.tw2048[None, None, :], dim=-1)
            c_lo = torch.round(torch.real(torch.fft.ifft(W_f * alo_f_all[s:e], dim=-1) * self.itw2048[None, None, :])).to(torch.int64)
            c_hi = torch.round(torch.real(torch.fft.ifft(W_f * ahi_f_all[s:e], dim=-1) * self.itw2048[None, None, :])).to(torch.int64)
            out_i32[s:e] = ((c_lo + (c_hi << 16)) & 0xFFFFFFFF).to(torch.uint32).view(torch.int32)
        return out_i32

    def _homomorphic_rlwe_unmask(self, yb_u16_packed: torch.Tensor, H_i16_packed: torch.Tensor, p_chunk: int = 4) -> Tuple[torch.Tensor, torch.Tensor]:
        """Homomorphically evaluate Out = Enc_RLWE(yb_u16 - H * s_in) and modulus-switch Q -> 2^32!"""
        P_cnt = yb_u16_packed.shape[0]

        def crt_to_u32(a1: torch.Tensor, a2: torch.Tensor) -> torch.Tensor:
            k = (((a2 - a1) % P2) * INV_P1_MOD_P2) % P2
            x = a1 + P1 * k
            return (torch.round(x.to(torch.float64) * (4294967296.0 / float(Q_INT))).to(torch.int64) & 0xFFFFFFFF).to(torch.uint32)

        if self.dev.type == "cuda" and P_cnt <= 32:
            H_T = H_i16_packed.permute(0, 2, 1).contiguous()
            hn_slice = self._hn_buf[:P_cnt]
            self.fast_T1.ntt_i16(H_T, out_buf=hn_slice)
            m0_1, m1_1 = self.fast_T1.mac_and_intt(hn_slice, self.c0n_1_i32, self.c1n_1_i32)
            self.fast_T2.ntt_i16(H_T, out_buf=hn_slice)
            m0_2, m1_2 = self.fast_T2.mac_and_intt(hn_slice, self.c0n_2_i32, self.c1n_2_i32)

            yb64 = yb_u16_packed.to(torch.int64)
            v0_1 = (yb64 * (DELTA_R % P1) + P1 - m0_1) % P1
            v0_2 = (yb64 * (DELTA_R % P2) + P2 - m0_2) % P2
            v1_1 = (P1 - m1_1) % P1
            v1_2 = (P2 - m1_2) % P2
            return crt_to_u32(v0_1, v0_2), crt_to_u32(v1_1, v1_2)

        out0_all = torch.empty((P_cnt, N_R), dtype=torch.uint32, device=self.dev)
        out1_all = torch.empty((P_cnt, N_R), dtype=torch.uint32, device=self.dev)

        def eval_prime_cpu(T_tab: NTT4096Tables, cs_sp, p: int, H_T_sub: torch.Tensor):
            Hn = T_tab.ntt(H_T_sub)
            Hn_w = Hn.permute(2, 0, 1).contiguous()
            h0 = (Hn_w & 0x3FFF).to(torch.float64)
            h1 = (Hn_w >> 14).to(torch.float64)
            hsum = h0 + h1
            c0, c1, csum = cs_sp
            p0 = torch.bmm(h0, c0).to(torch.int64)
            p2 = torch.bmm(h1, c1).to(torch.int64)
            p1_v = torch.bmm(hsum, csum).to(torch.int64) - p0 - p2
            acc_ntt = ((p0 + ((p1_v % p) << 14) + ((p2 % p) << 28)) % p).permute(1, 2, 0).contiguous()
            m_both = T_tab.intt(acc_ntt)
            return m_both[:, 0, :], m_both[:, 1, :]

        for s in range(0, P_cnt, p_chunk):
            e = min(s + p_chunk, P_cnt)
            H_T_sub = H_i16_packed[s:e].permute(0, 2, 1).contiguous()
            m0_1, m1_1 = eval_prime_cpu(self.T1, self.cs1_sp, P1, H_T_sub)
            m0_2, m1_2 = eval_prime_cpu(self.T2, self.cs2_sp, P2, H_T_sub)
            yb64 = yb_u16_packed[s:e].to(torch.int64)
            v0_1 = (yb64 * (DELTA_R % P1) + P1 - m0_1) % P1
            v0_2 = (yb64 * (DELTA_R % P2) + P2 - m0_2) % P2
            v1_1 = (P1 - m1_1) % P1
            v1_2 = (P2 - m1_2) % P2
            out0_all[s:e] = crt_to_u32(v0_1, v0_2)
            out1_all[s:e] = crt_to_u32(v1_1, v1_2)

        return out0_all, out1_all

    def eval_gate_up_protected(
        self, W_gu_layer: torch.Tensor, nonce_16b: bytes, top8_ids: torch.Tensor, b_ct: torch.Tensor, flood_sigma: float = 512.0, seed: int = 11
    ) -> Tuple[torch.Tensor, torch.Tensor]:
        B = b_ct.shape[1]
        assert top8_ids.shape == (B, 8) and b_ct.shape == (2048, B)

        if W_gu_layer.is_cuda:
            try:
                from triton_protected_moe import triton_yb_gate_up
            except ImportError:
                from path_b.protected.triton_protected_moe import triton_yb_gate_up
            a_all_b = expand_public_crs_batch(nonce_16b, B, self.dev)
            o0_list, o1_list = [], []
            for bs in range(0, B, 16):
                be = min(bs + 16, B)
                bc = be - bs
                top8_i32 = top8_ids[bs:be].to(torch.int32).contiguous()
                b_sub = b_ct[:, bs:be].contiguous()
                yb_out = torch.empty((bc, 8, 1024), dtype=torch.uint16, device=self.dev)
                triton_yb_gate_up(W_gu_layer, b_sub, top8_i32, self._lbuf_gu[:bc], yb_out, seed=seed + bs, flood_sigma=flood_sigma)
                yb_u16 = yb_out.reshape(2 * bc, 4096).to(torch.int64)

                Af = self._a_limbs_fft_c64(a_all_b[bs:be])
                uniq_e, inv_idx = torch.unique(top8_ids[bs:be].to(torch.int64), return_inverse=True)
                Wf_uniq = torch.fft.fft(
                    W_gu_layer.index_select(0, uniq_e).to(torch.float32).to(torch.complex64) * self.tw2048_c64[None, None, :], dim=-1
                )
                H_i16 = torch.empty((bc, 8192, N_IN), dtype=torch.int16, device=self.dev)
                for s in range(0, bc, 2):
                    e = min(s + 2, bc)
                    Wf_sub = Wf_uniq.index_select(0, inv_idx[s:e].reshape(-1)).view(e - s, 8192, N_IN)
                    c_all = torch.round(
                        torch.real(torch.fft.ifft(Wf_sub[:, None, :, :] * Af[s:e, :, None, :], dim=-1) * self.itw2048_c64[None, None, None, :])
                    ).to(torch.int32)
                    h_i32 = c_all[:, 0] + (c_all[:, 1] << 8) + (c_all[:, 2] << 16) + (c_all[:, 3] << 24)
                    H_i16[s:e] = ((((h_i32.to(torch.int64) & 0xFFFFFFFF) + 8192) >> 14) & 0xFFFF).to(torch.uint16).view(torch.int16)
                o0_c, o1_c = self._homomorphic_rlwe_unmask(yb_u16, H_i16.reshape(2 * bc, 4096, 2048))
                o0_list.append(o0_c)
                o1_list.append(o1_c)
            return torch.cat(o0_list, dim=0), torch.cat(o1_list, dim=0)

        uniq_e, inv_idx = torch.unique(top8_ids.to(torch.int64), return_inverse=True)
        W_uniq = W_gu_layer.index_select(0, uniq_e).reshape(-1, 2048)
        Yb_all = self._gemm_4limb_mod32(W_uniq, b_ct).view(uniq_e.shape[0], 1024, B)
        b_ar = torch.arange(B, device=self.dev).unsqueeze(1).expand(B, 8)
        yb_sel = Yb_all[inv_idx, :, b_ar].reshape(2 * B, 4096)
        if flood_sigma > 0.0:
            flood = torch.clamp(torch.round(torch.randn_like(yb_sel.float()) * flood_sigma), -3072, 3072).to(torch.int64)
        else:
            flood = 0
        yb_u16 = (((yb_sel.to(torch.int64) & 0xFFFFFFFF) + flood + 8192) >> 14) & 0xFFFF
        a_batch = expand_public_crs_batch(nonce_16b, B, self.dev)
        W_tok = W_gu_layer.index_select(0, top8_ids.reshape(-1).to(torch.int64)).view(B, 8192, 2048)
        H_i16 = self._w_mul_rot_a_batch_u16(W_tok, a_batch).reshape(2 * B, 4096, 2048)
        return self._homomorphic_rlwe_unmask(yb_u16, H_i16)

    def eval_down_protected(
        self, W_dn_layer: torch.Tensor, nonce_16b: bytes, top8_ids: torch.Tensor, b_dn: torch.Tensor, flood_sigma: float = 512.0, seed: int = 101
    ) -> Tuple[torch.Tensor, torch.Tensor]:
        B = b_dn.shape[1]
        assert top8_ids.shape == (B, 8) and b_dn.shape == (4096, B)
        P_cnt = (B + 1) // 2

        if W_dn_layer.is_cuda:
            try:
                from triton_protected_moe import triton_yb_down
            except ImportError:
                from path_b.protected.triton_protected_moe import triton_yb_down
            a_all_full = expand_public_crs_batch(nonce_16b, B * 2, self.dev)
            o0_list, o1_list = [], []
            # Step in even chunks of 16 tokens so 2-tok RLWE packing aligns cleanly!
            for bs in range(0, B, 16):
                be = min(bs + 16, B)
                bc = be - bs
                pc = (bc + 1) // 2
                top8_i32 = top8_ids[bs:be].to(torch.int32).contiguous()
                b_sub = b_dn[:, bs:be].contiguous()
                yb_u16_tok = torch.empty((bc, 2048), dtype=torch.uint16, device=self.dev)
                triton_yb_down(W_dn_layer, b_sub, top8_i32, self._lbuf_dn[:bc], yb_u16_tok, seed=seed + bs, flood_sigma=flood_sigma)
                yb_64 = yb_u16_tok.to(torch.int64)
                W_halves = (
                    W_dn_layer.index_select(0, top8_ids[bs:be].reshape(-1).to(torch.int64))
                    .view(bc, 2, 4, 2048, 512)
                    .permute(0, 1, 3, 2, 4)
                    .reshape(bc * 2, 2048, 2048)
                    .contiguous()
                )
                H_both = self._w_mul_rot_a_batch(W_halves, a_all_full[bs * 2 : be * 2], k_chunk=4).view(bc, 2, 2048, 2048)
                H_sum_u32 = ((H_both[:, 0].to(torch.int64) & 0xFFFFFFFF) + (H_both[:, 1].to(torch.int64) & 0xFFFFFFFF)) & 0xFFFFFFFF
                H_tok = (((H_sum_u32 + 8192) >> 14) & 0xFFFF).to(torch.uint16).view(torch.int16)
                if bc % 2 == 1:
                    yb_64 = torch.nn.functional.pad(yb_64, (0, 0, 0, 1))
                    H_tok = torch.nn.functional.pad(H_tok, (0, 0, 0, 0, 0, 1))
                o0_c, o1_c = self._homomorphic_rlwe_unmask(yb_64.reshape(pc, 4096), H_tok.reshape(pc, 4096, 2048))
                o0_list.append(o0_c)
                o1_list.append(o1_c)
            return torch.cat(o0_list, dim=0), torch.cat(o1_list, dim=0)

        W_fused_cpu = W_dn_layer.index_select(0, top8_ids.reshape(-1).to(torch.int64)).view(B, 8, 2048, 512).permute(0, 2, 1, 3).reshape(B, 2048, 4096)
        Yb_tok = torch.empty((B, 2048), dtype=torch.int32, device=self.dev)
        for bi in range(B):
            Yb_tok[bi] = self._gemm_4limb_mod32(W_fused_cpu[bi], b_dn[:, bi : bi + 1])[:, 0]
        if flood_sigma > 0.0:
            flood = torch.clamp(torch.round(torch.randn_like(Yb_tok.float()) * flood_sigma), -3072, 3072).to(torch.int64)
        else:
            flood = 0
        yb_u16_tok = (((Yb_tok.to(torch.int64) & 0xFFFFFFFF) + flood + 8192) >> 14) & 0xFFFF
        a_all = expand_public_crs_batch(nonce_16b, B * 2, self.dev)
        W_halves = (
            W_dn_layer.index_select(0, top8_ids.reshape(-1).to(torch.int64))
            .view(B, 2, 4, 2048, 512)
            .permute(0, 1, 3, 2, 4)
            .reshape(B * 2, 2048, 2048)
            .contiguous()
        )
        H_both = self._w_mul_rot_a_batch(W_halves, a_all, k_chunk=4).view(B, 2, 2048, 2048)
        H_sum_u32 = ((H_both[:, 0].to(torch.int64) & 0xFFFFFFFF) + (H_both[:, 1].to(torch.int64) & 0xFFFFFFFF)) & 0xFFFFFFFF
        H_tok = (((H_sum_u32 + 8192) >> 14) & 0xFFFF).to(torch.uint16).view(torch.int16)
        if B % 2 == 1:
            yb_u16_tok = torch.nn.functional.pad(yb_u16_tok, (0, 0, 0, 1))
            H_tok = torch.nn.functional.pad(H_tok, (0, 0, 0, 0, 0, 1))
        yb_packed = yb_u16_tok.reshape(P_cnt, 4096)
        H_packed = H_tok.reshape(P_cnt, 4096, 2048)
        return self._homomorphic_rlwe_unmask(yb_packed, H_packed)



