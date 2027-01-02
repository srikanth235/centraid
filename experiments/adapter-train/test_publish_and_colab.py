"""Tests for scripts/publish_dataset.py and launchers/colab.py (100% offline)."""
from __future__ import annotations

import importlib.util
import io
import json
import os
import tempfile
import types
import unittest
from contextlib import redirect_stdout
from pathlib import Path

from adapter_train import config
from launchers import colab
import test_hf

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
PUBLISH_PATH = REPO_ROOT / "scripts" / "publish_dataset.py"

_spec = importlib.util.spec_from_file_location("publish_dataset", PUBLISH_PATH)
assert _spec and _spec.loader
publish_dataset = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(publish_dataset)


def _make_dummy_dataset(root: Path) -> None:
    for repo in ("train", "heldout"):
        folder = root / f"{repo}-repo"
        folder.mkdir()
        test_hf.write_manifest(folder, repo)


class FakeHfApi:
    def __init__(self, existing_tags: dict[str, list[str]] | None = None):
        self.existing_tags = existing_tags or {}
        self.created_repos: list[tuple[str, bool]] = []
        self.uploads = []
        self.created_tags = []
        self.private = True

    def create_repo(
        self, repo_id: str, repo_type: str = "dataset", private: bool = True, exist_ok: bool = True
    ):
        self.created_repos.append((repo_id, private))

    def dataset_info(self, repo_id):
        return types.SimpleNamespace(private=self.private, id=repo_id)

    def list_repo_refs(self, repo_id: str, repo_type: str = "dataset"):
        tags = [types.SimpleNamespace(name=name) for name in self.existing_tags.get(repo_id, [])]
        return types.SimpleNamespace(tags=tags, branches=[])

    def upload_folder(self, folder_path, repo_id, repo_type, commit_message, allow_patterns):
        self.uploads.append((repo_id, sorted(p.name for p in folder_path.iterdir()), allow_patterns))
        return types.SimpleNamespace(oid=str(len(self.uploads)) * 40)

    def create_tag(self, repo_id, tag, repo_type, revision):
        self.created_tags.append((repo_id, tag, revision))


