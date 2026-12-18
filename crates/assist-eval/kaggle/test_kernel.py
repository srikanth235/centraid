"""The private evaluation kit with synthetic assets and no GPU, network or model."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import kernel  # noqa: E402


class Evaluation(unittest.TestCase):
    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory(prefix="evaluation input ")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.inp = self.root / "kit"
        self.work = self.root / "work"
        self.out = self.root / "out"
        self.work.mkdir()
        self.out.mkdir()
        self.pins = {kernel.GOLD: "a" * 64, kernel.INPUTS: "b" * 64}

    def bundle(self, *options: str) -> None:
        git = self.root / "git"
        git.write_text("""#!/bin/sh
case "$1" in
  rev-parse) echo "$PWD" ;;
  -C) test "$3" = diff ;;
  archive) printf source > "$4" ;;
  *) exit 1 ;;
esac
""", encoding="utf-8")
        git.chmod(0o700)
        subprocess.run(
            ["bash", HERE / "make_bundle.sh", self.inp, "owner", "--tag", "v1",
             "--inputs-blake3", self.pins[kernel.INPUTS], "--val-blake3", self.pins[kernel.GOLD], *options],
            cwd=self.root, env={**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}"},
            check=True, stdout=subprocess.DEVNULL,
        )

    def evaluate(self) -> None:
        def build(archive: Path, dest: Path) -> Path:
            self.assertEqual(archive, self.inp / "src.tar.gz")
            manifest = dest / "crates/assist/model.json"
            manifest.parent.mkdir(parents=True)
            current = {name: {"url": name, "sha256": hashlib.sha256(name.encode()).hexdigest()}
                       for name in ("base", "mmproj")}
            manifest.write_text(json.dumps({"current": current}), encoding="utf-8")
            script = dest / "assist-eval"
            script.write_text("""#!/usr/bin/env python3
from pathlib import Path
import sys
command = sys.argv[1]
args = dict(zip(sys.argv[2::2], map(Path, sys.argv[3::2]), strict=True))
if command == "predict":
    assert set(args) - {"--adapter"} == {"--inputs", "--model", "--mmproj", "--out"}
    assert args["--inputs"].read_bytes() == b"val.inputs.jsonl.zst"
    assert not (args["--inputs"].parent / "val.jsonl.zst").exists()
    assert args["--mmproj"].read_bytes() == b"mmproj"
    args["--out"].write_bytes(args.get("--adapter", args["--model"]).read_bytes())
elif command == "score":
    assert set(args) == {"--pred", "--gold", "--out"}
    assert args["--gold"].read_bytes() == b"val.jsonl.zst"
    args["--out"].write_bytes(args["--pred"].read_bytes())
else:
    sys.exit(1)
""", encoding="utf-8")
            script.chmod(0o700)
            return script

        def fetch(url: str, dest: Path, token: str | None = None) -> None:
            if url in ("base", "mmproj"):
                self.assertIsNone(token)
                dest.write_bytes(url.encode())
                return
            self.assertEqual(token, "fixture")
            self.assertEqual(url, f"{kernel.DATASET}/v1/{dest.name}")
            if dest.name == "manifest.json":
                dest.write_text(json.dumps({"file_blake3": self.pins}), encoding="utf-8")
            else:
                dest.write_bytes(dest.name.encode())

        def unpack(source: Path, digest: str) -> Path:
            self.assertEqual(digest, self.pins[source.name])
            return source

        with (mock.patch.object(kernel, "build_evaluator", build), mock.patch.object(kernel, "fetch", fetch),
              mock.patch.object(kernel, "hf_token", return_value="fixture"),
              mock.patch.object(kernel, "unpack_checked", unpack)):
            kernel.evaluate(self.inp, self.work, self.out)

    def test_blind_prediction_and_private_scoring(self) -> None:
        self.bundle()
        self.evaluate()
        self.assertEqual((self.out / "report.json").read_bytes(), b"base")
        self.assertEqual(sorted(p.name for p in self.out.iterdir()), ["kit.json", "report.json"])

    def test_adapter_with_a_spaced_path(self) -> None:
        weights = self.root / "-candidate adapter.gguf"
        weights.write_bytes(b"adapter")
        self.bundle("--adapter", str(weights))
        self.evaluate()
        self.assertEqual((self.out / "report.json").read_bytes(), b"adapter")

    def test_a_changed_archive_is_refused_before_building(self) -> None:
        self.bundle()
        (self.inp / "src.tar.gz").write_bytes(b"unexpected")
        with mock.patch.object(kernel, "build_evaluator") as build, self.assertRaisesRegex(SystemExit, "SHA-256"):
            kernel.evaluate(self.inp, self.work, self.out)
        build.assert_not_called()

    def test_a_tampered_adapter_stops_prediction(self) -> None:
        self.bundle("--adapter", str(HERE / "kernel-metadata.json"))
        (self.inp / "adapter.gguf").write_bytes(b"wrong")
        with self.assertRaisesRegex(SystemExit, "SHA-256"):
            self.evaluate()

    def test_a_changed_manifest_stops_before_fetching_the_split(self) -> None:
        self.bundle()
        self.pins[kernel.GOLD] = "0" * 64
        with self.assertRaisesRegex(SystemExit, "val.jsonl.zst"):
            self.evaluate()
        self.assertFalse((self.work / kernel.INPUTS).exists())

    def test_an_unverified_installer_never_runs(self) -> None:
        def download(_url: str, dest: Path) -> None:
            dest.write_bytes(b"wrong installer")

        archive = self.root / "src.tar.gz"
        with (mock.patch.object(kernel.shutil, "which", return_value=None),
              mock.patch.object(kernel, "fetch", download), mock.patch.object(subprocess, "run") as run):
            with self.assertRaisesRegex(SystemExit, "SHA-256"):
                kernel.build_evaluator(archive, self.work)
            run.assert_called_once_with(["tar", "-xzf", archive, "-C", self.work], check=True)

    def test_a_failed_gpu_probe_stops_before_scoring(self) -> None:
        with mock.patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "nvidia-smi")) as run:
            with self.assertRaises(subprocess.CalledProcessError):
                kernel.require_gpu()
            self.assertTrue(run.call_args.kwargs["check"])

    def test_the_probe_requires_a_device(self) -> None:
        with mock.patch.object(subprocess, "run") as run:
            run.return_value.stdout = "GPU 0: test\n  MIG device\nGPU 1: test\n"
            kernel.require_gpu()
            run.return_value.stdout = "No devices were found\n"
            with self.assertRaises(SystemExit):
                kernel.require_gpu()


if __name__ == "__main__":
    unittest.main()
