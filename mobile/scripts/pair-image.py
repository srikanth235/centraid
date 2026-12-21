#!/usr/bin/env python3
"""Write one side-by-side PNG: the board on the left, the app on the right, at the same height,
a thin label above each, the whole image halved. Uses the headless Chrome the design render
uses (`CENTRAID_CHROME`, then Chrome or Chromium on PATH, then the macOS app); standard library only.

    pair-image.py <board.png> <app.png> <out.png>
"""
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

PAD, GAP, LABEL = 16, 24, 28


def chrome() -> str:
    env = os.environ.get("CENTRAID_CHROME")
    if env:
        return env
    for name in ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser"):
        found = shutil.which(name)
        if found:
            return found
    mac = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
    if Path(mac).is_file():
        return mac
    sys.exit("no Chrome or Chromium found; install one or set CENTRAID_CHROME to its binary")


def size(path: Path) -> tuple[int, int]:
    head = Path(path).read_bytes()[:24]
    if head[:8] != b"\x89PNG\r\n\x1a\n":
        sys.exit(f"{path}: not a PNG")
    width, height = struct.unpack(">II", head[16:24])
    return width, height


def main() -> None:
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    board, app, out = (Path(a).resolve() for a in sys.argv[1:])
    (bw, bh), (aw, ah) = size(board), size(app)
    h = max(bh, ah)
    bw, aw = round(bw * h / bh), round(aw * h / ah)
    width = PAD * 2 + bw + GAP + aw
    height = PAD * 2 + LABEL + h
    tmp = Path(tempfile.mkdtemp(prefix="pair-image-"))
    try:
        page = tmp / "pair.html"
        page.write_text(
            f"""<!doctype html><meta charset="utf-8"><style>
html,body{{margin:0;background:#fff}}
body{{padding:{PAD}px;display:flex;gap:{GAP}px;font:600 20px/{LABEL}px system-ui,sans-serif;color:#555}}
div{{width:max-content}}
img{{display:block;height:{h}px;border:0}}
</style><div>Board<img src="{board.as_uri()}"></div><div>App<img src="{app.as_uri()}"></div>""",
            encoding="utf-8",
        )
        if out.exists():
            out.unlink()
        out.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [chrome(), "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
             "--no-default-browser-check", "--virtual-time-budget=3000",
             f"--user-data-dir={tmp / 'profile'}", "--force-device-scale-factor=0.5",
             f"--window-size={width},{height}", f"--screenshot={out}", page.as_uri()],
            check=True, capture_output=True,
        )
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    if not out.exists():
        sys.exit(f"Chrome wrote no {out}")


main()
