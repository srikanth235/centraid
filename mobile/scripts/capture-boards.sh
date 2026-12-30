#!/usr/bin/env bash
# Capture the app in the state each design board draws, and rank the boards by how far the app is
# from them.
#
#   mobile/scripts/capture-boards.sh <ios|android> <outdir> [Board...]
#
# With no board named, every board in design/board-rooms.toml whose `reach` is "launch" and whose
# `platforms` include this one. Per board it relaunches the debug app with the room, events and
# world the map names (iOS `CENTRAID_DEV_ROOM`, `CENTRAID_DEV_EVENTS`; Android `org.centraid.DEV_ROOM`,
# `org.centraid.DEV_EVENTS`), waits until four consecutive screenshots, a second apart, are identical (at most
# $CENTRAID_SETTLE_TRIES, default 40, and only after the app has reported its room and events open and, on Android, a labelled element of the app is on screen),
# screenshots it, writes `<outdir>/<Board>.pair.png` (pair-image.py) and scores it (score-board.py).
# `<outdir>/scores.tsv` holds board, mean, worst band, its y in pt, status; worst mean first. A board
# is left unscored, with its reason as the status, when it never settled, the core refused its room
# key (`key-refused`), its `{kind:title}` item is not in the vault, or its board image is missing.
# An event is a selector to tap, or `say:<words>`, which asks Chat a question and waits for the answer.
# A room key may hold `{kind:title}`: the id of the vault item of that kind and title, read from the
# staged vault with sqlite3.
#
# Setup stays outside, once per run:
#   - the debug app is built and installed on one booted simulator (iOS: `xcodebuild ... -destination
#     id=<udid>` then `xcrun simctl install`) or one running emulator or device (Android:
#     `./gradlew -Pcentraid.android=true :androidApp:installDebug`); the Rust core is current;
#   - $CENTRAID_SIMULATOR names the iOS simulator (default `booted`); $ANDROID_HOME locates adb;
#   - the boards are drawn to target/design-render/ (`cargo xtask design render`); missing ones are
#     drawn here for the boards asked for.
# $CENTRAID_DEV_OWNER=1 answers the phone's owner check for the run, so Locker's pages open and, on
# Android, can be captured. Only a debug build launched on the demo vault honours it.
# $CENTRAID_DEV_FAIL=read or =save makes a debug core refuse every read or save, for the error pages.
# The one thing done in the loop is a world change: when a board's `world` differs from the vault
# on the device, `demo-vault.sh` places that world (a seed in $outdir/.demo-<world>, which is
# deleted at the end), so boards are run demo first, then the rest.
set -euo pipefail

if [ "$#" -lt 2 ]; then
  echo "usage: capture-boards.sh <ios|android> <outdir> [Board...]" >&2
  exit 2
fi
platform="$1"
outdir="$2"
shift 2
case "$platform" in ios|android) ;; *) echo "error: platform is ios or android" >&2; exit 2 ;; esac

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
scripts="$root/mobile/scripts"
renders="$root/target/design-render"
tries="${CENTRAID_SETTLE_TRIES:-40}"
udid="${CENTRAID_SIMULATOR:-booted}"
adb="${ANDROID_HOME:-}/platform-tools/adb"
[ -x "$adb" ] || adb="$(command -v adb || echo adb)"
mkdir -p "$outdir"
outdir="$(cd "$outdir" && pwd -P)"

plan="$outdir/.plan.tsv"
python3 - "$root/design/board-rooms.toml" "$platform" "$@" > "$plan" <<'PY'
import sys, tomllib
table = tomllib.load(open(sys.argv[1], "rb"))
platform, wanted = sys.argv[2], sys.argv[3:]
for name in wanted:
    if name not in table:
        sys.exit(f"error: no board {name} in design/board-rooms.toml")
rows = []
for name, e in table.items():
    if wanted and name not in wanted:
        continue
    if e.get("reach") != "launch" or platform not in e.get("platforms", []):
        if wanted:
            print(f"skip {name}: {e.get('reach')}", file=sys.stderr)
        continue
    rows.append((e.get("world", "demo") != "demo", name, e["room"], ",".join(e.get("events", [])), e.get("world", "demo")))
