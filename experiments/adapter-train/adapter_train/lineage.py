"""Pure-stdlib GGUF v2/v3 lineage metadata stamper and reader (`centraid.*` header keys).

Stamps full `AdapterLineage` metadata into an exported adapter `.gguf` header so `assist-llama`
and `xtask model-record` can verify exact provenance without loading tensor weights:

- `centraid.protocol_hash` (STRING)
- `centraid.base_sha256` (STRING)
- `centraid.dataset_tag` (STRING)
- `centraid.dataset_sha256` (STRING)
- `centraid.heldout_tag` (STRING)
- `centraid.trained_catalog_hash` (STRING)
- `centraid.git_commit` (STRING)
- `centraid.seed` (UINT64)

Imports nothing outside the standard library.
"""
from __future__ import annotations

import json
import struct
from dataclasses import dataclass
from pathlib import Path
from typing import BinaryIO

GGUF_MAGIC = b"GGUF"
DEFAULT_ALIGNMENT = 32

# GGUF value type tags (gguf.h `gguf_type`)
GGUF_TYPE_UINT8 = 0
GGUF_TYPE_INT8 = 1
GGUF_TYPE_UINT16 = 2
GGUF_TYPE_INT16 = 3
GGUF_TYPE_UINT32 = 4
GGUF_TYPE_INT32 = 5
GGUF_TYPE_FLOAT32 = 6
GGUF_TYPE_BOOL = 7
GGUF_TYPE_STRING = 8
GGUF_TYPE_ARRAY = 9
GGUF_TYPE_UINT64 = 10
GGUF_TYPE_INT64 = 11
GGUF_TYPE_FLOAT64 = 12

SCALAR_SIZES = {
    GGUF_TYPE_UINT8: 1,
    GGUF_TYPE_INT8: 1,
    GGUF_TYPE_UINT16: 2,
    GGUF_TYPE_INT16: 2,
    GGUF_TYPE_UINT32: 4,
    GGUF_TYPE_INT32: 4,
    GGUF_TYPE_FLOAT32: 4,
    GGUF_TYPE_BOOL: 1,
    GGUF_TYPE_UINT64: 8,
    GGUF_TYPE_INT64: 8,
    GGUF_TYPE_FLOAT64: 8,
}

LINEAGE_KEYS = (
    "centraid.protocol_hash",
    "centraid.base_sha256",
    "centraid.dataset_tag",
    "centraid.dataset_sha256",
    "centraid.heldout_tag",
    "centraid.trained_catalog_hash",
    "centraid.git_commit",
    "centraid.seed",
    "centraid.eval",
)


class LineageError(ValueError):
    """Invalid GGUF file or incomplete AdapterLineage metadata."""


