# Private Speculative Split Inference for a 35B Mixture-of-Experts Model via Hintless Outer-RLWE Unmasking

Artifact repository for **Private Speculative Split Inference for a 35B Mixture-of-Experts Model via Hintless Outer-RLWE Unmasking** (`Qwen/Qwen3.5-35B-A3B-FP8` + `Qwen/Qwen3.5-0.8B` speculative drafter).

## Key Results Summary (`K=7, B=8`, Online Fresh-Nonce CRS, 0 Server Secrets)

| Deployment & Trust Boundary | Protocol Configuration | Mean Decode | Peak Decode | Privacy Cost vs. Matched Plaintext | Source Artifact / Log |
| :--- | :--- | :---: | :---: | :---: | :--- |
| **Model A: Separate Cloud VMs** (`NVIDIA L4` Client ↔ `NVIDIA H100` Blind Server, 13.93 ms median TCP RTT) | Matched Optimized Plaintext INT8 Split | **2.87 tok/s** | 3.88 tok/s | 1.00× (Baseline) | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`separate_vm_l4_h100_completed.log`](logs/separate_vm_l4_h100_completed.log) |
| **Model A: Separate Cloud VMs** (`NVIDIA L4` ↔ `NVIDIA H100`, 13.93 ms TCP RTT) | **Protected Zero-Hint Outer-RLWE Split** | **1.02 tok/s** | **1.37 tok/s** | **2.81× slower** | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`separate_vm_l4_h100_completed.log`](logs/separate_vm_l4_h100_completed.log) |
| **Model B: Colocated 2-PID** (Same `H100`, 0.054 ms loopback TCP) | Matched Optimized Plaintext INT8 Split (48 tok) | **26.84 tok/s** | 34.77 tok/s | 1.00× (Baseline) | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`colocated_2pid_speed_completed.log`](logs/colocated_2pid_speed_completed.log) |
| **Model B: Colocated 2-PID** (Same `H100`, 0.054 ms loopback TCP) | **Protected Zero-Hint Outer-RLWE Split (48 tok)** | **1.88 tok/s** | **2.56 tok/s** | **14.28× slower** (pure compute) | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`colocated_2pid_speed_completed.log`](logs/colocated_2pid_speed_completed.log) |
| **Model B: Sustained 128-Token Run** (3,200 online nonces, 0 static mask pool) | Matched Plaintext / **Protected Outer-RLWE** | 21.82 / **1.39 tok/s** | — | 15.70× slower | [`flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json) · [`colocated_2pid_speed_completed.log`](logs/colocated_2pid_speed_completed.log) |

- **Cryptographic Parameters**: Zero model-dependent client hints with a one-time **64.00 MiB** outer-RLWE evaluation-key upload ($N_R=4096, \log_2 Q=53.97$; **250.2c / 227.1q Core-SVP bits**) protecting a sparse-ternary inner Module-LWE secret ($N=2048, h=128, q=2^{32}, \sigma=6.4$; **193.6c / 172.0q bits**).
- **10-Prompt Parity Audit (exact `K=7, B=8` speed configuration)**: Protected RLWE matches stock FP8 on **7/10** 24-token prefixes (**181/193 matching tokens, 93.8%**) and matches the matched INT8 split on **8/10** full responses ([`protected_parity10_final.json`](artifacts/protected_parity10_final.json)).

## Repository Structure

```text
├── paper/
│   ├── main.pdf                               # Compiled 7-page camera-ready manuscript
│   ├── main.tex                               # LaTeX source
│   └── references.bib                         # BibTeX references
├── artifacts/
│   ├── single_pass_buffer_trace.json          # Table 1: Byte-level single-pass buffer trace (B=8)
│   ├── protected_stage1_results.json          # Table 3: 40-layer H100 kernel breakdown & Proposition 1 audits
│   ├── flagship_protected_e2e_results.json    # Table 4: Separate-VM (L4 <-> H100), Colocated 2-PID, Sustained-128
│   └── protected_parity10_final.json          # Table 5: 3-way 10-prompt greedy parity audit
├── logs/
│   ├── stage1_protected_v2.log                # Raw H100 Stage-1 kernel & bit-exactness verification log
│   ├── separate_vm_l4_h100_completed.log      # Raw L4 <-> H100 separate-VM TCP benchmark log (with boot IDs)
│   ├── colocated_2pid_speed_completed.log     # Raw colocated 2-PID & sustained 128-token log
│   └── parity10_parallel.log                  # Raw 3-way 10-prompt parity run log
└── src/
    ├── protected/
    │   ├── true_hintless_rlwe.py              # ProtectedClientCrypto & BlindOuterRLWEServer (0 secret attrs)
    │   ├── triton_protected_moe.py            # Hopper INT8 Tensor-Core 4-limb Y_b & matched 1-limb plaintext GEMMs
    │   ├── triton_ntt_rlwe.py                 # Fused Triton INT8 Tensor-Core 4-step NTT + RLWE MAC (423.25 ms / 40L)
    │   ├── modal_h100_protected_stage1.py     # Reproduces Table 1 & Table 3 + Proposition 1 adversarial checks
    │   ├── modal_flagship_protected_e2e.py    # Reproduces Model A separate-VM L4 <-> H100 benchmark
    │   ├── modal_colocated_and_parity10.py    # Reproduces Model B colocated 2-PID & sustained 128-token run
    │   └── modal_parity10_only.py             # Reproduces Table 5 3-way 10-prompt parity audit
    ├── client/
    │   ├── fast_qwen35_engine.py              # CUDA-graphed 2.45B client backbone + 0.8B drafter (9.18 GiB VRAM)
    │   └── triton_causal_conv1d.py            # 0.83 ms Triton causal_conv1d kernel for Gated DeltaNet
    └── security/
        ├── security_estimator_pathb.py        # Table 2: Bai-Galbraith primal uSVP & Albrecht hybrid estimator
        └── security_audit_pathb.json          # Saved Core-SVP security audit output
```

## Mapping Manuscript Claims to Artifacts

- **Table 1 (Single-Pass Buffer Trace)**: [`artifacts/single_pass_buffer_trace.json`](artifacts/single_pass_buffer_trace.json) generated by [`src/protected/modal_h100_protected_stage1.py`](src/protected/modal_h100_protected_stage1.py).
- **Table 2 (Concrete Post-Quantum Security)**: [`src/security/security_audit_pathb.json`](src/security/security_audit_pathb.json) generated by [`src/security/security_estimator_pathb.py`](src/security/security_estimator_pathb.py).
- **Table 3 & Proposition 1 Audits**: [`artifacts/protected_stage1_results.json`](artifacts/protected_stage1_results.json) & [`logs/stage1_protected_v2.log`](logs/stage1_protected_v2.log) (`max_diff == 0` vs. CPU `int64` reference; `x=0` output `3.50e-6`; adversarial `x = W_{0,0}` `max |int16| = 29,604 <= 32,767`, `cos = 0.999988`).
- **Table 4 (Separate-VM & Colocated E2E Throughput)**: [`artifacts/flagship_protected_e2e_results.json`](artifacts/flagship_protected_e2e_results.json), [`logs/separate_vm_l4_h100_completed.log`](logs/separate_vm_l4_h100_completed.log) (distinct kernel boot IDs `29a7ab67...` on L4 and `215f6394...` on H100), and [`logs/colocated_2pid_speed_completed.log`](logs/colocated_2pid_speed_completed.log).
- **Table 5 (10-Prompt Parity & Explicit Substring Checks)**: [`artifacts/protected_parity10_final.json`](artifacts/protected_parity10_final.json) & [`logs/parity10_parallel.log`](logs/parity10_parallel.log).
