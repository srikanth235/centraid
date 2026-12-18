import json
import shutil
import struct
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from adapter_train import export, lineage


def write_minimal_adapter_gguf(path: Path, payload: bytes = b"\x11\x22\x33\x44" * 8) -> None:
    """Write a minimal valid GGUF v3 adapter file with 1 tensor and 4 header KV pairs."""
    kvs = [
        ("general.type", lineage.GGUF_TYPE_STRING, lineage._pack_string("adapter")),
        ("adapter.type", lineage.GGUF_TYPE_STRING, lineage._pack_string("lora")),
        ("general.architecture", lineage.GGUF_TYPE_STRING, lineage._pack_string("qwen3")),
        ("adapter.lora.alpha", lineage.GGUF_TYPE_FLOAT32, struct.pack("<f", 32.0)),
    ]
    buf = bytearray()
    buf.extend(b"GGUF")
    buf.extend(struct.pack("<IQQ", 3, 1, len(kvs)))
    for k, vt, vb in kvs:
        buf.extend(lineage._pack_string(k))
        buf.extend(struct.pack("<I", vt))
        buf.extend(vb)
    # 1 tensor info: name="blk.0.attn_q.weight.lora_a", ndim=2, dims=[16, 16], type=F16(1), offset=0
    buf.extend(lineage._pack_string("blk.0.attn_q.weight.lora_a"))
    buf.extend(struct.pack("<IQQIQ", 2, 16, 16, 1, 0))
    pad = lineage._align_up(len(buf), 32) - len(buf)
    buf.extend(b"\x00" * pad)
    buf.extend(payload)
    path.write_bytes(buf)


class LineageTest(unittest.TestCase):
    def test_stamps_and_reads_full_lineage_preserving_tensor_payload(self):
        tmp = Path(tempfile.mkdtemp(prefix="lineage-test-"))
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        src = tmp / "raw.gguf"
        dst = tmp / "stamped.gguf"
        payload = bytes(range(64))
        write_minimal_adapter_gguf(src, payload=payload)

        meta = lineage.AdapterLineage(
            protocol_hash="proto_abc123",
            base_sha256="a" * 64,
            dataset_tag="assist-data@v0.1",
            dataset_sha256="b" * 64,
            heldout_tag="assist-heldout@v0.1",
            trained_catalog_hash="c" * 64,
            git_commit="1234567890abcdef",
            seed=42,
            eval={"id_em":0.91,"unseen_em":0.8,"schema_mutation_em":0.85},
        )
        lineage.stamp_gguf(src, dst, meta)

        got = lineage.read_gguf_lineage(dst)
        self.assertEqual(got["centraid.protocol_hash"], "proto_abc123")
        self.assertEqual(got["centraid.base_sha256"], "a" * 64)
        self.assertEqual(got["centraid.dataset_tag"], "assist-data@v0.1")
        self.assertEqual(got["centraid.dataset_sha256"], "b" * 64)
        self.assertEqual(got["centraid.heldout_tag"], "assist-heldout@v0.1")
        self.assertEqual(got["centraid.trained_catalog_hash"], "c" * 64)
        self.assertEqual(got["centraid.git_commit"], "1234567890abcdef")
        self.assertEqual(json.loads(got["centraid.eval"]), meta.eval)
        self.assertEqual(got["centraid.seed"], 42)
        self.assertTrue(dst.read_bytes().endswith(payload))

    def test_rejects_incomplete_lineage(self):
        bad = lineage.AdapterLineage(
            protocol_hash="",
            base_sha256="a" * 64,
            dataset_tag="v0",
            dataset_sha256="b" * 64,
            trained_catalog_hash="c" * 64,
            git_commit="abc",
            seed=1,
        )
        with self.assertRaisesRegex(lineage.LineageError, "protocol_hash"):
            bad.validate()

    def test_export_stamps_lineage_when_provided(self):
        tmp = Path(tempfile.mkdtemp(prefix="export-lineage-"))
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        (tmp / "adapter_config.json").write_text("{}", encoding="utf-8")
        (tmp / "adapter_model.safetensors").write_bytes(b"")
        out = tmp / "adapter.gguf"

        tg = export.pin()
        real_ensure, real_check = tg.ensure_tree, tg.check_tree
        tg.ensure_tree = tg.check_tree = lambda *a, **k: None
        self.addCleanup(lambda: (setattr(tg, "ensure_tree", real_ensure), setattr(tg, "check_tree", real_check)))

        def fake_convert(cmd, **k):
            write_minimal_adapter_gguf(out)
            return SimpleNamespace(returncode=0, stdout="", stderr="")

        meta = lineage.AdapterLineage(
            protocol_hash="p1",
            base_sha256="a" * 64,
            dataset_tag="assist-data@v1",
            dataset_sha256="b" * 64,
            trained_catalog_hash="c" * 64,
            git_commit="deadbeef",
            seed=7,
            heldout_tag="assist-heldout@v1",
            eval={"id_em":0.91,"unseen_em":0.8,"schema_mutation_em":0.85},
        )
        export.export(tmp, tmp, out, tmp / "tree", run=fake_convert, adapter_lineage=meta)
        got = lineage.read_gguf_lineage(out)
        self.assertEqual(got["centraid.dataset_tag"], "assist-data@v1")
        self.assertEqual(got["centraid.seed"], 7)


if __name__ == "__main__":
    unittest.main()
