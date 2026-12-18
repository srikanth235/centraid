import io
import json
import os
import shutil
import sys
import tempfile
import types
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from unittest import mock

import blake3

from adapter_train import config, hf
from test_config import job

REF = "hf://datasets/srikanth235/centraid-assist-data@v0.2"


def write_manifest(root: Path, repo: str = "train") -> dict:
    splits = {"train": 1, "val": 1} if repo == "train" else {"test": 1}
    names = ["train", "val", "val.inputs"] if repo == "train" else ["test", "test.inputs"]
    hashes = {}
    for name in names:
        path = root / f"{name}.jsonl.zst"
        if not path.exists():
            path.write_bytes(f"rows of {name}\n".encode())
        hashes[path.name] = blake3.blake3(path.read_bytes()).hexdigest()
    manifest = {
        "repo": repo, "version": "v0.2", "git_commit": "c" * 40,
        "protocol_hash": "a" * 64, "catalog_hash": "b" * 64, "master_seed": 42,
        "split_counts": splits, "slice_counts": {"S1": len(splits)}, "file_blake3": hashes,
    }
    (root / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    return manifest


class SecretTokenTest(unittest.TestCase):
    class Secrets:
        def __init__(self, value=None, fail=False):
            self.value, self.fail, self.asked = value, fail, []

        def get_secret_value(self, SecretId):
            self.asked.append(SecretId)
            if self.fail:
                raise RuntimeError("request had Authorization: Bearer hf_leaky")
            return {"SecretString": self.value}

    def test_the_environment_token_wins_and_no_secret_is_asked(self):
        c = self.Secrets("from-secret")
        self.assertEqual(hf.token({"HF_TOKEN": " t1 ", "HF_TOKEN_SECRET_ID": "s"}, c), "t1")
        self.assertEqual(c.asked, [])

    def test_a_secret_id_is_read_with_the_jobs_role_and_a_json_secret_is_unwrapped(self):
        self.assertEqual(hf.token({"HF_TOKEN_SECRET_ID": "arn:s"}, self.Secrets("plain\n")), "plain")
        self.assertEqual(hf.token({"HF_TOKEN_SECRET_ID": "arn:s"}, self.Secrets('{"HF_TOKEN": "inner"}')), "inner")

    def test_no_token_is_the_empty_string_and_a_failed_read_never_quotes_the_sdk(self):
        self.assertEqual(hf.token({}, None), "")
        with self.assertRaises(OSError) as cm:
            hf.token({"HF_TOKEN_SECRET_ID": "arn:s"}, self.Secrets(fail=True))
        self.assertIn("arn:s", str(cm.exception))
        self.assertIn("RuntimeError", str(cm.exception))
        self.assertNotIn("hf_leaky", str(cm.exception))


class HfTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="hf-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        self.manifest = write_manifest(self.repo)
        (self.repo / "test.jsonl.zst").write_bytes(b"synthetic test")

    def asked(self, **kw):
        asked = []
        inner = hf.local_fetch(self.repo)

        def fetch(repo, revision, path, dest):
            asked.append((repo, revision, path))
            inner(repo, revision, path, dest)

        got = hf.fetch_version(REF, self.tmp / "dest", fetch=fetch, **kw)
        return got, asked

    def test_a_reference_is_a_repo_at_a_pinned_revision(self):
        self.assertEqual(hf.parse(REF), ("srikanth235/centraid-assist-data", "v0.2"))
        self.assertEqual(hf.parse("hf://datasets/o/r@" + "a" * 40)[1], "a" * 40)

    def test_a_moving_branch_or_a_malformed_reference_is_refused(self):
        for bad in ("hf://datasets/o/r@refs/heads/master", "hf://datasets/o/r@refs/heads/feature", "hf://datasets/o/r@main", "hf://datasets/o/r@master", "hf://datasets/o/r", "hf://models/o/r@v1", "https://huggingface.co/x",
                    "hf://datasets/o/r@", "hf://datasets/o@v1", ""):
            with self.assertRaises(config.ConfigError, msg=bad):
                hf.parse(bad)

    def test_train_and_val_are_fetched_and_the_test_split_never_is(self):
        got, asked = self.asked()
        self.assertEqual(sorted(p for _, _, p in asked), ["manifest.json", "train.jsonl.zst", "val.jsonl.zst"])
        self.assertNotIn("test", " ".join(p for _, _, p in asked))
        self.assertEqual(got["paths"]["train"].read_bytes(), b"rows of train\n")
        self.assertEqual(set(hf.FILES), {"train", "val"})
        self.assertFalse((self.tmp / "dest" / "test.jsonl.zst").exists())

    @mock.patch.dict(os.environ, {}, clear=True)
    def test_resolves_the_tag_once_and_fetches_every_file_by_commit(self):
        tag = types.SimpleNamespace(name="v0.2", target_commit="b" * 40)
        with mock.patch("huggingface_hub.HfApi") as api, mock.patch.object(hf, "https_fetch", side_effect=hf.local_fetch(self.repo)) as fetch:
            refs = api.return_value.list_repo_refs.return_value
            refs.tags = [tag]
            got = hf.fetch_version(REF, self.tmp / "dest")
            self.assertEqual(got["source"]["commit"], tag.target_commit)
            self.assertEqual([call.args[1] for call in fetch.call_args_list], [tag.target_commit] * 3)
            refs.tags = []
            with self.assertRaisesRegex(config.ConfigError, "not a dataset tag"):
                hf.fetch_version(REF, self.tmp / "dest")

    def test_fails_closed_on_unverified_or_incomplete_data(self):
        with mock.patch.dict(sys.modules, {"blake3": None}), self.assertRaisesRegex(config.ConfigError, "requires blake3"):
            self.asked()
        (self.repo / "train.jsonl.zst").write_bytes(b"changed")
        with self.assertRaisesRegex(config.ConfigError, "BLAKE3 mismatch"):
            self.asked()
        del self.manifest["file_blake3"]["train.jsonl.zst"]
        (self.repo / "manifest.json").write_text(json.dumps(self.manifest), encoding="utf-8")
        with self.assertRaisesRegex(config.ConfigError, "file_blake3"):
            self.asked()

    def test_without_val_only_train_is_asked_for(self):
        got, asked = self.asked(with_val=False)
        self.assertEqual(set(got["paths"]), {"train"})
        self.assertNotIn("val.jsonl.zst", [p for _, _, p in asked])

    def test_the_source_keeps_the_repo_revision_and_the_manifest_with_its_hash(self):
        got, _ = self.asked()
        src = got["source"]
        self.assertEqual((src["repo"], src["revision"]), ("srikanth235/centraid-assist-data", "v0.2"))
        self.assertEqual(src["manifest"]["repo"], "train")
        self.assertEqual(src["manifest_sha256"], __import__("hashlib").sha256((self.repo / "manifest.json").read_bytes()).hexdigest())
        json.dumps(src)  # it goes into the run record

    def test_a_missing_file_or_a_manifest_that_is_not_json_is_an_error(self):
        (self.repo / "manifest.json").write_text("{nope", encoding="utf-8")
        with self.assertRaisesRegex(config.ConfigError, "not JSON"):
            hf.fetch_version(REF, self.tmp / "d1", fetch=hf.local_fetch(self.repo))
        write_manifest(self.repo)
        (self.repo / "val.jsonl.zst").unlink()
        with self.assertRaises(OSError):
            hf.fetch_version(REF, self.tmp / "d2", fetch=hf.local_fetch(self.repo))


class TokenTest(unittest.TestCase):
    """The token is a header, from the environment, and never in a message. urlopen is replaced: no network is touched."""

    def test_the_token_is_sent_as_a_bearer_header_and_only_there(self):
        seen = []

        class Resp(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

        def urlopen(request, timeout=0):
            seen.append(request)
            return Resp(b"data")

        d = Path(tempfile.mkdtemp(prefix="hf-token-"))
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        with mock.patch.dict(os.environ, {"HF_TOKEN": "hf_secret_value"}), mock.patch("urllib.request.urlopen", urlopen):
            hf.https_fetch("o/r", "v1", "manifest.json", d / "m.json")
        self.assertEqual(seen[0].get_header("Authorization"), "Bearer hf_secret_value")
        self.assertEqual(seen[0].full_url, "https://huggingface.co/datasets/o/r/resolve/v1/manifest.json")
        redirected = urllib.request.HTTPRedirectHandler().redirect_request(
            seen[0], None, 302, "Found", {}, "https://cdn.example.test/file",
        )
        self.assertFalse(redirected.has_header("Authorization"))
        self.assertEqual((d / "m.json").read_bytes(), b"data")

    def test_a_refusal_names_the_file_and_not_the_token(self):
        def urlopen(request, timeout=0):
            raise urllib.error.HTTPError(request.full_url, 401, "Unauthorized", {"Authorization": "Bearer hf_secret_value"}, None)

        d = Path(tempfile.mkdtemp(prefix="hf-token-"))
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        with mock.patch.dict(os.environ, {"HF_TOKEN": "hf_secret_value"}), mock.patch("urllib.request.urlopen", urlopen):
            with self.assertRaises(OSError) as ctx:
                hf.https_fetch("o/r", "v1", "train.jsonl.zst", d / "t")
        self.assertIn("401", str(ctx.exception))
        self.assertIn("o/r@v1", str(ctx.exception))
        self.assertNotIn("hf_secret_value", str(ctx.exception))
        self.assertNotIn("hf_secret_value", repr(ctx.exception.__cause__))

    def test_no_token_is_said_in_words_and_the_job_file_has_no_place_for_one(self):
        def urlopen(request, timeout=0):
            raise urllib.error.HTTPError(request.full_url, 401, "Unauthorized", {}, None)

        d = Path(tempfile.mkdtemp(prefix="hf-token-"))
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        env = {k: v for k, v in os.environ.items() if k != "HF_TOKEN"}
        with mock.patch.dict(os.environ, env, clear=True), mock.patch("urllib.request.urlopen", urlopen):
            with self.assertRaisesRegex(OSError, "no HF_TOKEN or HF_TOKEN_SECRET_ID is set"):
                hf.https_fetch("o/r", "v1", "manifest.json", d / "m")
        for key in ("token", "hf_token", "HF_TOKEN"):
            with self.assertRaises(config.ConfigError):
                config.parse(job(data={"hf": REF, key: "x"}))


class ConfigHfTest(unittest.TestCase):
    def test_a_job_may_name_a_data_version_instead_of_two_locations(self):
        j = config.parse(job(data={"hf": REF}))
        self.assertEqual((j.hf, j.train, j.val, j.with_val), (REF, None, None, True))

    def test_the_two_forms_do_not_mix_and_a_branch_is_refused(self):
        for data in ({"hf": REF, "train": "x"}, {"hf": REF, "val": "x"}, {"hf": "hf://datasets/o/r@main"}, {"train": "x", "with_val": False}):
            with self.assertRaises(config.ConfigError, msg=str(data)):
                config.parse(job(data=data))

    def test_eval_every_needs_a_val_set_from_either_form(self):
        config.parse(job(data={"hf": REF}, train={"eval_every": 5}))
        with self.assertRaises(config.ConfigError):
            config.parse(job(data={"hf": REF, "with_val": False}, train={"eval_every": 5}))


if __name__ == "__main__":
    unittest.main()
