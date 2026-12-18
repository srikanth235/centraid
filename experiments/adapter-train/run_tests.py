#!/usr/bin/env python3
"""Run every test module in an interpreter of its own; fail on a skip or a module that ran nothing.

    python3 experiments/adapter-train/run_tests.py

No GPU, no network, no paid call. The trainer's tests need torch, transformers, peft, safetensors, blake3 and zstandard (the CPU pins of
requirements-ci.txt).
"""
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main() -> int:
    bad = []
    for test in sorted(HERE.glob("test_*.py")):
        p = subprocess.run(
            [sys.executable, "-X", "warn_default_encoding", "-m", "unittest", test.stem, "-v"],
            cwd=HERE, capture_output=True, encoding="utf-8", check=False,
            env={**os.environ, "HF_HUB_OFFLINE": "1", "PYTHONDONTWRITEBYTECODE": "1"},
        )
        out = p.stdout + p.stderr
        ran = [ln for ln in out.splitlines() if ln.startswith("Ran ")]
        encoding = [line for line in out.splitlines() if line.startswith(str(HERE) + os.sep) and ": EncodingWarning:" in line]
        ok = p.returncode == 0 and ran and "skipped" not in out.lower() and not ran[0].startswith("Ran 0 ")
        status = "ok" if ok and not encoding else "FAILED"
        print("%-22s %s  %s" % (test.name, status, ran[0] if ran else "no tests ran"))
        if status != "ok":
            bad.append(test.name)
            print("\n".join(encoding) if encoding else out[-3000:])
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
