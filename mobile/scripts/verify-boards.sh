#!/usr/bin/env bash
# Put boards beside the app, one pair per board, for a side-by-side check.
#
#   mobile/scripts/verify-boards.sh <outdir> <Board>...
#   mobile/scripts/verify-boards.sh --pair <board.png> <app.png> <out.png>
#   mobile/scripts/verify-boards.sh --pairs <ios|android> <Board>...
#
# The first form renders each light board at full height (`cargo xtask design render`) to
# `<outdir>/<Board>.board.png`, and leaves `<outdir>/<Board>.app.png` for the simulator shot.
# `<outdir>/index.html` shows each pair side by side; a missing shot reads "no app shot yet".
# Where an app shot already exists it also writes `<outdir>/<Board>.pair.png`.
#
# `--pair` writes one composite PNG: the board on the left, the app on the right, scaled to the
# same height with a thin label above each, the whole image halved (`pair-image.py`, in the
# headless Chrome the design render uses; `CENTRAID_CHROME` names it). One image to read, not two.
#
# `--pairs` does that for the audit shots: `design/audit/<platform>/<Board>.mock.png` and
# `.app.png` become `design/audit/<platform>/<Board>.pair.png`, for the boards listed only.
#
# The app shot comes from the seeded demo world. Once per build:
#
#   mobile/scripts/reseed-sim.sh <udid> <Centraid.app>
#
# reinstalls the app, seeds the demo vault (`demo-vault.sh ios`), enrols Face ID and launches it
# with the demo seed. To relaunch without reseeding, hand a DEBUG build the same seed:
#
#   SIMCTL_CHILD_CENTRAID_DEV_SEED=<the CENTRAID_DEMO_SEED line demo-vault.sh prints> \
#     xcrun simctl launch --terminate-running-process <udid> dev.centraid.Centraid
#
# Then, on the screen a board draws:
#
#   xcrun simctl io <udid> screenshot <outdir>/<Board>.app.png
set -euo pipefail

usage="usage: verify-boards.sh <outdir> <Board>... | --pair <board.png> <app.png> <out.png> | --pairs <ios|android> <Board>..."
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
case "${1:-}" in
  --pair)
    [ "$#" -eq 4 ] || { echo "$usage" >&2; exit 2; }
    python3 "$here/pair-image.py" "$2" "$3" "$4"
    exit 0
    ;;
  --pairs)
    [ "$#" -ge 3 ] || { echo "$usage" >&2; exit 2; }
    platform="$2"
    shift 2
    for board in "$@"; do
      board="${board%.dc.html}"
      dir="$root/design/audit/$platform"
      python3 "$here/pair-image.py" "$dir/$board.mock.png" "$dir/$board.app.png" "$dir/$board.pair.png"
      echo "==> $dir/$board.pair.png"
    done
    exit 0
    ;;
esac
if [ "$#" -lt 2 ]; then
  echo "$usage" >&2
  exit 2
fi
out="$1"
shift
mkdir -p -- "$out"
out="$(cd -- "$out" && pwd -P)"

(cd "$root" && cargo xtask design render --only "$@")
for board in "$@"; do
  board="${board%.dc.html}"
  cp "$root/target/design-render/$board.png" "$out/$board.board.png"
  if [ -f "$out/$board.app.png" ]; then
    python3 "$here/pair-image.py" "$out/$board.board.png" "$out/$board.app.png" "$out/$board.pair.png"
  fi
done

{
  cat <<'HTML'
<!doctype html>
<meta charset="utf-8">
<title>Boards and app</title>
<style>
body{margin:24px;font:14px system-ui,sans-serif;background:#f4f3f0;color:#1c1b19}
section{margin:0 0 40px}
h2{font-size:16px;margin:0 0 8px}
.pair{display:flex;gap:24px;align-items:flex-start}
figure{margin:0}
figcaption{color:#6b6860;margin:0 0 6px}
img{width:390px;border:1px solid #d8d5cd;background:#fff}
.missing{width:390px;height:120px;display:flex;align-items:center;justify-content:center;border:1px dashed #b8b4aa;color:#6b6860}
</style>
HTML
  for board in "$@"; do
    board="${board%.dc.html}"
    printf '<section><h2>%s</h2><div class="pair">' "$board"
    printf '<figure><figcaption>Board</figcaption><img src="%s.board.png" alt=""></figure>' "$board"
    printf '<figure><figcaption>App</figcaption><img src="%s.app.png" alt="" onerror="this.outerHTML=%s"></figure>' \
      "$board" "'<div class=missing>no app shot yet</div>'"
    printf '</div></section>\n'
  done
} > "$out/index.html"

echo "==> $out/index.html"
for board in "$@"; do
  echo "    app shot slot: $out/${board%.dc.html}.app.png"
done