for _, name, room, events, world in sorted(rows):
    print("\t".join([name, room, events or "-", world]))
PY

missing=()
while IFS=$'\t' read -r name _; do
  [ -f "$renders/$name.png" ] || missing+=("$name")
done < "$plan"
if [ "${#missing[@]}" -gt 0 ]; then
  (cd "$root" && cargo xtask design render --only "${missing[@]}" >/dev/null)
fi

shoot() {
  if [ "$platform" = ios ]; then
    xcrun simctl io "$udid" screenshot --type=png "$1" >/dev/null 2>&1
  else
    "$adb" exec-out screencap -p > "$1" </dev/null
  fi
}

seed=""
placed=""
place_world() {
  local world="$1" log
  log="$(CENTRAID_DEMO_WORLD="$world" CENTRAID_DEMO_DIR="$outdir/.demo-$world" CENTRAID_SIMULATOR="$udid" \
    "$scripts/demo-vault.sh" "$platform" 2>&1 </dev/null)" || { echo "$log" >&2; return 1; }
  seed="$(printf '%s\n' "$log" | sed -n 's/^CENTRAID_DEMO_SEED=//p')"
  placed="$world"
}

# `{kind:title}` in a room key is the id of the vault item of that kind and title, as the key writes it.
resolve_room() {
  local room="$1" db="$outdir/.demo-$placed/demo-vault/vault.db" kind title id
  while [[ "$room" =~ \{([a-z_]+):([^}]*)\} ]]; do
    kind="${BASH_REMATCH[1]}"
    title="${BASH_REMATCH[2]}"
    id="$(sqlite3 "$db" "select lower(hex(id)) from entity where kind = '$kind' and title = '${title//\'/\'\'}' and deleted_at is null order by created_at limit 1")"
    [ -n "$id" ] || return 1
    room="${room/\{$kind:$title\}/${id:0:8}-${id:8:4}-${id:12:4}-${id:16:4}-${id:20:12}}"
  done
  printf '%s\n' "$room"
}

ready_log="$outdir/.ready.log"
console_pid=""
trap '[ -z "$console_pid" ] || kill "$console_pid" 2>/dev/null || true' EXIT
launch() {
  local room="$1" events="$2"
  : > "$ready_log"
  if [ "$platform" = ios ]; then
    local -a env=(SIMCTL_CHILD_CENTRAID_DEV_SEED="$seed" SIMCTL_CHILD_CENTRAID_MOCK_MODEL=1)
    env+=(SIMCTL_CHILD_CENTRAID_DEV_ROOM="$room" SIMCTL_CHILD_CENTRAID_DEV_OWNER="${CENTRAID_DEV_OWNER:-0}")
    env+=(SIMCTL_CHILD_CENTRAID_DEV_FAIL="${CENTRAID_DEV_FAIL:-}")
    [ "$events" = - ] || env+=(SIMCTL_CHILD_CENTRAID_DEV_EVENTS="$events")
    [ -z "$console_pid" ] || kill "$console_pid" 2>/dev/null || true
    env "${env[@]}" xcrun simctl launch --console --terminate-running-process "$udid" org.centraid.Centraid > "$ready_log" 2>&1 &
    console_pid=$!
  else
    local -a extras=(--es org.centraid.DEV_SEED "$seed" --es org.centraid.MOCK_MODEL 1)
    extras+=(--es org.centraid.DEV_ROOM "$room" --es org.centraid.DEV_OWNER "${CENTRAID_DEV_OWNER:-0}")
    [ -z "${CENTRAID_DEV_FAIL:-}" ] || extras+=(--es org.centraid.DEV_FAIL "$CENTRAID_DEV_FAIL")
    [ "$events" = - ] || extras+=(--es org.centraid.DEV_EVENTS "'$events'")
    "$adb" logcat -c </dev/null
    "$adb" shell am start -S -n org.centraid/org.centraid.android.MainActivity "${extras[@]}" >/dev/null </dev/null
  fi
}

