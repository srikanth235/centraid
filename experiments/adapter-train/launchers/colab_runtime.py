from __future__ import annotations

import base64
import hashlib
import json
import os
import posixpath
import re
import time
import uuid
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

MCP_URL = "https://colaboratory.googleapis.com/mcp"
DEFAULT_QUOTA_PROJECT = "cashraksha-alpha"
DEFAULT_PREFERRED = ("A100", "H100", "G4", "L4")
EXPIRY_REFRESH_MARGIN_S = 300.0
COMPLETE_MARKER = "COMPLETE"
_CKPT_RE = re.compile(r"^ckpt-(\d{8})$")
_GONE_MARKERS = ("not_found", "not found", "expired", "reclaimed", "does not exist", "404", "410")


class RuntimeExpiredError(RuntimeError):
    def __init__(
        self,
        message: str,
        *,
        expected_runtime: str | None = None,
        available_runtimes: list[str] | None = None,
        reason: str = "",
    ) -> None:
        super().__init__(message)
        self.expected_runtime = expected_runtime
        self.available_runtimes = list(available_runtimes or ())
        self.reason = reason or message


@dataclass(frozen=True)
class RuntimeState:
    runtime_name: str
    accelerator: str = ""
    shape: str = ""
    expire_time: str = ""
    session_id: str = ""
    updated_at: str = ""


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _write_json_atomic(path: Path, payload: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".part")
    tmp.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def load_state(path: Path | None) -> RuntimeState | None:
    if path is None or not path.is_file():
        return None
    raw = json.loads(path.read_text(encoding="utf-8"))
    name = raw.get("runtime_name")
    if not isinstance(name, str) or not name:
        return None
    return RuntimeState(
        runtime_name=name,
        accelerator=str(raw.get("accelerator") or ""),
        shape=str(raw.get("shape") or ""),
        expire_time=str(raw.get("expire_time") or ""),
        session_id=str(raw.get("session_id") or ""),
        updated_at=str(raw.get("updated_at") or ""),
    )


def save_state(path: Path | None, state: RuntimeState) -> None:
    if path is None:
        return
    _write_json_atomic(path, asdict(state))


def parse_expire_time(value: str) -> datetime:
    s = value.strip()
    if s.endswith("Z"):
        s = s[:-1] + "+00:00"
    m = re.match(r"^(.*\.\d{6})\d+([+-]\d{2}:\d{2})$", s)
    if m:
        s = m.group(1) + m.group(2)
    dt = datetime.fromisoformat(s)
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=timezone.utc)
    return dt.astimezone(timezone.utc)


def seconds_until_expiry(rt: dict[str, Any], now: datetime | None = None) -> float | None:
    expire_raw = (rt.get("connectionInfo") or {}).get("expireTime") or ""
    if not isinstance(expire_raw, str) or not expire_raw.strip():
        return None
    ref = now.astimezone(timezone.utc) if now is not None else datetime.now(timezone.utc)
    return (parse_expire_time(expire_raw) - ref).total_seconds()


def _is_gone_error(exc: Exception) -> bool:
    text = str(exc).lower()
    return any(marker in text for marker in _GONE_MARKERS)


def _content_api_rel(remote_path: str) -> str:
    cleaned = remote_path.lstrip("/")
    if not cleaned:
        raise ValueError("remote_path must not be empty")
    return cleaned


def _fs_path_for_content_rel(content_rel: str) -> str:
    return "/" + content_rel.lstrip("/")


def _last_json_payload(text: str) -> dict[str, Any]:
    for line in reversed(text.splitlines()):
        s = line.strip()
        if s.startswith("{") and s.endswith("}"):
            return json.loads(s)
    raise RuntimeError(f"Expected JSON line from remote command, got: {text[-400:]}")


def _state_from_runtime(rt: dict[str, Any], session_id: str) -> RuntimeState:
    spec = rt.get("runtimeSpec") or {}
    conn = rt.get("connectionInfo") or {}
    return RuntimeState(
        runtime_name=str(rt.get("name") or ""),
        accelerator=str(spec.get("accelerator") or ""),
        shape=str(spec.get("shape") or ""),
        expire_time=str(conn.get("expireTime") or ""),
        session_id=session_id,
        updated_at=datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    )


def _extract_status_code(resp: Any) -> int:
    return int(getattr(resp, "status_code", 200))


