#!/usr/bin/env bash
# Seed a demo vault and put it where a shell finds it.
#
#   mobile/scripts/demo-vault.sh ios       # the booted simulator (or $CENTRAID_SIMULATOR)
#   mobile/scripts/demo-vault.sh android   # the attached device or emulator
#   mobile/scripts/demo-vault.sh both
#
# The vault is founded and filled through the vault's own commands by
# `demo seed` (`crates/demo`) from `mobile/scripts/demo-world.json`, a world drawn from the
# design boards (Ada Lindell, Lunch with Ana, the October rent), so it is a real
# vault of the current schema. Its dates are `today` offsets, resolved when this
# runs, so the vault is as current as the day it is seeded. It is never committed.
# Re-run it after pulling.
#
# The Locker and backup keys come from the public 24 recovery words of BIP-39's all-zero
# entropy (23 × abandon, then art; `DEMO_WORDS` in `crates/demo/src/seed.rs`), so typing
# them into Restore brings a backed-up demo vault back. This prints their seed as hex on a line
# `CENTRAID_DEMO_SEED=<hex>`; the iOS launch environment `CENTRAID_DEV_SEED` and Android's
# `dev.centraid.DEV_SEED` extra hand it to a DEBUG build, which never reads either in a release
# build. The seeder seals every Locker secret under the key that seed derives, so the app opens
# them. The directory it is placed in is the one the app keeps a vault of those keys in, printed as
# `CENTRAID_DEMO_HOME=<name>`: anywhere else, a restore of it would land beside it.
#
# CENTRAID_DEMO_DIR names the staging directory (default /tmp/centraid-demo).
# CENTRAID_DEMO_WORLD names the world (default `demo`, the file above; `empty` is a vault with
# nothing in it, for the empty-state boards, from `demo-world-empty.json`).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
target="${1:-both}"
case "$target" in
  ios|android|both) ;;
  *) echo "usage: demo-vault.sh [ios|android|both]" >&2; exit 2 ;;
esac
staging="${CENTRAID_DEMO_DIR:-/tmp/centraid-demo}"
world_name="${CENTRAID_DEMO_WORLD:-demo}"
case "$world_name" in
  demo) world="$root/mobile/scripts/demo-world.json" ;;
  *) world="$root/mobile/scripts/demo-world-$world_name.json" ;;
esac
[ -f "$world" ] || { echo "error: no demo world named $world_name" >&2; exit 2; }
stem="demo-vault"
marker="centraid-demo-vault-v1"

mkdir -p -- "$staging"
staging="$(cd -- "$staging" && pwd -P)"
demo="$staging/$stem"
if [ -e "$demo" ] || [ -L "$demo" ]; then
  [ ! -L "$demo" ] || { echo "error: refusing to replace a symlink at $demo" >&2; exit 1; }
  [ -f "$demo/.centraid-demo-vault" ] \
    && [ "$(cat "$demo/.centraid-demo-vault")" = "$marker" ] \
    || { echo "error: refusing to replace unmarked data at $demo" >&2; exit 1; }
  rm -rf -- "$demo"
fi
mkdir -p -- "$demo"
printf '%s\n' "$marker" > "$demo/.centraid-demo-vault"
demo_seed="$(cd "$root" && cargo run -q -p centraid-demo --bin demo -- seed-hex)"
echo "CENTRAID_DEMO_SEED=$demo_seed"
home_name="$(cd "$root" && cargo run -q -p centraid-demo --bin demo -- home)"
echo "CENTRAID_DEMO_HOME=$home_name"

echo "==> seeding $staging/$stem/vault.db"
# Health has no rows in the demo world: its Summary, Trends and metric pages compare days to the
# weeks before them, so five weeks ending today are added here, through the same daily-total and
# workout import the phone's store uses (`measurement.record`, `follow.health`).
seeded_world="$staging/world.json"
python3 - "$world" "$seeded_world" "$world_name" <<'PY'
import datetime, json, math, sys
with open(sys.argv[1], encoding="utf-8") as source:
    world = json.load(source)
if sys.argv[3] == "empty":
    with open(sys.argv[2], "w", encoding="utf-8") as target:
        json.dump(world, target)
    sys.exit(0)