@dataclass(frozen=True)
class AdapterLineage:
    protocol_hash: str
    base_sha256: str
    dataset_tag: str
    dataset_sha256: str
    trained_catalog_hash: str
    git_commit: str
    seed: int
    heldout_tag: str = ""
    eval: dict | None = None

    def validate(self) -> None:
        for field_name in (
            "protocol_hash",
            "base_sha256",
            "dataset_tag",
            "dataset_sha256",
            "trained_catalog_hash",
            "heldout_tag",
            "git_commit",
        ):
            val = getattr(self, field_name)
            if not isinstance(val, str) or not val.strip():
                raise LineageError("AdapterLineage.%s must be a non-empty string" % field_name)
        if not isinstance(self.eval, dict) or set(self.eval) != {"id_em", "unseen_em", "schema_mutation_em"} or not all(
            isinstance(v, (int, float)) and not isinstance(v, bool) and 0 <= v <= 1 for v in self.eval.values()
        ):
            raise LineageError("eval needs the three measured exact-match rates")
        if not isinstance(self.seed, int) or isinstance(self.seed, bool) or self.seed < 0:
            raise LineageError("AdapterLineage.seed must be a non-negative integer")

    def to_kv_pairs(self) -> list[tuple[str, int, bytes]]:
        self.validate()
        pairs: list[tuple[str, int, bytes]] = [
            ("centraid.protocol_hash", GGUF_TYPE_STRING, _pack_string(self.protocol_hash)),
            ("centraid.base_sha256", GGUF_TYPE_STRING, _pack_string(self.base_sha256)),
            ("centraid.dataset_tag", GGUF_TYPE_STRING, _pack_string(self.dataset_tag)),
            ("centraid.dataset_sha256", GGUF_TYPE_STRING, _pack_string(self.dataset_sha256)),
            ("centraid.trained_catalog_hash", GGUF_TYPE_STRING, _pack_string(self.trained_catalog_hash)),
            ("centraid.git_commit", GGUF_TYPE_STRING, _pack_string(self.git_commit)),
            ("centraid.seed", GGUF_TYPE_UINT64, struct.pack("<Q", self.seed)),
            ("centraid.eval", GGUF_TYPE_STRING, _pack_string(json.dumps(self.eval,sort_keys=True,separators=(",",":"),allow_nan=False))),
        ]
        if self.heldout_tag:
            pairs.insert(4, ("centraid.heldout_tag", GGUF_TYPE_STRING, _pack_string(self.heldout_tag)))
        return pairs

    @classmethod
    def from_dict(cls, obj: dict) -> AdapterLineage:
        return cls(
            protocol_hash=str(obj.get("protocol_hash", "")),
            base_sha256=str(obj.get("base_sha256", "")),
            dataset_tag=str(obj.get("dataset_tag", "")),
            eval=obj.get("eval"),
            dataset_sha256=str(obj.get("dataset_sha256", "")),
            heldout_tag=str(obj.get("heldout_tag", "")),
            trained_catalog_hash=str(obj.get("trained_catalog_hash", "")),
            git_commit=str(obj.get("git_commit", "")),
            seed=int(obj["seed"]) if "seed" in obj else -1,
        )

    @classmethod
    def from_json_file(cls, path: str | Path) -> AdapterLineage:
        obj = json.loads(Path(path).read_text(encoding="utf-8"))
        inst = cls.from_dict(obj)
        inst.validate()
        return inst


def _pack_string(text: str) -> bytes:
    raw = text.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def _read_exact(fh: BinaryIO, n: int) -> bytes:
    data = fh.read(n)
    if len(data) != n:
        raise LineageError("unexpected EOF in GGUF file")
    return data


def _read_string_bytes(fh: BinaryIO) -> tuple[str, bytes]:
    len_bytes = _read_exact(fh, 8)
    (n,) = struct.unpack("<Q", len_bytes)
    raw = _read_exact(fh, n)
    return raw.decode("utf-8"), len_bytes + raw


def _read_value_bytes(fh: BinaryIO, vtype: int) -> bytes:
    if vtype in SCALAR_SIZES:
        return _read_exact(fh, SCALAR_SIZES[vtype])
    if vtype == GGUF_TYPE_STRING:
        _, packed = _read_string_bytes(fh)
        return packed
    if vtype == GGUF_TYPE_ARRAY:
        head = _read_exact(fh, 12)
        elem_type, count = struct.unpack("<IQ", head)
        chunks = [head]
        for _ in range(count):
            chunks.append(_read_value_bytes(fh, elem_type))
        return b"".join(chunks)
    raise LineageError("unsupported GGUF value type %d" % vtype)


def _read_tensor_info_bytes(fh: BinaryIO) -> bytes:
    chunks = []
    _, name_packed = _read_string_bytes(fh)
    chunks.append(name_packed)
    ndim_bytes = _read_exact(fh, 4)
    (ndim,) = struct.unpack("<I", ndim_bytes)
    chunks.append(ndim_bytes)
    chunks.append(_read_exact(fh, 8 * ndim))  # dimensions (u64 * ndim)
    chunks.append(_read_exact(fh, 4))  # ggml_type (u32)
    chunks.append(_read_exact(fh, 8))  # offset (u64)
    return b"".join(chunks)


