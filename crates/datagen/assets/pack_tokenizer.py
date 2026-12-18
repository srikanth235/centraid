"""Pack the pinned Qwen BPE vocabulary for offline Rust use."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

SHA256 = "5f9e4d4901a92b997e463c1f46055088b6cca5ca61a6522d1b9f64c4bb81cb42"

def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("tokenizer", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    source = args.tokenizer.read_bytes()
    if hashlib.sha256(source).hexdigest() != SHA256:
        raise ValueError("tokenizer.json does not match the reviewed revision")
    data = json.loads(source)
    vocab = data["model"].pop("vocab")
    entries = [None] * len(vocab)
    for word, index in vocab.items():
        entries[index] = word
    previous = -1
    for pair in data["model"].pop("merges"):
        left, right = pair.split(" ") if isinstance(pair, str) else pair
        index = vocab[left + right]
        if index <= previous:
            raise ValueError("merge rank cannot be reconstructed from vocabulary order")
        entries[index] = [vocab[left], vocab[right]]
        previous = index
    data["table"] = entries
    payload = json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode()
    args.output.write_bytes(subprocess.run(["zstd", "-q", "-19", "-c"], input=payload, capture_output=True, check=True).stdout)

if __name__ == "__main__":
    main()