today = datetime.date.today()
offset = int(datetime.datetime.now().astimezone().utcoffset().total_seconds() // 60)
days, workouts = [], []
for back in range(35, -1, -1):
    day = today - datetime.timedelta(days=back)
    wave = math.sin(back / 3.0)
    iso = day.isoformat()
    steps = 7600 + 1400 * wave + (1500 if back < 30 else 0) - (4800 if back == 0 else 0)
    days += [
        {"day": iso, "metric": "steps", "value": round(steps)},
        {"day": iso, "metric": "active_energy_kcal", "value": round(480 + 60 * wave)},
        {"day": iso, "metric": "exercise_min", "value": round(30 + 8 * wave)},
        {"day": iso, "metric": "resting_hr_bpm", "value": round(58 + 2 * wave)},
    ]
    days.append({"day": iso, "metric": "sleep_min", "value": round(435 + 25 * wave)})
    if back % 4 == 1:
        start = datetime.datetime.combine(day, datetime.time(7, 0))
        km = 5.0 + wave
        workouts.append({
            "key": f"demo-run-{back}",
            "kind": "run",
            "offset_min": offset,
            "starts": start.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "ends": (start + datetime.timedelta(minutes=34)).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "distance_m": round(km * 1000),
            "moving_s": 34 * 60,
            "energy_kcal": round(km * 62),
        })
days.append({"day": (today - datetime.timedelta(days=1)).isoformat(), "metric": "weight_kg", "value": 72.4})
world["health_days"] = world.get("health_days", []) + days
world["workouts"] = world.get("workouts", []) + workouts
with open(sys.argv[2], "w", encoding="utf-8") as target:
    json.dump(world, target)
PY
(cd "$root" && cargo run -q -p centraid-demo --bin demo -- seed "$seeded_world" "$staging/$stem/vault.db" --today "$(date +%F)" --locker-seed "$demo_seed" >/dev/null)
rm -f "$staging/$stem/vault.db-wal" "$staging/$stem/vault.db-shm"

place_ios() {
  local udid="${CENTRAID_SIMULATOR:-booted}"
  local container
  if ! container="$(xcrun simctl get_app_container "$udid" dev.centraid.Centraid data 2>/dev/null)"; then
    echo "error: no booted simulator with the app installed" >&2
    return 1
  fi
  local home="$container/Documents/$home_name"
  echo "==> ios: $home"
  if [ -e "$home" ] || [ -L "$home" ]; then
    [ ! -L "$home" ] || { echo "error: refusing to replace a symlink at $home" >&2; return 1; }
    [ -f "$home/.centraid-demo-vault" ] \
      && [ "$(cat "$home/.centraid-demo-vault")" = "$marker" ] \
      || { echo "error: refusing to replace unmarked app data at $home" >&2; return 1; }
    rm -rf -- "$home"
  fi
  mkdir -p "$container/Documents"
  cp -R "$staging/$stem" "$home"
  [ -f "$home/vault.db" ] || { echo "error: vault was not placed in the iOS app container" >&2; return 1; }
  SIMCTL_CHILD_CENTRAID_DEV_SEED="$demo_seed" \
    xcrun simctl launch --terminate-running-process "$udid" dev.centraid.Centraid >/dev/null
}

place_android() {
  local adb="${ANDROID_HOME:-}/platform-tools/adb"
  [ -x "$adb" ] || adb="$(command -v adb || echo adb)"
  if ! "$adb" get-state >/dev/null 2>&1; then
    echo "error: no Android device is connected" >&2
    return 1
  fi
  echo "==> android: files/$home_name"
  local scratch="/data/local/tmp/$stem"
  "$adb" shell "if [ -e $scratch ] || [ -L $scratch ]; then [ ! -L $scratch ] && [ -f $scratch/.centraid-demo-vault ] && [ \"\$(cat $scratch/.centraid-demo-vault)\" = $marker ] || exit 1; rm -rf $scratch; fi; mkdir -p $scratch && printf '%s\\n' $marker > $scratch/.centraid-demo-vault" \
    || { echo "error: refusing to replace unmarked temporary data at $scratch" >&2; return 1; }
  "$adb" push "$staging/$stem/vault.db" "$scratch/vault.db" >/dev/null
  if [ -d "$staging/$stem/vault.bytes" ]; then
    "$adb" push "$staging/$stem/vault.bytes" "$scratch/vault.bytes" >/dev/null
  fi
  "$adb" shell "run-as dev.centraid sh -c 'if [ -e files/$home_name ] || [ -L files/$home_name ]; then [ ! -L files/$home_name ] && [ -f files/$home_name/.centraid-demo-vault ] && [ \"\$(cat files/$home_name/.centraid-demo-vault)\" = $marker ] || exit 1; rm -rf files/$home_name; fi; mkdir -p files/$home_name && cat $scratch/vault.db > files/$home_name/vault.db && cp $scratch/.centraid-demo-vault files/$home_name/.centraid-demo-vault && { [ ! -d $scratch/vault.bytes ] || cp -R $scratch/vault.bytes files/$home_name/vault.bytes; }'" \
    || { echo "error: vault was not placed; install the app and re-run" >&2; return 1; }
  "$adb" shell "run-as dev.centraid test -f files/$home_name/vault.db" \
    || { echo "error: vault is missing from the Android app container" >&2; return 1; }
  "$adb" shell am start -S -n dev.centraid/dev.centraid.android.MainActivity \
    --es dev.centraid.DEV_SEED "$demo_seed" >/dev/null 2>&1 \
    || { echo "error: app launch failed after vault placement" >&2; return 1; }
}

case "$target" in
  ios) place_ios ;;
  android) place_android ;;
  both) place_ios; place_android ;;
  *) echo "usage: demo-vault.sh [ios|android|both]" >&2; exit 2 ;;
esac
echo "==> done"
