#!/usr/bin/env python3
"""Rank how far an app screenshot is from its board: a sorter, not a gate.

    score-board.py <board.png> <app.png> [--width 130] [--band 12] [--bands]

Both images are resized to the same width with `sips` (macOS; a small width blurs away sub-pixel
text and font differences) and compared top-aligned in bands of --band rows over the app's
height, less the bottom bar. A band scores the mean absolute RGB difference, 0 (same) to 100
(opposite). Prints `mean<TAB>worst band<TAB>worst band's y in pt`; --bands prints every band.
A flat score is a layout shift; a spike is a local difference. Standard library only.
"""
import argparse
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

BOTTOM_BAR = 0.13


def load(png: str, width: int) -> tuple[int, int, list[list[tuple[int, int, int]]]]:
    with tempfile.TemporaryDirectory() as d:
        bmp = Path(d) / "x.bmp"
        subprocess.run(["sips", "--resampleWidth", str(width), "-s", "format", "bmp", str(png), "--out", str(bmp)],
                       check=True, capture_output=True)
        b = bmp.read_bytes()
    off = struct.unpack_from("<I", b, 10)[0]
    w, h = struct.unpack_from("<ii", b, 18)
    bpp = struct.unpack_from("<H", b, 28)[0] // 8
    top_down = h < 0
    h = abs(h)
    stride = (w * bpp + 3) & ~3
    rows = []
    for y in range(h):
        base = off + (y if top_down else h - 1 - y) * stride
        rows.append([(b[base + x * bpp + 2], b[base + x * bpp + 1], b[base + x * bpp]) for x in range(w)])
    return w, h, rows


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("board")
    ap.add_argument("app")
    ap.add_argument("--width", type=int, default=130)
    ap.add_argument("--band", type=int, default=12)
    ap.add_argument("--bands", action="store_true")
    a = ap.parse_args()
    _, h1, r1 = load(a.board, a.width)
    _, h2, r2 = load(a.app, a.width)
    h = min(h1, int(h2 * (1 - BOTTOM_BAR)))
    bands = []
    for y0 in range(0, h, a.band):
        s = n = 0
        for y in range(y0, min(y0 + a.band, h)):
            for p, q in zip(r1[y], r2[y]):
                s += abs(p[0] - q[0]) + abs(p[1] - q[1]) + abs(p[2] - q[2])
                n += 3
        bands.append((y0 * 390 // a.width, s / n / 255 * 100))
    if not bands:
        sys.exit("nothing to compare")
    mean = sum(s for _, s in bands) / len(bands)
    worst_y, worst = max(bands, key=lambda b: b[1])
    if a.bands:
        for y, s in bands:
            print(f"y {y:4d}pt  {s:5.1f} {'#' * int(s * 2)}")
    print(f"{mean:.1f}\t{worst:.1f}\t{worst_y}")


main()
