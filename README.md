# Measuring Outer-RLWE Expert Offload for a 35B Mixture-of-Experts Model

Artifact repository for **Measuring Outer-RLWE Expert Offload for a 35B Mixture-of-Experts Model** (`Qwen/Qwen3.5-35B-A3B-FP8` + `Qwen/Qwen3.5-0.8B` speculative drafter).

## Key Results Summary (`K=7, B=8`, Explicit Commit Provenance)

| Deployment & Trust Boundary | Revision | Protocol Configuration | Mean / Peak Decode | Post-Setup TTFT | Throughput Cost | Source Artifact / Log |
| :--- | :---: | :--- | :---: | :---: | :---: | :--- |
| **Model A: Separate VMs** (`NVIDIA A10G` ↔ `NVIDIA H100`, 14.87 ms TCP RTT) | **`25b7117`** (Revised) | Matched Optimized Plaintext INT8 Split | **2.91 / 3.82 tok/s** | **1.59–1.83 s** | 1.00× (Baseline) | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`separate_vm_a10g_h100_csprng_v2.log`](logs/separate_vm_a10g_h100_csprng_v2.log) |
| **Model A: Separate VMs** (`NVIDIA A10G` ↔ `NVIDIA H100`, 14.87 ms TCP RTT) | **`25b7117`** (Revised) | **Protected Outer-RLWE Split** (OS CSPRNG + RFC 8439 ChaCha20 + sorted `top8`) | **0.92 / 1.23 tok/s** | **9.65–23.82 s** | **3.16× slower** | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`separate_vm_a10g_h100_csprng_v2.log`](logs/separate_vm_a10g_h100_csprng_v2.log) |
| **Model B: Colocated 2-PID** (Same `H100`, 0.054 ms loopback TCP) | `2184f63` (Pre-rev.) | Matched Plaintext / Protected Outer-RLWE (48 tok) | 26.84 / **1.88 tok/s** mean (34.77 / **2.56** peak) | — | **14.28× slower** (pure compute) | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`colocated_2pid_speed_completed.log`](logs/colocated_2pid_speed_completed.log) |
| **Model B: Sustained 128-Token Run** (3,200 online nonces, 0 static pool) | `2184f63` (Pre-rev.) | Matched Plaintext / Protected Outer-RLWE | 21.82 / **1.39 tok/s** | — | 15.70× slower | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`colocated_2pid_speed_completed.log`](logs/colocated_2pid_speed_completed.log) |

- **Cryptographic Parameters**: Zero model-dependent client hints with a one-time **64.00 MiB** outer-RLWE evaluation-key upload (8.25 s over 14.87 ms TCP; $N_R=4096, \log_2 Q=53.97$; **250.2c / 227.1q Core-SVP bits**) protecting a sparse-ternary inner Module-LWE secret ($N=2048, h=128, q=2^{32}, \sigma=6.4$; **193.6c / 172.0q bits**). Both client secrets, session `seed_c1`, and all LWE/RLWE/smudging noise are sampled from the OS CSPRNG (`secrets.SystemRandom` / `os.urandom`), and all CRS polynomials are expanded via **BLAKE2s-256 + RFC 8439 ChaCha20** (verified bit-exact against RFC 8439 §2.3.2 on GPU at startup).
- **Greedy Output Agreement**:
  - **Revised OS-CSPRNG + ChaCha20 separate-VM run (`25b7117`)**: **2 of 3** 48-token protected outputs (`python_factorial`, `math_change`) match the revised plaintext INT8 split character-for-character.
  - **Pre-revision 10-prompt greedy parity audit (`2184f63`)**: Directly auditable agreement without heuristic substring graders: Protected RLWE exactly matches stock FP8 on **5/10** full responses (**265/309 matching tokens, 85.8%**) and **7/10** 24-token prefixes (**181/193 matching tokens, 93.8%**), and matches the matched INT8 split on **8/10** full responses ([`protected_parity10_final.json`](artifacts/protected_parity10_final.json)).
- **Threat-Model Scope**: Protocol messages disclose the canonical ascending-sorted unordered 8-expert subset across all prefill tokens and all speculative decode candidates (including rejected drafts), and omit the rejection index $j \le K$; timing side channels from variable client-side replay work between passes are explicitly out of scope and unmeasured.

## Repository Structure

```text
├── paper/
│   ├── main.pdf                               # Compiled manuscript
│   ├── main.tex                               # LaTeX source
│   └── references.bib                         # BibTeX references
├── artifacts/
│   ├── single_pass_buffer_trace.json          # Table 1: Byte-level single-pass buffer trace (B=8)
│   ├── protected_stage1_results.json          # Table 3: 40-layer H100 kernel breakdown & Proposition 1 audits
│   ├── flagship_protected_e2e_results.json    # Table 4: Separate-VM (25b7117) + Colocated 2-PID & Sustained-128 (2184f63)
│   └── protected_parity10_final.json          # Table 5: 3-way 10-prompt greedy parity audit (2184f63)
├── logs/
│   ├── stage1_protected_v2.log                # Raw H100 Stage-1 kernel & bit-exactness verification log
│   ├── separate_vm_a10g_h100_csprng_v2.log    # Raw A10G <-> H100 separate-VM TCP log (25b7117: OS CSPRNG + ChaCha20 + sorted top8)
│   ├── separate_vm_l4_h100_completed.log      # Earlier L4 <-> H100 separate-VM TCP log (2184f63)
│   ├── colocated_2pid_speed_completed.log     # Raw colocated 2-PID & sustained 128-token log (2184f63)
│   └── parity10_parallel.log                  # Raw 3-way 10-prompt parity run log (2184f63)
└── src/
    ├── protected/
    │   ├── true_hintless_rlwe.py              # OS-CSPRNG ProtectedClientCrypto, RFC 8439 ChaCha20 Triton GPU expander & BlindOuterRLWEServer
    │   ├── triton_protected_moe.py            # Hopper INT8 Tensor-Core 4-limb Y_b & matched 1-limb plaintext GEMMs
    │   ├── triton_ntt_rlwe.py                 # Fused Triton INT8 Tensor-Core 4-step NTT + RLWE MAC (423.25 ms / 40L, 18.5x vs PyTorch int64)
    │   ├── modal_h100_protected_stage1.py     # Reproduces Table 1 & Table 3 + Proposition 1 adversarial checks
    │   ├── modal_flagship_protected_e2e.py    # Reproduces Model A separate-VM A10G <-> H100 CSPRNG benchmark
    │   ├── modal_colocated_and_parity10.py    # Reproduces Model B colocated 2-PID & sustained 128-token run
    │   └── modal_parity10_only.py             # Reproduces Table 5 3-way 10-prompt parity audit (no stale hardcoded flagship overwrite)
    ├── client/
    │   ├── fast_qwen35_engine.py              # CUDA-graphed 2.45B client backbone + 0.8B drafter (9.18 GiB VRAM)
    │   └── triton_causal_conv1d.py            # 0.83 ms Triton causal_conv1d kernel for Gated DeltaNet
    └── security/
        ├── security_estimator_pathb.py        # Table 2: Bai-Galbraith primal uSVP & Albrecht hybrid estimator
        └── security_audit_pathb.json          # Saved Core-SVP security audit output
```
