"""The kernel's checks that need no GPU, no network and no weights: `python3 -I -m unittest test_kernel` here."""
import hashlib
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import kernel  # noqa: E402  (importing it runs nothing: main() is behind __main__)


class ManifestPin(unittest.TestCase):
    manifest = {"files": {"data/val.jsonl.zst": {"sessions": 3, "bytes": 10, "blake3": "ab12"}}}

    def test_the_pinned_hash_passes(self):
        self.assertIsNone(kernel.check_manifest_pin(self.manifest, "ab12"))

    def test_another_hash_is_named(self):
        self.assertIn("ab12", kernel.check_manifest_pin(self.manifest, "ff00"))

    def test_a_manifest_without_val_is_refused(self):
        self.assertIn("no data/val.jsonl.zst", kernel.check_manifest_pin({"files": {}}, "ab12"))


class PinnedFiles(unittest.TestCase):
    def test_a_file_that_is_not_the_pinned_one_stops_the_kernel(self):
        with tempfile.TemporaryDirectory() as tmp:
            inp = os.path.join(tmp, "in")
            os.mkdir(inp)
            (Path(inp) / "adapter.gguf").write_bytes(b"weights")
            dest = os.path.join(tmp, "adapter.gguf")
            good = hashlib.sha256(b"weights").hexdigest()
            kernel.fetch_checked({"input": "adapter.gguf", "sha256": good}, dest, inp)
            with self.assertRaises(SystemExit) as stop:
                kernel.fetch_checked({"input": "adapter.gguf", "sha256": "0" * 64}, dest, inp)
            self.assertIn("not the file the kit pins", str(stop.exception))


class EvaluatorTools(unittest.TestCase):
    def test_build_keeps_a_spaced_input_path_in_one_argument(self):
        with (tempfile.TemporaryDirectory(prefix="model input ") as inp,
              mock.patch.object(kernel, "BUILD", inp),
              mock.patch.object(kernel.shutil, "which", return_value="/bin/cargo"),
              mock.patch.object(subprocess, "run") as run):
            kernel.build_evaluator(inp)
            run.assert_any_call(["tar", "-xzf", os.path.join(inp, "src.tar.gz"), "-C", inp], check=True)
            self.assertEqual(run.call_args.args[0][:2], ["cargo", "build"])
            self.assertTrue(run.call_args.kwargs["check"])

    def test_an_unverified_installer_never_runs(self):
        def download(_url: str, dest: Path) -> None:
            dest.write_bytes(b"wrong installer")

        with (tempfile.TemporaryDirectory() as inp,
              mock.patch.object(kernel, "BUILD", inp),
              mock.patch.object(kernel.shutil, "which", return_value=None),
              mock.patch.object(kernel, "fetch", side_effect=download),
              mock.patch.object(subprocess, "run") as run):
            with self.assertRaisesRegex(SystemExit, "sha256"):
                kernel.build_evaluator(inp)
            run.assert_called_once_with(["tar", "-xzf", os.path.join(inp, "src.tar.gz"), "-C", inp], check=True)

    def test_a_failed_gpu_probe_stops_before_scoring(self):
        with mock.patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "nvidia-smi")) as run:
            with self.assertRaises(subprocess.CalledProcessError):
                kernel.gpu_count()
            self.assertTrue(run.call_args.kwargs["check"])

    def test_the_gpu_count_ignores_diagnostics_and_requires_a_device(self):
        with mock.patch.object(subprocess, "run") as run:
            run.return_value.stdout = "GPU 0: test\n  MIG device\nGPU 1: test\n"
            self.assertEqual(kernel.gpu_count(), 2)
            run.return_value.stdout = "No devices were found\n"
            with self.assertRaises(SystemExit):
                kernel.gpu_count()


if __name__ == "__main__":
    unittest.main()
