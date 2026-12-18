"""The Kaggle kernel that SCORES a model: nothing trains here.

It fetches the stock base GGUF by its pinned URL and sha256, an optional adapter, and the val split of one data version
by tag and by the hash its manifest records; builds `assist-eval` with CUDA llama.cpp; replays the reference calls (the
precondition: the set must replay to 100% or nothing is scored); scores; writes the report. The first intended run is
the baseline: the stock model, no adapter.

Input: the private dataset `centraid-assist-eval-input` (make_bundle.sh): `src.tar.gz` (the repository at one commit),
`kit.json`, and an adapter file when the kit names one by `input`. The data version is private: the kernel reads it from
the Hugging Face dataset with a Kaggle secret `HF_TOKEN` (attach it to the kernel by hand; it is read here and never
written to any file or log).
Output (/kaggle/working): report.json, summary.txt, shard-*.sessions.jsonl and shard-*.config.json, kit.json, run.log,
log-*.txt. A shard that stops runs again with the same output directory: `--resume` skips what its file holds.
"""
import glob
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import urllib.request

OUT = "/kaggle/working"
BUILD = "/kaggle/temp/build"
DATA = "/kaggle/temp/data"
VAL = "data/val.jsonl.zst"
RUSTUP = {
    "url": "https://static.rust-lang.org/rustup/archive/1.29.4/x86_64-unknown-linux-gnu/rustup-init",
    "sha256": "dd881cd289f588cae10e098b675fe77e2dc66cba7246a2ef2381f33a0f363c13",
}


def say(*parts: object) -> None:
    line = " ".join(str(p) for p in parts)
    print(line, flush=True)
    try:
        with open(os.path.join(OUT, "run.log"), "a", encoding="utf-8") as log:
            log.write(line + "\n")
    except OSError:
        pass


def gpu_count() -> int:
    result = subprocess.run(["nvidia-smi", "-L"], check=True, stdout=subprocess.PIPE, encoding="utf-8")
    gpus = [line for line in result.stdout.splitlines() if line.startswith("GPU ")]
    if not gpus:
        sys.exit("nvidia-smi did not list a GPU")
    say(*gpus)
    return len(gpus)


def build_evaluator(inp: str) -> None:
    os.makedirs(BUILD, exist_ok=True)
    subprocess.run(["tar", "-xzf", os.path.join(inp, "src.tar.gz"), "-C", BUILD], check=True)
    if not shutil.which("cargo"):
        with tempfile.TemporaryDirectory() as tmp:
            installer = Path(tmp) / "rustup-init"
            fetch_checked(RUSTUP, installer, inp)
            installer.chmod(0o700)
            subprocess.run([installer, "-y", "--profile", "minimal"], check=True)
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "-p", "centraid-assist-eval", "--features", "cuda", "--bin", "assist-eval"],
        cwd=BUILD, check=True,
    )


def sha256_file(path: str | Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def blake3_bytes(data: bytes) -> str:
    import blake3  # pip install blake3: the hash the manifest uses

    return blake3.blake3(data).hexdigest()


def check_manifest_pin(manifest: dict, pin: str) -> str | None:
    """The val file the kit pins is the one the manifest at the tag describes. Returns None, or what is wrong."""
    entry = (manifest.get("files") or {}).get(VAL)
    if entry is None:
        return f"the manifest has no {VAL}"
    if entry.get("blake3") != pin:
        return f"the manifest's {VAL} is blake3 {entry.get('blake3')}, the kit pins {pin}"
    return None


def fetch(url: str, dest: str | Path, token: str | None = None) -> None:
    request = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}"} if token else {})
    with urllib.request.urlopen(request) as reply, open(dest, "wb") as out:
        shutil.copyfileobj(reply, out)


def fetch_checked(spec: dict[str, str], dest: str | Path, inp: str) -> None:
    if "url" in spec:
        if not os.path.exists(dest):
            fetch(spec["url"], dest)
    else:
        shutil.copy(os.path.join(inp, spec["input"]), dest)
    got = sha256_file(dest)
    if got != spec["sha256"]:
        sys.exit(f"{os.path.basename(dest)} is not the file the kit pins: sha256 {got}, wanted {spec['sha256']}")
    say(os.path.basename(dest), "sha256", got)


def hf_token() -> str:
    try:
        from kaggle_secrets import UserSecretsClient

        return UserSecretsClient().get_secret("HF_TOKEN")
    except Exception as error:  # noqa: BLE001 - say why, never the token
        sys.exit(f"no Kaggle secret HF_TOKEN attached to this kernel ({type(error).__name__}): the data version is private")