class ColabRuntimeClient:
    def __init__(
        self,
        session_id: str,
        state_path: Path | None = None,
        *,
        preferred: tuple[str, ...] = DEFAULT_PREFERRED,
        quota_project: str = DEFAULT_QUOTA_PROJECT,
        rpc_call: Callable[[str, dict[str, Any], int], dict[str, Any]] | None = None,
        http_request: Callable[..., Any] | None = None,
        now_fn: Callable[[], datetime] | None = None,
        sleep_fn: Callable[[float], None] = time.sleep,
    ) -> None:
        self.session_id = session_id
        self.state_path = Path(state_path) if state_path is not None else None
        self.preferred = tuple(a.upper() for a in preferred)
        self.quota_project = quota_project
        self._rpc_call = rpc_call
        self._http_request = http_request
        self._now_fn = now_fn or (lambda: datetime.now(timezone.utc))
        self._sleep_fn = sleep_fn
        self._sess: Any = None
        self._req_id = 0
        self._cached_rt: dict[str, Any] | None = None

    def _default_rpc(self, name: str, arguments: dict[str, Any], timeout: int) -> dict[str, Any]:
        if self._sess is None:
            from colab_cli.auth import get_credentials

            self._sess = get_credentials()
        self._req_id += 1
        resp = self._sess.post(
            MCP_URL,
            json={
                "jsonrpc": "2.0",
                "id": self._req_id,
                "method": "tools/call",
                "params": {"name": name, "arguments": arguments},
            },
            headers={
                "Accept": "application/json, text/event-stream",
                "x-goog-user-project": self.quota_project,
            },
            timeout=timeout,
        )
        resp.raise_for_status()
        ct = resp.headers.get("content-type", "")
        if "text/event-stream" in ct or not resp.text.lstrip().startswith("{"):
            data = None
            for line in resp.text.splitlines():
                if line.startswith("data:"):
                    payload = line[5:].strip()
                    if payload:
                        try:
                            obj = json.loads(payload)
                            if "result" in obj or "error" in obj:
                                data = obj
                        except json.JSONDecodeError:
                            pass
            if data is None:
                raise RuntimeError(f"Unexpected MCP response ({ct}): {resp.text[:500]}")
        else:
            data = resp.json()
        if "error" in data:
            raise RuntimeError(f"MCP RPC error in {name}: {data['error']}")
        res = data.get("result", {})
        if res.get("isError"):
            raise RuntimeError(f"MCP error in {name}: {res.get('content')}")
        return res.get("structuredContent") or json.loads(res["content"][0]["text"])

    def _call(self, name: str, arguments: dict[str, Any], timeout: int = 180) -> dict[str, Any]:
        if self._rpc_call is not None:
            return self._rpc_call(name, arguments, timeout)
        return self._default_rpc(name, arguments, timeout)

    def _http(self, method: str, url: str, **kwargs: Any) -> Any:
        if self._http_request is not None:
            return self._http_request(method, url, **kwargs)
        import requests

        return requests.request(method, url, **kwargs)

    def list_runtimes(self) -> list[dict[str, Any]]:
        return list(self._call("list_runtimes", {}, 60).get("runtimes", []))

    def _find_runtime(self, runtimes: list[dict[str, Any]], runtime_name: str) -> dict[str, Any] | None:
        for rt in runtimes:
            if rt.get("name") == runtime_name:
                return rt
        return None

    def _pick_preferred(self, runtimes: list[dict[str, Any]]) -> dict[str, Any] | None:
        for wanted in self.preferred:
            for rt in runtimes:
                spec = rt.get("runtimeSpec") or {}
                acc = str(spec.get("accelerator") or "").upper()
                name = str(rt.get("name") or "").lower()
                if acc == wanted or wanted.lower() in name:
                    return rt
        return None

    def _record_runtime(self, rt: dict[str, Any]) -> dict[str, Any]:
        self._cached_rt = rt
        save_state(self.state_path, _state_from_runtime(rt, self.session_id))
        return rt

    def ensure_runtime(self, require_same: bool = False) -> dict[str, Any]:
        runtimes = self.list_runtimes()
        state = load_state(self.state_path)
        pinned = state.runtime_name if state else (str(self._cached_rt.get("name")) if self._cached_rt else None)
        if require_same and pinned:
            found = self._find_runtime(runtimes, pinned)
            if found is None:
                raise RuntimeExpiredError(
                    f"Pinned Colab runtime {pinned} expired or was reclaimed",
                    expected_runtime=pinned,
                    available_runtimes=[str(r.get("name") or "") for r in runtimes],
                    reason="pinned_runtime_missing",
                )
            return self._record_runtime(found)
        if pinned:
            found = self._find_runtime(runtimes, pinned)
            if found is not None:
                return self._record_runtime(found)
        picked = self._pick_preferred(runtimes)
        if picked is not None:
            return self._record_runtime(picked)
        for acc in self.preferred:
            shapes = ("SHAPE_STANDARD", "SHAPE_HIGHMEM")
            for shape in shapes:
                try:
                    res = self._call(
                        "create_runtime",
                        {
                            "requestId": str(uuid.uuid4()),
                            "runtime": {
                                "runtimeSpec": {
                                    "accelerator": acc,
                                    "shape": shape,
                                    "variant": "VARIANT_GPU",
                                }
                            },
                        },
                        300,
                    )
                    rt = res.get("runtime", res)
                    return self._record_runtime(rt)
                except Exception:
                    continue
        raise RuntimeError(f"Could not acquire GPU runtime ({', '.join(self.preferred)})")

    def refresh_runtime(self, require_same: bool = True) -> dict[str, Any]:
        state = load_state(self.state_path)
        pinned = state.runtime_name if state else (str(self._cached_rt.get("name")) if self._cached_rt else None)
        if not pinned:
            return self.ensure_runtime(require_same=False)
        runtimes = self.list_runtimes()
        found = self._find_runtime(runtimes, pinned)
        if found is None:
            if require_same:
                raise RuntimeExpiredError(
                    f"Pinned Colab runtime {pinned} expired or was reclaimed",
                    expected_runtime=pinned,
                    available_runtimes=[str(r.get("name") or "") for r in runtimes],
                    reason="pinned_runtime_missing",
                )
            return self.ensure_runtime(require_same=False)
        return self._record_runtime(found)

    def _current_runtime_for_proxy(self, require_same: bool) -> dict[str, Any]:
        rt = self._cached_rt
        if rt is None:
            return self.ensure_runtime(require_same=require_same)
        remaining = seconds_until_expiry(rt, now=self._now_fn())
        if remaining is not None and remaining < EXPIRY_REFRESH_MARGIN_S:
            return self.refresh_runtime(require_same=require_same)
        return rt

    def _proxy_request(
        self,
        method: str,
        content_rel_path: str,
        *,
        params: dict[str, Any] | None = None,
        json_body: dict[str, Any] | None = None,
        timeout: int = 300,
        require_same: bool = True,
    ) -> Any:
        rel = _content_api_rel(content_rel_path)
        refreshed = False
        while True:
            rt = self._current_runtime_for_proxy(require_same=require_same)
            conn = rt.get("connectionInfo") or {}
            base_url = str(conn.get("url") or "").rstrip("/")
            token = str(conn.get("token") or "")
            url = f"{base_url}/api/contents/{rel}"
            headers = {
                "X-Colab-Runtime-Proxy-Token": token,
                "X-Colab-Client-Agent": "vscode",
            }
            resp = self._http(method, url, params=params, json=json_body, headers=headers, timeout=timeout)
            status = _extract_status_code(resp)
            if status in (401, 403) and not refreshed:
                refreshed = True
                self.refresh_runtime(require_same=require_same)
                continue
            if status in (404, 410):
                state = load_state(self.state_path)
                expected = str(rt.get("name") or (state.runtime_name if state else ""))
                if method.upper() == "GET" and status == 404:
                    runtimes = self.list_runtimes()
                    if self._find_runtime(runtimes, expected) is not None:
                        resp.raise_for_status()
                raise RuntimeExpiredError(
                    f"Colab runtime {expected} returned HTTP {status}",
                    expected_runtime=expected,
                    reason=f"http_{status}",
                )
            resp.raise_for_status()
            return resp

    def ensure_session(self, runtime_name: str) -> str:
        try:
            res = self._call(
                "create_session",
                {"parent": runtime_name, "sessionId": self.session_id},
                60,
            )
            return str(res["name"])
        except Exception as exc:
            if _is_gone_error(exc):
                raise RuntimeExpiredError(
                    f"Colab runtime {runtime_name} session failed: {exc}",
                    expected_runtime=runtime_name,
                    reason="session_gone",
                ) from exc
            raise

    def exec_code(self, code: str, *, require_same: bool = True, timeout: int = 300) -> str:
        rt = self.ensure_runtime(require_same=require_same)
        runtime_name = str(rt.get("name") or "")
        sess_name = self.ensure_session(runtime_name)
        try:
            res = self._call("execute_code", {"session": sess_name, "code": code}, timeout)
        except Exception as exc:
            if _is_gone_error(exc):
                raise RuntimeExpiredError(
                    f"Colab runtime {runtime_name} expired during execute_code: {exc}",
                    expected_runtime=runtime_name,
                    reason="execute_code_gone",
                ) from exc
            raise
        parts = []
        for key in ("stdout", "stderr"):
            if res.get(key):
                parts.append(str(res[key]))
        if res.get("error"):
            err_text = str(res["error"])
            if _is_gone_error(RuntimeError(err_text)):
                raise RuntimeExpiredError(
                    f"Colab runtime {runtime_name} reported error: {err_text}",
                    expected_runtime=runtime_name,
                    reason="execute_code_error_gone",
                )
            parts.append(f"ERROR: {err_text}")
        if not parts:
            parts.append(json.dumps(res, indent=2))
        return "\n".join(parts)

    def upload_chunked(
        self,
        local_path: Path,
        remote_content_path: str,
        *,
        expected_sha256: str | None = None,
        chunk_bytes: int = 24 << 20,
        max_workers: int = 4,
        require_same: bool = True,
    ) -> str:
        rel = _content_api_rel(remote_content_path)
        fs_dst = _fs_path_for_content_rel(rel)
        parent_dir = posixpath.dirname(fs_dst)
        chunk_dir_rel = f"content/.up_chunks_{uuid.uuid4().hex[:12]}"
        chunk_dir_fs = _fs_path_for_content_rel(chunk_dir_rel)
        self.exec_code(
            f"import pathlib\n"
            f"pathlib.Path({parent_dir!r}).mkdir(parents=True, exist_ok=True)\n"
            f"pathlib.Path({chunk_dir_fs!r}).mkdir(parents=True, exist_ok=True)\n"
            f"print('UPLOAD_DIRS_READY')\n",
            require_same=require_same,
            timeout=60,
        )
        raw = Path(local_path).read_bytes()
        if chunk_bytes <= 0:
            raise ValueError("chunk_bytes must be positive")
        parts = [
            (f"part_{i:04d}", raw[i * chunk_bytes : (i + 1) * chunk_bytes])
            for i in range(max(1, (len(raw) + chunk_bytes - 1) // chunk_bytes))
        ]

        def _put_part(item: tuple[str, bytes]) -> str:
            name, data = item
            payload = {
                "type": "file",
                "format": "base64",
                "content": base64.b64encode(data).decode("ascii"),
            }
            last_exc: Exception | None = None
            for attempt in range(4):
                try:
                    self._proxy_request(
                        "PUT",
                        f"{chunk_dir_rel}/{name}",
                        json_body=payload,
                        timeout=180,
                        require_same=require_same,
                    )
                    return name
                except RuntimeExpiredError:
                    raise
                except Exception as exc:
                    last_exc = exc
                    if attempt < 3:
                        self._sleep_fn(min(10.0, 2.0 * (attempt + 1)))
            raise RuntimeError(f"Failed uploading chunk {name}: {last_exc}")

        try:
            with ThreadPoolExecutor(max_workers=max(1, min(max_workers, len(parts)))) as pool:
                part_names = list(pool.map(_put_part, parts))
            assemble_code = (
                f"import hashlib, os, shutil\n"
                f"from pathlib import Path\n"
                f"dst = Path({fs_dst!r})\n"
                f"tmp = Path({fs_dst + '.part'!r})\n"
                f"chunk_dir = Path({chunk_dir_fs!r})\n"
                f"h = hashlib.sha256()\n"
                f"with tmp.open('wb') as out:\n"
                f"    for nm in {part_names!r}:\n"
                f"        src = chunk_dir / nm\n"
                f"        b = src.read_bytes()\n"
                f"        h.update(b)\n"
                f"        out.write(b)\n"
                f"        src.unlink(missing_ok=True)\n"
                f"got = h.hexdigest()\n"
                f"want = {expected_sha256!r}\n"
                f"if want and got != want:\n"
                f"    tmp.unlink(missing_ok=True)\n"
                f"    raise RuntimeError(f'SHA mismatch: {{got}} != {{want}}')\n"
                f"os.replace(tmp, dst)\n"
                f"shutil.rmtree(chunk_dir, ignore_errors=True)\n"
                f"import json; print(json.dumps({{'sha256': got, 'bytes': dst.stat().st_size}}))\n"
            )
            out = self.exec_code(assemble_code, require_same=require_same, timeout=180)
            return str(_last_json_payload(out)["sha256"])
        except Exception:
            try:
                self.exec_code(
                    f"import shutil; shutil.rmtree({chunk_dir_fs!r}, ignore_errors=True); print('CLEAN')",
                    require_same=require_same,
                    timeout=30,
                )
            except Exception:
                pass
            raise

    def download_file_atomic(
        self,
        remote_content_path: str,
        local_path: Path,
        *,
        expected_sha256: str | None = None,
        require_same: bool = True,
    ) -> Path:
        resp = self._proxy_request(
            "GET",
            remote_content_path,
            params={"content": "1", "format": "base64"},
            timeout=300,
            require_same=require_same,
        )
        data = resp.json()
        content = data.get("content")
        if isinstance(content, str) and data.get("format") in (None, "base64"):
            raw = base64.b64decode(content)
        else:
            abs_remote = "/" + remote_content_path.lstrip("/")
            raw_b64 = (
                self.exec_code(
                    f"import base64; from pathlib import Path; "
                    f"print(base64.b64encode(Path({abs_remote!r}).read_bytes()).decode('ascii'))",
                    timeout=120,
                    require_same=require_same,
                )
                .strip()
                .splitlines()[-1]
            )
            raw = base64.b64decode(raw_b64)
        if expected_sha256:
            got = hashlib.sha256(raw).hexdigest()
            if got != expected_sha256:
                raise RuntimeError(f"SHA mismatch downloading {remote_content_path}: {got} != {expected_sha256}")
        dest = Path(local_path)
        dest.parent.mkdir(parents=True, exist_ok=True)
        tmp = dest.with_suffix(dest.suffix + ".part")
        tmp.write_bytes(raw)
        os.replace(tmp, dest)
        return dest

    def sync_remote_files(
        self,
        remote_dir: str,
        local_dir: Path,
        *,
        suffix: str = ".json",
        require_same: bool = True,
    ) -> list[Path]:
        listing_code = (
            f"import json\n"
            f"from pathlib import Path\n"
            f"root = Path({remote_dir!r})\n"
            f"out = {{}}\n"
            f"if root.is_dir():\n"
            f"    for p in sorted(root.iterdir()):\n"
            f"        if p.is_file() and p.name.endswith({suffix!r}):\n"
            f"            out[p.name] = p.stat().st_size\n"
            f"print(json.dumps(out))\n"
        )
        remote_files = _last_json_payload(self.exec_code(listing_code, require_same=require_same, timeout=60))
        dest_dir = Path(local_dir)
        dest_dir.mkdir(parents=True, exist_ok=True)
        downloaded: list[Path] = []
        for name, size in sorted(remote_files.items()):
            local_target = dest_dir / name
            if local_target.is_file() and local_target.stat().st_size == int(size):
                continue
            remote_rel = posixpath.join(remote_dir.lstrip("/"), name)
            downloaded.append(self.download_file_atomic(remote_rel, local_target, require_same=require_same))
        return downloaded

    def sync_complete_checkpoints(
        self,
        remote_ckpt_root: str,
        local_ckpt_root: Path,
        *,
        require_same: bool = True,
    ) -> list[str]:
        code = (
            f"import json\n"
            f"from pathlib import Path\n"
            f"root = Path({remote_ckpt_root!r})\n"
            f"found = {{}}\n"
            f"if root.is_dir():\n"
            f"    for d in sorted(root.iterdir()):\n"
            f"        if d.is_dir() and d.name.startswith('ckpt-') and (d / 'COMPLETE').is_file():\n"
            f"            found[d.name] = {{\n"
            f"                p.relative_to(d).as_posix(): p.stat().st_size\n"
            f"                for p in sorted(d.rglob('*')) if p.is_file()\n"
            f"            }}\n"
            f"print(json.dumps(found))\n"
        )
        remote_ckpts = _last_json_payload(self.exec_code(code, require_same=require_same, timeout=60))
        local_root = Path(local_ckpt_root)
        local_root.mkdir(parents=True, exist_ok=True)
        synced: list[str] = []
        for name, files in sorted(remote_ckpts.items()):
            if not _CKPT_RE.match(name) or COMPLETE_MARKER not in files:
                continue
            local_dir = local_root / name
            if (local_dir / COMPLETE_MARKER).is_file() and all(
                (local_dir / rel).is_file() and (local_dir / rel).stat().st_size == int(size)
                for rel, size in files.items()
            ):
                continue
            ordered = [rel for rel in sorted(files) if rel != COMPLETE_MARKER] + [COMPLETE_MARKER]
            for rel in ordered:
                remote_rel = posixpath.join(remote_ckpt_root.lstrip("/"), name, rel)
                self.download_file_atomic(remote_rel, local_dir / rel, require_same=require_same)
            synced.append(name)
        return synced

    def restore_newest_checkpoint(
        self,
        local_ckpt_root: Path,
        remote_ckpt_root: str,
        *,
        require_same: bool = True,
    ) -> str | None:
        local_root = Path(local_ckpt_root)
        if not local_root.is_dir():
            return None
        complete = sorted(
            (int(m.group(1)), d)
            for d in local_root.iterdir()
            if d.is_dir() and (m := _CKPT_RE.match(d.name)) and (d / COMPLETE_MARKER).is_file()
        )
        if not complete:
            return None
        _, newest_dir = complete[-1]
        rels = sorted(p.relative_to(newest_dir).as_posix() for p in newest_dir.rglob("*") if p.is_file())
        ordered = [r for r in rels if r != COMPLETE_MARKER] + [COMPLETE_MARKER]
        for rel in ordered:
            src = newest_dir / rel
            remote_rel = posixpath.join(remote_ckpt_root.lstrip("/"), newest_dir.name, rel)
            self.upload_chunked(
                src,
                remote_rel,
                expected_sha256=_sha256_file(src),
                require_same=require_same,
            )
        return newest_dir.name

    def cache_remote_binary(
        self,
        remote_path: str,
        cache_dir: Path,
        cache_key: str,
        *,
        require_same: bool = True,
    ) -> Path:
        key_dir = Path(cache_dir) / cache_key
        key_dir.mkdir(parents=True, exist_ok=True)
        remote_tmp = f"/content/.bin_cache_{uuid.uuid4().hex[:10]}"
        pack_code = (
            f"import hashlib, json, shutil, subprocess\n"
            f"from pathlib import Path\n"
            f"src = Path({remote_path!r})\n"
            f"assert src.is_file(), f'Missing remote binary: {{src}}'\n"
            f"h = hashlib.sha256()\n"
            f"with src.open('rb') as fh:\n"
            f"    for chunk in iter(lambda: fh.read(1 << 20), b''):\n"
            f"        h.update(chunk)\n"
            f"raw_sha = h.hexdigest()\n"
            f"if shutil.which('zstd'):\n"
            f"    ext = '.zst'\n"
            f"    out = Path({remote_tmp!r} + ext)\n"
            f"    subprocess.check_call(['zstd', '-q', '-f', '-3', '-T0', str(src), '-o', str(out)])\n"
            f"else:\n"
            f"    import gzip\n"
            f"    ext = '.gz'\n"
            f"    out = Path({remote_tmp!r} + ext)\n"
            f"    with src.open('rb') as fin, gzip.open(out, 'wb', compresslevel=3) as fout:\n"
            f"        shutil.copyfileobj(fin, fout)\n"
            f"ch = hashlib.sha256()\n"
            f"with out.open('rb') as fh:\n"
            f"    for chunk in iter(lambda: fh.read(1 << 20), b''):\n"
            f"        ch.update(chunk)\n"
            f"print(json.dumps({{'remote': str(out), 'ext': ext, 'raw_sha256': raw_sha, 'raw_bytes': src.stat().st_size, 'archive_sha256': ch.hexdigest(), 'archive_bytes': out.stat().st_size}}))\n"
        )
        meta = _last_json_payload(self.exec_code(pack_code, require_same=require_same, timeout=300))
        archive_name = f"binary{meta['ext']}"
        local_archive = key_dir / archive_name
        try:
            self.download_file_atomic(
                str(meta["remote"]).lstrip("/"),
                local_archive,
                expected_sha256=str(meta["archive_sha256"]),
                require_same=require_same,
            )
            _write_json_atomic(
                key_dir / "meta.json",
                {
                    "cache_key": cache_key,
                    "archive": archive_name,
                    "ext": meta["ext"],
                    "raw_sha256": meta["raw_sha256"],
                    "raw_bytes": meta["raw_bytes"],
                    "archive_sha256": meta["archive_sha256"],
                    "archive_bytes": meta["archive_bytes"],
                },
            )
            return local_archive
        finally:
            try:
                self.exec_code(
                    f"from pathlib import Path; Path({meta['remote']!r}).unlink(missing_ok=True); print('CLEAN')",
                    require_same=require_same,
                    timeout=30,
                )
            except Exception:
                pass

    def restore_cached_binary(
        self,
        cache_dir: Path,
        cache_key: str,
        remote_path: str,
        *,
        require_same: bool = True,
    ) -> bool:
        key_dir = Path(cache_dir) / cache_key
        meta_path = key_dir / "meta.json"
        if not meta_path.is_file():
            return False
        meta = json.loads(meta_path.read_text(encoding="utf-8"))
        local_archive = key_dir / str(meta["archive"])
        if not local_archive.is_file():
            return False
        remote_archive = f"/content/.bin_restore_{uuid.uuid4().hex[:10]}{meta['ext']}"
        self.upload_chunked(
            local_archive,
            remote_archive.lstrip("/"),
            expected_sha256=str(meta["archive_sha256"]),
            require_same=require_same,
        )
        unpack_code = (
            f"import gzip, hashlib, os, shutil, stat, subprocess\n"
            f"from pathlib import Path\n"
            f"arch = Path({remote_archive!r})\n"
            f"dst = Path({remote_path!r})\n"
            f"dst.parent.mkdir(parents=True, exist_ok=True)\n"
            f"tmp = dst.with_suffix(dst.suffix + '.part')\n"
            f"try:\n"
            f"    if {meta['ext']!r} == '.zst':\n"
            f"        if not shutil.which('zstd'):\n"
            f"            subprocess.check_call(['apt-get', 'update', '-qq'])\n"
            f"            subprocess.check_call(['apt-get', 'install', '-y', '-qq', 'zstd'])\n"
            f"        subprocess.check_call(['zstd', '-d', '-q', '-f', str(arch), '-o', str(tmp)])\n"
            f"    else:\n"
            f"        with gzip.open(arch, 'rb') as fin, tmp.open('wb') as fout:\n"
            f"            shutil.copyfileobj(fin, fout)\n"
            f"    h = hashlib.sha256()\n"
            f"    with tmp.open('rb') as fh:\n"
            f"        for chunk in iter(lambda: fh.read(1 << 20), b''):\n"
            f"            h.update(chunk)\n"
            f"    got = h.hexdigest()\n"
            f"    assert got == {meta['raw_sha256']!r}, f'Restored binary SHA mismatch: {{got}}'\n"
            f"    tmp.chmod(tmp.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)\n"
            f"    os.replace(tmp, dst)\n"
            f"    print('RESTORED_OK')\n"
            f"finally:\n"
            f"    arch.unlink(missing_ok=True)\n"
            f"    tmp.unlink(missing_ok=True)\n"
        )
        self.exec_code(unpack_code, require_same=require_same, timeout=180)
        return True


def watch_until_done(
    poll_fn: Callable[[], tuple[bool, Any]],
    *,
    sync_fn: Callable[[], Any] | None = None,
    interval_s: float = 90.0,
    max_polls: int | None = None,
    sleep_fn: Callable[[float], None] = time.sleep,
) -> Any:
    polls = 0
    while True:
        polls += 1
        if sync_fn is not None:
            sync_fn()
        done, result = poll_fn()
        if done:
            return result
        if max_polls is not None and polls >= max_polls:
            raise TimeoutError(f"watch_until_done exceeded max_polls={max_polls}")
        sleep_fn(interval_s)


def run_with_expiry_recovery(
    run_once_fn: Callable[[int], Any],
    recover_fn: Callable[[int, RuntimeExpiredError], Any],
    *,
    max_recoveries: int = 2,
) -> Any:
    attempt = 0
    while True:
        try:
            return run_once_fn(attempt)
        except RuntimeExpiredError as exc:
            if attempt >= max_recoveries:
                raise
            attempt += 1
            recover_fn(attempt, exc)