def _align_up(offset: int, alignment: int) -> int:
    rem = offset % alignment
    return offset if rem == 0 else offset + (alignment - rem)


def read_gguf_lineage(path: str | Path) -> dict[str, str | int]:
    """Read `centraid.*` lineage KV pairs from a GGUF file without loading tensor weights."""
    out: dict[str, str | int] = {}
    with open(path, "rb") as fh:
        if _read_exact(fh, 4) != GGUF_MAGIC:
            raise LineageError("not a GGUF file")
        (version,) = struct.unpack("<I", _read_exact(fh, 4))
        if version not in (2, 3):
            raise LineageError("unsupported GGUF version %d" % version)
        _tensor_count, kv_count = struct.unpack("<QQ", _read_exact(fh, 16))
        for _ in range(kv_count):
            key, _ = _read_string_bytes(fh)
            (vtype,) = struct.unpack("<I", _read_exact(fh, 4))
            val_bytes = _read_value_bytes(fh, vtype)
            if key.startswith("centraid."):
                if vtype == GGUF_TYPE_STRING:
                    out[key] = val_bytes[8:].decode("utf-8")
                elif vtype == GGUF_TYPE_UINT64:
                    out[key] = struct.unpack("<Q", val_bytes)[0]
    return out


def stamp_gguf(src_path: str | Path, dst_path: str | Path, lineage: AdapterLineage) -> Path:
    """Stamp `lineage` into a GGUF v2/v3 file's KV header while preserving tensor infos & alignment."""
    lineage.validate()
    src = Path(src_path)
    dst = Path(dst_path)

    with open(src, "rb") as fh:
        if _read_exact(fh, 4) != GGUF_MAGIC:
            raise LineageError("not a GGUF file: %s" % src)
        (version,) = struct.unpack("<I", _read_exact(fh, 4))
        if version not in (2, 3):
            raise LineageError("unsupported GGUF version %d" % version)
        tensor_count, kv_count = struct.unpack("<QQ", _read_exact(fh, 16))

        existing_kvs: list[tuple[str, int, bytes]] = []
        alignment = DEFAULT_ALIGNMENT
        for _ in range(kv_count):
            key, _ = _read_string_bytes(fh)
            (vtype,) = struct.unpack("<I", _read_exact(fh, 4))
            val_bytes = _read_value_bytes(fh, vtype)
            if key == "general.alignment" and vtype == GGUF_TYPE_UINT32:
                alignment = max(1, struct.unpack("<I", val_bytes)[0])
            if key not in LINEAGE_KEYS:
                existing_kvs.append((key, vtype, val_bytes))

        tensor_infos = b"".join(_read_tensor_info_bytes(fh) for _ in range(tensor_count))
        header_end = fh.tell()
        data_offset = _align_up(header_end, alignment)
        fh.seek(data_offset)
        tensor_data = fh.read()

    merged_kvs = existing_kvs + lineage.to_kv_pairs()

    header = bytearray()
    header.extend(GGUF_MAGIC)
    header.extend(struct.pack("<IQQ", version, tensor_count, len(merged_kvs)))
    for key, vtype, val_bytes in merged_kvs:
        header.extend(_pack_string(key))
        header.extend(struct.pack("<I", vtype))
        header.extend(val_bytes)
    header.extend(tensor_infos)

    padded_len = _align_up(len(header), alignment)
    if tensor_data:
        header.extend(b"\x00" * (padded_len - len(header)))

    dst.parent.mkdir(parents=True, exist_ok=True)
    tmp = dst.with_suffix(dst.suffix + ".tmp")
    with open(tmp, "wb") as out_fh:
        out_fh.write(header)
        out_fh.write(tensor_data)
    tmp.replace(dst)
    return dst
