"""Run the committed CUDA evaluator on the private validation split. No training or promotion."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request

DATASET = "https://huggingface.co/datasets/srikanth235/centraid-assist-data/resolve"
INPUTS = "val.inputs.jsonl.zst"
GOLD = "val.jsonl.zst"
RUSTUP = {
    "url": "https://static.rust-lang.org/rustup/archive/1.29.4/x86_64-unknown-linux-gnu/rustup-init",
    "sha256": "dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13",
}


def require_gpu() -> None:
    result = subprocess.run(["nvidia-smi", "-L"], check=True, stdout=subprocess.PIPE, encoding="utf-8")
    if not any(line.startswith("GPU ") for line in result.stdout.splitlines()):
        sys.exit("nvidia-smi did not list a GPU")


def fetch(url: str, dest: Path, token: str | None = None) -> None:
    request = urllib.request.Request(url)
    if token:
        # A redirect to a signed download URL must not carry the dataset credential.
        request.add_unredirected_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(request, timeout=120) as reply, dest.open("wb") as out:
        shutil.copyfileobj(reply, out)


def verify(path: Path, digest: str) -> None:
    with path.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != digest:
            sys.exit(f"{path.name} does not match its pinned SHA-256")


def download(spec: dict, dest: Path) -> Path:
    fetch(spec["url"], dest)
    verify(dest, spec["sha256"])
    return dest


def build_evaluator(archive: Path, build: Path) -> Path:
    subprocess.run(["tar", "-xzf", archive, "-C", build], check=True)
    if not shutil.which("cargo"):
        installer = download(RUSTUP, build / "rustup-init")
        installer.chmod(0o700)
        subprocess.run([installer, "-y", "--profile", "minimal"], cwd=build, check=True)
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "-p", "centraid-assist-eval", "--features", "cuda", "--bin", "assist-eval"],
        cwd=build, check=True,
    )
    return build / "target/release/assist-eval"


def hf_token() -> str:
    from kaggle_secrets import UserSecretsClient

    try:
        return UserSecretsClient().get_secret("HF_TOKEN")
    except Exception as error:  # The secret client may quote credentials in an error.
        sys.exit(f"Cannot read the Kaggle secret HF_TOKEN ({type(error).__name__})")


def unpack_checked(source: Path, expected: str) -> Path:
    import blake3
    import zstandard

    with source.open("rb") as compressed:
        if hashlib.file_digest(compressed, blake3.blake3).hexdigest() != expected:
            sys.exit(f"{source.name} does not match its pinned BLAKE3 digest")
        compressed.seek(0)
        dest = source.with_suffix("")
        with zstandard.ZstdDecompressor().stream_reader(compressed) as reader, dest.open("wb") as output:
            shutil.copyfileobj(reader, output)
    return dest


def evaluate(inp: Path, work: Path, out: Path) -> None:
    kit = json.loads((inp / "kit.json").read_text(encoding="utf-8"))
    archive = inp / "src.tar.gz"
    verify(archive, kit["source_sha256"])
    build = work / "build"
    build.mkdir()
    binary = build_evaluator(archive, build)
    model = json.loads((build / "crates/assist/model.json").read_text(encoding="utf-8"))["current"]
    base = download(model["base"], work / "base.gguf")
    projector = download(model["mmproj"], work / "mmproj.gguf")
    predictions = work / "predictions.jsonl"
    predict = [binary, "predict", "--model", base, "--mmproj", projector, "--out", predictions]
    if adapter := kit.get("adapter"):
        if "url" in adapter:
            weights = download(adapter, work / "adapter.gguf")
        else:
            weights = inp / "adapter.gguf"
            verify(weights, adapter["sha256"])
        predict.extend(["--adapter", weights])

    url = f"{DATASET}/{urllib.parse.quote(kit['tag'], safe='')}"
    token = hf_token()
    manifest = work / "manifest.json"
    fetch(f"{url}/manifest.json", manifest, token)
    digests = json.loads(manifest.read_text(encoding="utf-8"))["file_blake3"]
    for name in (INPUTS, GOLD):
        if digests.get(name) != kit["file_blake3"][name]:
            sys.exit(f"Dataset manifest does not match the pin for {name}")

    def validation_file(name: str) -> Path:
        path = work / name
        fetch(f"{url}/{name}", path, token)
        return unpack_checked(path, digests[name])

    # Gold does not enter the workspace until blind predictions have finished.
    subprocess.run([*predict, "--inputs", validation_file(INPUTS)], check=True)
    subprocess.run(
        [binary, "score", "--pred", predictions, "--gold", validation_file(GOLD), "--out", out / "report.json"],
        check=True, stdout=subprocess.DEVNULL,
    )
    shutil.copyfile(inp / "kit.json", out / "kit.json")


def main() -> None:
    kits = list(Path("/kaggle/input").rglob("kit.json"))
    if len(kits) != 1:
        sys.exit("Attach exactly one private centraid-assist-eval-input kit")
    os.environ["PATH"] = f"/usr/local/cuda/bin:{Path.home()}/.cargo/bin:{os.environ['PATH']}"
    require_gpu()
    scratch = Path("/kaggle/temp")
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        evaluate(kits[0].parent, Path(tmp), Path("/kaggle/working"))


if __name__ == "__main__":
    main()