class PublishDatasetTests(unittest.TestCase):
    def test_dry_run_isolates_splits_and_excludes_test_from_data_repo(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_dummy_dataset(root)
            plan = publish_dataset.build_publish_plan(root, "v0")

            data_files = plan["repos"]["data"]["files"]
            heldout_files = plan["repos"]["heldout"]["files"]

            self.assertEqual(
                data_files,
                ["manifest.json", "train.jsonl.zst", "val.inputs.jsonl.zst", "val.jsonl.zst"],
            )
            self.assertEqual(
                heldout_files,
                ["manifest.json", "test.inputs.jsonl.zst", "test.jsonl.zst"],
            )

            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = publish_dataset.main(["--in", str(root), "--tag", "v0", "--dry-run"])
            self.assertEqual(rc, 0)
            payload = json.loads(buf.getvalue())
            self.assertTrue(payload["dry_run"])
            self.assertEqual(
                payload["repos"]["data"]["ref"],
                "hf://datasets/srikanth235/centraid-assist-data@v0",
            )
            self.assertEqual(
                payload["repos"]["heldout"]["ref"],
                "hf://datasets/srikanth235/centraid-assist-heldout@v0",
            )

    def test_refuses_moving_branch_and_existing_immutable_tag(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_dummy_dataset(root)
            with self.assertRaises(publish_dataset.PublishError):
                publish_dataset.build_publish_plan(root, "main")

            plan = publish_dataset.build_publish_plan(root, "v0")
            fake_api = FakeHfApi(
                existing_tags={"srikanth235/centraid-assist-data": ["v0"]}
            )
            with self.assertRaises(publish_dataset.PublishError) as ctx:
                publish_dataset.publish_to_hf(plan, api=fake_api)
            self.assertIn("immutable tag", str(ctx.exception))
            self.assertEqual(fake_api.uploads, [])

    def test_publish_checks_destinations_and_tags_exact_snapshots(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_dummy_dataset(root)
            with self.assertRaisesRegex(publish_dataset.PublishError, "distinct"):
                publish_dataset.build_publish_plan(root, "v0", "org/data", "ORG/data")
            plan = publish_dataset.build_publish_plan(root, "v0")
            api = FakeHfApi()
            api.private = False
            with self.assertRaisesRegex(publish_dataset.PublishError, "private"):
                publish_dataset.publish_to_hf(plan, api)
            self.assertEqual(api.uploads, [])
            api.private = True
            (root / "train-repo" / "notes.txt").write_bytes(b"extra")
            with self.assertRaisesRegex(publish_dataset.PublishError, "exactly"):
                publish_dataset.build_publish_plan(root, "v0")
            publish_dataset.publish_to_hf(plan, api)
            self.assertEqual(len(api.uploads), 2)
            for index, (repo_id, files, allowed) in enumerate(api.uploads):
                self.assertEqual(files, allowed)
                self.assertNotIn("notes.txt", files)
                self.assertEqual(api.created_tags[index], (repo_id, "v0", str(index + 1) * 40))

    def test_refuses_symlinks_missing_digests_and_changed_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_dummy_dataset(root)
            plan = publish_dataset.build_publish_plan(root, "v0")
            path = root / "heldout-repo" / "test.jsonl.zst"
            path.write_bytes(b"changed after planning")
            api = FakeHfApi()
            with self.assertRaisesRegex(publish_dataset.PublishError, "BLAKE3 mismatch"):
                publish_dataset.publish_to_hf(plan, api)
            self.assertFalse(api.uploads)
            path.unlink()
            path.symlink_to(root / "train-repo" / "train.jsonl.zst")
            with self.assertRaisesRegex(publish_dataset.PublishError, "regular files"):
                publish_dataset.build_publish_plan(root, "v0")
            manifest = root / "train-repo" / "manifest.json"
            data = json.loads(manifest.read_text(encoding="utf-8"))
            del data["file_blake3"]["train.jsonl.zst"]
            manifest.write_text(json.dumps(data), encoding="utf-8")
            with self.assertRaisesRegex(publish_dataset.PublishError, "file_blake3"):
                publish_dataset.build_publish_plan(root, "v0")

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
            self.assertIn("--only-binary=causal-conv1d", plan["script"])
            self.assertIn("adapter_train.export", plan["script"])
            self.assertNotIn("requirements-ci.txt", plan["script"])
            self.assertIn("torch.cuda.is_available()", plan["script"])
            self.assertEqual(plan["commands"]["export"][3], "/content/run/outputs/adapter")
            self.assertEqual(len(plan["llama_cpp_commit"]), 40)

            buf2 = io.StringIO()
            with redirect_stdout(buf2):
                rc2 = colab.main(["--config", str(cfg_path), "--out", str(out_dir)])
            self.assertEqual(rc2, 0)
            self.assertTrue((out_dir / "colab_plan.json").is_file())
            self.assertTrue((out_dir / "run_colab.sh").is_file())

    def test_colab_requires_mounted_outputs_for_local_export(self):
        with tempfile.TemporaryDirectory() as tmp:
            cfg = Path(tmp) / "job.json"
            self._write_job(cfg)
            data = json.loads(cfg.read_text(encoding="utf-8"))
            data["outputs"] = "gs://bucket/adapter"
            cfg.write_text(json.dumps(data), encoding="utf-8")
            with self.assertRaisesRegex(config.ConfigError, "local or mounted"):
                colab.build_plan(cfg, Path(tmp))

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

    def test_colab_ephemeral_vs_persistent_and_idempotent_script(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cfg_path = root / "job.json"
            self._write_job(cfg_path)
            plan = colab.build_plan(cfg_path, root / "out")
            self.assertTrue(plan["storage_ephemeral"])
            self.assertFalse(plan["resumable"])
            script = str(plan["script"])
            self.assertIn("export PYTORCH_CUDA_ALLOC_CONF=expandable_segments:True", script)
            self.assertIn("if [ ! -f /content/run/outputs/run.json ]; then", script)
            self.assertIn(
                "if [ -f /content/run/outputs/run.json ] && [ ! -s "
                + str((root / "out").resolve() / "outputs" / "centraid-adapter.gguf")
                + " ]; then",
                script,
            )

            data = json.loads(cfg_path.read_text(encoding="utf-8"))
            data["checkpoints"] = "/content/drive/MyDrive/centraid/ckpt"
            data["outputs"] = "/content/drive/MyDrive/centraid/out"
            cfg_path.write_text(json.dumps(data), encoding="utf-8")
            drive_plan = colab.build_plan(cfg_path, root / "out2")
            self.assertFalse(drive_plan["storage_ephemeral"])
            self.assertTrue(drive_plan["resumable"])

            self.assertTrue(colab.is_ephemeral_colab_path("/content"))
            self.assertTrue(colab.is_ephemeral_colab_path("/content/work/ckpt"))
            self.assertFalse(colab.is_ephemeral_colab_path("/content/drive"))
            self.assertFalse(colab.is_ephemeral_colab_path("/content/drive/MyDrive/ckpt"))
            self.assertFalse(colab.is_ephemeral_colab_path("s3://bucket/ckpt"))
            self.assertFalse(colab.is_ephemeral_colab_path("gs://bucket/ckpt"))

    def test_cli_registers_sighup_handler(self):
        import signal
        from unittest import mock

        from adapter_train import cli

        with tempfile.TemporaryDirectory() as tmp:
            cfg_path = Path(tmp) / "job.json"
            self._write_job(cfg_path)
            registered = {}
            captured = {}

            def fake_signal(sig, handler):
                registered[sig] = handler
                return None

            def fake_run(job, work, stop):
                self.assertFalse(stop())
                if hasattr(signal, "SIGHUP"):
                    registered[signal.SIGHUP](signal.SIGHUP, None)
                    captured["stopped_after_hup"] = stop()
                else:
                    registered[signal.SIGTERM](signal.SIGTERM, None)
                    captured["stopped_after_hup"] = stop()
                return {"done": False, "step": 1, "metrics": {}}

            fake_trainer = types.SimpleNamespace(run=fake_run)
            with (
                mock.patch.dict("sys.modules", {"adapter_train.trainer": fake_trainer}),
                mock.patch.object(cli.signal, "signal", side_effect=fake_signal),
                redirect_stdout(io.StringIO()),
            ):
                rc = cli.main(["train", "--config", str(cfg_path), "--workdir", tmp])

            self.assertEqual(rc, 0)
            self.assertIn(signal.SIGTERM, registered)
            if hasattr(signal, "SIGHUP"):
                self.assertIn(signal.SIGHUP, registered)
            self.assertTrue(captured["stopped_after_hup"])


class _FakeResponse:
    def __init__(self, status_code: int = 200, json_data: dict | None = None):
        self.status_code = status_code
        self._json_data = json_data or {}

    def json(self) -> dict:
        return self._json_data

    def raise_for_status(self) -> None:
        if self.status_code >= 400:
            raise RuntimeError(f"HTTP {self.status_code}")


class ColabRuntimeTests(unittest.TestCase):
    def _rt(self, name: str, token: str, expire_time: str) -> dict:
        return {
            "name": name,
            "runtimeSpec": {"accelerator": "A100", "shape": "SHAPE_STANDARD", "variant": "VARIANT_GPU"},
            "connectionInfo": {
                "url": f"https://{name.split('/')[-1]}.colab.test",
                "token": token,
                "expireTime": expire_time,
            },
        }

    def test_require_same_raises_without_creating_runtime_and_never_writes_token(self):
        from launchers import colab_runtime

        with tempfile.TemporaryDirectory() as tmp:
            state_path = Path(tmp) / "state.json"
            calls = []
            runtimes = [self._rt("runtimes/r-pinned", "secret-tok-123", "2026-12-29T12:00:00.123456789Z")]

            def rpc(name, args, timeout):
                calls.append(name)
                if name == "list_runtimes":
                    return {"runtimes": list(runtimes)}
                if name == "create_runtime":
                    raise AssertionError("create_runtime must not be called when require_same=True")
                return {}

            client = colab_runtime.ColabRuntimeClient("sess", state_path, rpc_call=rpc)
            rt = client.ensure_runtime(require_same=False)
            self.assertEqual(rt["name"], "runtimes/r-pinned")
            raw_state = state_path.read_text(encoding="utf-8")
            self.assertNotIn("secret-tok-123", raw_state)
            self.assertIn("runtimes/r-pinned", raw_state)

            runtimes.clear()
            with self.assertRaises(colab_runtime.RuntimeExpiredError) as ctx:
                client.ensure_runtime(require_same=True)
            self.assertEqual(ctx.exception.expected_runtime, "runtimes/r-pinned")
            self.assertNotIn("create_runtime", calls)

    def test_proxy_refreshes_on_401_and_near_expiry(self):
        from datetime import datetime, timezone

        from launchers import colab_runtime

        with tempfile.TemporaryDirectory() as tmp:
            state_path = Path(tmp) / "state.json"
            current_rt = self._rt("runtimes/r-1", "tok-1", "2026-12-29T08:02:00Z")
            list_count = 0
            seen_tokens = []

            def rpc(name, args, timeout):
                nonlocal list_count, current_rt
                if name == "list_runtimes":
                    list_count += 1
                    if list_count == 2:
                        current_rt = self._rt("runtimes/r-1", "tok-2", "2026-12-29T09:00:00Z")
                    elif list_count == 3:
                        current_rt = self._rt("runtimes/r-1", "tok-3", "2026-12-29T10:00:00Z")
                    return {"runtimes": [current_rt]}
                return {}

            http_calls = 0

            def http(method, url, headers=None, **kwargs):
                nonlocal http_calls
                http_calls += 1
                seen_tokens.append(headers["X-Colab-Runtime-Proxy-Token"])
                if http_calls == 1:
                    return _FakeResponse(401)
                return _FakeResponse(200, {"content": ""})

            now = datetime(2026, 12, 29, 8, 0, 0, tzinfo=timezone.utc)
            client = colab_runtime.ColabRuntimeClient(
                "sess", state_path, rpc_call=rpc, http_request=http, now_fn=lambda: now
            )
            client.ensure_runtime(require_same=False)
            resp = client._proxy_request("GET", "content/a.json", require_same=True)
            self.assertEqual(resp.status_code, 200)
            self.assertEqual(seen_tokens, ["tok-2", "tok-3"])
            self.assertEqual(list_count, 3)

    def test_sync_remote_files_and_checkpoints_and_restore(self):
        import base64

        from launchers import colab_runtime

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            state_path = root / "state.json"
            rt = self._rt("runtimes/r-sync", "tok", "2026-12-29T12:00:00Z")
            remote_blobs = {
                "content/out/a.json": b'{"a":1}',
                "content/out/b.json": b'{"b":2}',
                "content/ckpts/ckpt-00000010/weights.bin": b"w10",
                "content/ckpts/ckpt-00000010/COMPLETE": b"10\n",
                "content/ckpts/ckpt-00000020/weights.bin": b"partial",
            }
            uploaded_order = []

            def rpc(name, args, timeout):
                if name == "list_runtimes":
                    return {"runtimes": [rt]}
                if name == "create_session":
                    return {"name": "sessions/s1"}
                if name == "execute_code":
                    code = args["code"]
                    if "'/content/out'" in code:
                        return {"stdout": json.dumps({"a.json": len(remote_blobs["content/out/a.json"]), "b.json": len(remote_blobs["content/out/b.json"])})}
                    if "'/content/ckpts'" in code:
                        return {
                            "stdout": json.dumps({
                                "ckpt-00000010": {
                                    "weights.bin": len(remote_blobs["content/ckpts/ckpt-00000010/weights.bin"]),
                                    "COMPLETE": len(remote_blobs["content/ckpts/ckpt-00000010/COMPLETE"]),
                                }
                            })
                        }
                    if "UPLOAD_DIRS_READY" in code:
                        return {"stdout": "UPLOAD_DIRS_READY"}
                    if "os.replace(tmp, dst)" in code:
                        import re

                        m_dst = re.search(r"dst = Path\('([^']+)'\)", code)
                        m_want = re.search(r"want = '([^']+)'", code)
                        assert m_dst and m_want
                        uploaded_order.append(Path(m_dst.group(1)).name)
                        return {"stdout": json.dumps({"sha256": m_want.group(1), "bytes": 1})}
                    return {"stdout": "OK"}
                return {}

            downloads = []

            def http(method, url, params=None, json=None, headers=None, **kwargs):
                if method == "GET":
                    rel = url.split("/api/contents/", 1)[1]
                    downloads.append(rel)
                    return _FakeResponse(200, {"content": base64.b64encode(remote_blobs[rel]).decode("ascii")})
                return _FakeResponse(201, {})

            client = colab_runtime.ColabRuntimeClient("sess", state_path, rpc_call=rpc, http_request=http)
            local_out = root / "local_out"
            local_out.mkdir()
            (local_out / "a.json").write_bytes(b'{"a":1}')
            pulled = client.sync_remote_files("/content/out", local_out, suffix=".json")
            self.assertEqual([p.name for p in pulled], ["b.json"])
            self.assertEqual(downloads, ["content/out/b.json"])

            local_ckpts = root / "local_ckpts"
            synced = client.sync_complete_checkpoints("/content/ckpts", local_ckpts)
            self.assertEqual(synced, ["ckpt-00000010"])
            self.assertFalse((local_ckpts / "ckpt-00000020").exists())
            self.assertEqual(
                downloads[1:],
                ["content/ckpts/ckpt-00000010/weights.bin", "content/ckpts/ckpt-00000010/COMPLETE"],
            )

            restored = client.restore_newest_checkpoint(local_ckpts, "/content/ckpts_restored")
            self.assertEqual(restored, "ckpt-00000010")
            self.assertEqual(uploaded_order, ["weights.bin", "COMPLETE"])

    def test_watch_until_done_and_recovery_helper(self):
        from launchers import colab_runtime

        ticks = []
        sleeps = []
        statuses = iter([(False, None), (False, None), (True, "OK")])
        res = colab_runtime.watch_until_done(
            lambda: next(statuses),
            sync_fn=lambda: ticks.append("sync"),
            interval_s=15.0,
            sleep_fn=sleeps.append,
        )
        self.assertEqual(res, "OK")
        self.assertEqual(len(ticks), 3)
        self.assertEqual(sleeps, [15.0, 15.0])

        recovered = []

        def flaky(attempt):
            if attempt < 2:
                raise colab_runtime.RuntimeExpiredError("gone", expected_runtime="r-old")
            return "recovered"

        out = colab_runtime.run_with_expiry_recovery(
            flaky,
            lambda attempt, exc: recovered.append((attempt, exc.expected_runtime)),
            max_recoveries=2,
        )
        self.assertEqual(out, "recovered")
        self.assertEqual(recovered, [(1, "r-old"), (2, "r-old")])

        with self.assertRaises(colab_runtime.RuntimeExpiredError):
            colab_runtime.run_with_expiry_recovery(
                lambda _: (_ for _ in ()).throw(colab_runtime.RuntimeExpiredError("gone")),
                lambda attempt, exc: None,
                max_recoveries=1,
            )


if __name__ == "__main__":
    unittest.main()
