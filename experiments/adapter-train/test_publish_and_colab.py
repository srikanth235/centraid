"""Tests for scripts/publish_dataset.py and launchers/colab.py (100% offline)."""
from __future__ import annotations

import importlib.util
import io
import json
import os
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
PUBLISH_PATH = REPO_ROOT / "scripts" / "publish_dataset.py"

_spec = importlib.util.spec_from_file_location("publish_dataset", PUBLISH_PATH)
assert _spec and _spec.loader
publish_dataset = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(publish_dataset)

from launchers import colab  # noqa: E402


def _make_dummy_dataset(root: Path) -> None:
    (root / "images").mkdir(parents=True, exist_ok=True)
    for split in ("train", "val", "test"):
        (root / f"{split}.jsonl").write_text(
            json.dumps({"id": f"{split}_S1_0001", "split": split}) + "\n",
            encoding="utf-8",
        )
        (root / f"{split}.inputs.jsonl").write_text(
            json.dumps({"id": f"{split}_S1_0001", "prompt": "p", "grammar": "root ::= \"chat()\""})
            + "\n",
            encoding="utf-8",
        )
        (root / "images" / f"{split}_S10_0001.png").write_bytes(b"\x89PNG\r\n\x1a\n")

    sha_map = {}
    for name in (
        "train.jsonl",
        "val.jsonl",
        "test.jsonl",
        "train.inputs.jsonl",
        "val.inputs.jsonl",
        "test.inputs.jsonl",
    ):
        sha_map[name] = publish_dataset.sha256_file(root / name)

    manifest = {
        "version": "v0.1-test",
        "protocol_hash": "a" * 64,
        "catalog_hash": "b" * 64,
        "split_counts": {"train": 1, "val": 1, "test": 1},
        "file_sha256": sha_map,
    }
    (root / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")


class FakeRef:
    def __init__(self, name: str):
        self.name = name


class FakeRefs:
    def __init__(self, tags: list[str]):
        self.tags = [FakeRef(t) for t in tags]


class FakeHfApi:
    def __init__(self, existing_tags: dict[str, list[str]] | None = None):
        self.existing_tags = existing_tags or {}
        self.uploads: list[tuple[str, str]] = []
        self.created_tags: list[tuple[str, str]] = []

    def list_repo_refs(self, repo_id: str, repo_type: str = "dataset"):
        return FakeRefs(self.existing_tags.get(repo_id, []))

    def upload_folder(self, folder_path: str, repo_id: str, repo_type: str, commit_message: str):
        self.uploads.append((repo_id, commit_message))

    def create_tag(self, repo_id: str, tag: str, repo_type: str):
        self.created_tags.append((repo_id, tag))


class PublishDatasetTests(unittest.TestCase):
    def test_dry_run_isolates_splits_and_excludes_test_from_data_repo(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_dummy_dataset(root)
            plan = publish_dataset.build_publish_plan(root, "v0.1")

            data_files = [f["local"] for f in plan["repos"]["data"]["files"]]
            heldout_files = [f["local"] for f in plan["repos"]["heldout"]["files"]]

            self.assertIn("train.jsonl", data_files)
            self.assertIn("val.jsonl", data_files)
            self.assertIn("images/train_S10_0001.png", data_files)
            self.assertIn("images/val_S10_0001.png", data_files)
            for item in data_files:
                self.assertNotIn("test", item)

            self.assertIn("test.jsonl", heldout_files)
            self.assertIn("images/test_S10_0001.png", heldout_files)
            self.assertNotIn("train.jsonl", heldout_files)
            self.assertNotIn("val.jsonl", heldout_files)

            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = publish_dataset.main(["--in", str(root), "--tag", "v0.1", "--dry-run"])
            self.assertEqual(rc, 0)
            payload = json.loads(buf.getvalue())
            self.assertTrue(payload["dry_run"])
            self.assertEqual(
                payload["repos"]["data"]["ref"],
                "hf://datasets/srikanth235/centraid-assist-data@v0.1",
            )
            self.assertEqual(
                payload["repos"]["heldout"]["ref"],
                "hf://datasets/srikanth235/centraid-assist-heldout@v0.1",
            )

    def test_refuses_moving_branch_and_existing_immutable_tag(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_dummy_dataset(root)
            with self.assertRaises(publish_dataset.PublishError):
                publish_dataset.build_publish_plan(root, "main")

            plan = publish_dataset.build_publish_plan(root, "v0.1")
            fake_api = FakeHfApi(
                existing_tags={"srikanth235/centraid-assist-data": ["v0.1"]}
            )
            with self.assertRaises(publish_dataset.PublishError) as ctx:
                publish_dataset.publish_to_hf(root, plan, api=fake_api)
            self.assertIn("immutable tag", str(ctx.exception))
            self.assertEqual(fake_api.uploads, [])

    def test_never_leaks_hf_token_in_dry_run_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_dummy_dataset(root)
            old = os.environ.get("HF_TOKEN")
            os.environ["HF_TOKEN"] = "hf_secret_sentinel_value_999"
            try:
                buf = io.StringIO()
                with redirect_stdout(buf):
                    rc = publish_dataset.main(["--in", str(root), "--tag", "v0.2", "--dry-run"])
                self.assertEqual(rc, 0)
                self.assertNotIn("hf_secret_sentinel_value_999", buf.getvalue())
            finally:
                if old is None:
                    os.environ.pop("HF_TOKEN", None)
                else:
                    os.environ["HF_TOKEN"] = old


class ColabLauncherTests(unittest.TestCase):
    def _write_job(self, path: Path) -> None:
        job = {
            "name": "assist-v0-colab",
            "base": {
                "model": "Qwen/Qwen3.5-0.8B",
                "revision": "a" * 40,
                "weights": "q4_0_dequantised",
                "gguf": "/content/Qwen3.5-0.8B-Q4_0.gguf",
            },
            "lora": {"rank": 16, "alpha": 32},
            "data": {"hf": "hf://datasets/srikanth235/centraid-assist-data@v0.1"},
            "checkpoints": "/content/run/checkpoints",
            "outputs": "/content/run/outputs",
            "train": {"seed": 42, "lr": 2e-4, "bs": 8, "steps": 200, "checkpoint_every": 50},
        }
        path.write_text(json.dumps(job, indent=2), encoding="utf-8")

    def test_colab_dry_run_and_script_generation(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cfg_path = root / "job.json"
            out_dir = root / "colab_out"
            self._write_job(cfg_path)

            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = colab.main(["--config", str(cfg_path), "--out", str(out_dir), "--dry-run"])
            self.assertEqual(rc, 0)
            self.assertFalse(out_dir.exists())
            plan = json.loads(buf.getvalue())
            self.assertTrue(plan["dry_run"])
            self.assertEqual(plan["base"]["weights"], "q4_0_dequantised")
            self.assertTrue(plan["lora"]["vision_frozen"])
            self.assertIn("flash-linear-attention", plan["script"])
            self.assertIn("causal-conv1d", plan["script"])
            self.assertIn("adapter_train.export", plan["script"])
            self.assertEqual(len(plan["llama_cpp_commit"]), 40)

            buf2 = io.StringIO()
            with redirect_stdout(buf2):
                rc2 = colab.main(["--config", str(cfg_path), "--out", str(out_dir)])
            self.assertEqual(rc2, 0)
            self.assertTrue((out_dir / "colab_plan.json").is_file())
            self.assertTrue((out_dir / "run_colab.sh").is_file())

    def test_colab_rejects_vision_lora_targets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cfg_path = root / "bad_job.json"
            bad = {
                "name": "bad-vision",
                "base": {
                    "model": "Qwen/Qwen3.5-0.8B",
                    "revision": "a" * 40,
                    "weights": "hf",
                },
                "lora": {"rank": 16, "alpha": 32, "targets": ["visual"]},
                "data": {"hf": "hf://datasets/srikanth235/centraid-assist-data@v0.1"},
                "checkpoints": "/content/run/checkpoints",
                "outputs": "/content/run/outputs",
            }
            cfg_path.write_text(json.dumps(bad), encoding="utf-8")
            rc = colab.main(["--config", str(cfg_path), "--out", str(root / "out"), "--dry-run"])
            self.assertEqual(rc, 1)


if __name__ == "__main__":
    unittest.main()