readies() {
  if [ "$platform" = ios ]; then
    grep -c centraid-dev-ready "$ready_log" || true
  else
    "$adb" logcat -d -s CentraidDev:I </dev/null | grep -c ready || true
  fi
}

# The app says each time its room and events are in (more than once if Home is rebuilt over them);
# settled is two identical frames in a row with no new report between them.
refused() {
  if [ "$platform" = ios ]; then
    grep -q centraid-dev-refused "$ready_log"
  else
    "$adb" logcat -d -s CentraidDev:I </dev/null | grep -q refused
  fi
}

# On Android the room is up once the screen holds a labelled element of the app (the launch mark has
# none). The old dump is deleted first: a stale one answers "found" for a screen that is long gone.
room_up() {
  [ "$platform" = ios ] && return 0
  "$adb" shell rm -f /sdcard/capture-ui.xml </dev/null
  "$adb" shell uiautomator dump /sdcard/capture-ui.xml </dev/null >/dev/null 2>&1 || return 1
  "$adb" shell cat /sdcard/capture-ui.xml </dev/null | grep 'package="org.centraid"' | grep -qE '(text|content-desc)="[^"]'
}

settle() {
  local out="$1" prev="$outdir/.prev.png" last=0 n i same=0
  rm -f "$prev"
  for ((i = 0; i < tries; i++)); do
    n="$(readies)"
    room_up || { sleep 1; continue; }
    shoot "$out"
    if [ "$n" -gt 0 ] && [ "$n" = "$last" ] && [ -f "$prev" ] && cmp -s "$out" "$prev"; then
      same=$((same + 1))
      [ "$same" -ge 3 ] && return 0
    else
      same=0
    fi
    last="$n"
    cp "$out" "$prev"
    sleep 1
  done
  return 1
}

: > "$outdir/.scores.tsv"
while IFS=$'\t' read -r name room events world; do
  if [ "$placed" != "$world" ]; then
    place_world "$world" || { printf '%s\t\t\t\tplace-failed\n' "$name" >> "$outdir/.scores.tsv"; continue; }
  fi
  echo "==> $name ($room${events:+ $events} $world)" >&2
  room="$(resolve_room "$room")" || { printf '%s\t\t\t\tno-such-item\n' "$name" >> "$outdir/.scores.tsv"; continue; }
  app="$outdir/$name.app.png"
  launch "$room" "$events"
  status=ok
  settle "$app" || status=unsettled
  if refused; then
    printf '%s\t\t\t\tkey-refused\n' "$name" >> "$outdir/.scores.tsv"
    continue
  fi
  if [ ! -s "$app" ]; then
    printf '%s\t\t\t\tno-screenshot\n' "$name" >> "$outdir/.scores.tsv"
    continue
  fi
  board="$renders/$name.png"
  if [ ! -f "$board" ]; then
    printf '%s\t\t\t\tno-board-image\n' "$name" >> "$outdir/.scores.tsv"
    continue
  fi
  python3 "$scripts/pair-image.py" "$board" "$app" "$outdir/$name.pair.png" || status="$status,no-pair"
  if score="$(python3 "$scripts/score-board.py" "$board" "$app" 2>/dev/null)"; then
    printf '%s\t%s\t%s\n' "$name" "$score" "$status" >> "$outdir/.scores.tsv"
  else
    printf '%s\t\t\t\t%s,no-score\n' "$name" "$status" >> "$outdir/.scores.tsv"
  fi
done < "$plan"

{
  printf 'board\tmean\tworst_band\tworst_y_pt\tstatus\n'
  sort -t$'\t' -k2,2gr "$outdir/.scores.tsv"
} > "$outdir/scores.tsv"
rm -rf "$outdir"/.demo-* "$outdir/.scores.tsv" "$outdir/.plan.tsv" "$outdir/.prev.png" "$ready_log"
echo "==> $(($(wc -l < "$outdir/scores.tsv") - 1)) boards, $outdir/scores.tsv" >&2