def fetch_val(data: dict[str, str]) -> tuple[str, str]:
    """val of the data version at the tag, checked against its manifest and the kit's pin; plain JSONL and the worlds."""
    import zstandard

    base = f"https://huggingface.co/datasets/{data['repo']}/resolve/{data['tag']}"
    token = hf_token()
    os.makedirs(os.path.join(DATA, "worlds"), exist_ok=True)
    manifest_path = os.path.join(DATA, "manifest.json")
    fetch(f"{base}/manifest.json", manifest_path, token)
    manifest = json.loads(Path(manifest_path).read_text(encoding="utf-8"))
    wrong = check_manifest_pin(manifest, data["blake3"])
    if wrong:
        sys.exit(wrong)
    raw = os.path.join(DATA, "val.jsonl.zst")
    fetch(f"{base}/{VAL}", raw, token)
    blob = Path(raw).read_bytes()
    if blake3_bytes(blob) != data["blake3"]:
        sys.exit("the downloaded val file does not match the hash its manifest records")
    say("val", data["tag"], "blake3", data["blake3"], "sha256", hashlib.sha256(blob).hexdigest())
    with zstandard.ZstdDecompressor().stream_reader(blob) as reader:
        text = reader.read().decode("utf-8")
    val = os.path.join(DATA, "val.jsonl")
    Path(val).write_text(text, encoding="utf-8")
    worlds = sorted({json.loads(line)["world"] for line in text.splitlines() if line.strip()})
    for world in worlds:
        fetch(f"{base}/worlds/val/{world}.json", os.path.join(DATA, "worlds", f"{world}.json"), token)
    say("val sessions", sum(1 for line in text.splitlines() if line.strip()), "worlds", len(worlds))
    return val, os.path.join(DATA, "worlds")


def find_input() -> str:
    hits = glob.glob("/kaggle/input/**/kit.json", recursive=True)
    if not hits:
        sys.exit("no kit.json under /kaggle/input: attach the dataset centraid-assist-eval-input to this kernel")
    return os.path.dirname(hits[0])


def main() -> None:
    inp = find_input()
    kit = json.loads((Path(inp) / "kit.json").read_text(encoding="utf-8"))
    shutil.copy(os.path.join(inp, "kit.json"), OUT)
    say("kit commit", kit["commit"])
    os.environ["PATH"] = "/usr/local/cuda/bin:" + os.path.expanduser("~/.cargo/bin") + ":" + os.environ["PATH"]
    gpus = gpu_count()
    for tool in ("nvcc", "cmake"):
        subprocess.run([tool, "--version"], check=True)
    # a stopped run's files, put beside the input as a dataset, are picked up by --resume
    for old in glob.glob(os.path.join(inp, "shard-*.sessions.jsonl")) + glob.glob(os.path.join(inp, "shard-*.config.json")):
        shutil.copy(old, OUT)

    gguf = os.path.join(OUT, "model.gguf")
    fetch_checked(kit["model"], gguf, inp)
    adapter = None
    if kit.get("adapter"):
        adapter = os.path.join(OUT, "adapter.gguf")
        fetch_checked(kit["adapter"], adapter, inp)

    val, worlds = fetch_val(kit["data"])

    if not os.path.exists(os.path.join(BUILD, "target/release/assist-eval")):
        build_evaluator(inp)
    binary = os.path.join(BUILD, "target/release/assist-eval")
    tools = ["--tools", kit["tools"]]
    grammar = ["--grammar", kit["grammar"]] if kit.get("grammar") else []  # absent: the phone's

    # THE PRECONDITION: the reference calls replay to 100% through the same runner and judge, or nothing is scored
    code = subprocess.run([binary, "replay", "--set", val, "--worlds", worlds, *tools], check=False).returncode
    if code != 0:
        sys.exit("the reference calls do not replay to the gold (listed above): no model was asked")

    shards = int(kit.get("shards", gpus))
    procs = []
    for k in range(shards):
        env = dict(os.environ, CUDA_VISIBLE_DEVICES=str(k % gpus))
        cmd = [binary, "--model", gguf, *tools, *grammar, "--gpu-layers", "999", "--threads", "2", "--resume",
               "--shard", f"{k}/{shards}", "--set", val, "--worlds", worlds, "--out", os.path.join(OUT, f"shard-{k}")]
        if adapter:
            cmd += ["--adapter", adapter]
        say("$", " ".join(cmd))
        with (Path(OUT) / f"log-{k}.txt").open("a", encoding="utf-8") as log:
            procs.append(subprocess.Popen(cmd, env=env, stdout=log, stderr=subprocess.STDOUT))
    codes = [p.wait() for p in procs]
    say("shard exit codes", codes)
    if any(codes):
        sys.exit(f"a shard failed: see log-*.txt ({codes})")

    # the report: every shard's sessions scored as one, under the settings their .config.json files agree on
    files = sorted(glob.glob(os.path.join(OUT, "shard-*.sessions.jsonl")))
    summary = Path(OUT) / "summary.txt"
    with summary.open("w", encoding="utf-8") as output:
        subprocess.run(
            [binary, "--rescore", *files, "--set", val, "--worlds", worlds, "--out", os.path.join(OUT, "report")],
            stdout=output, check=True,
        )
    print(summary.read_text(encoding="utf-8"))


if __name__ == "__main__":
    main()
