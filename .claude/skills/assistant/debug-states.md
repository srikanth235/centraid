# The assistant: reaching a board's state on a debug build

A debug build reaches each board below with the real code. Chat's model states are drawn from the files in the phone's models directory read against the manifest the build carries, plus the phone's facts. Nothing is fetched to learn that a newer model exists: `crates/assist/model.json` is compiled in, so the states are staged on the phone, not served to it.

| Board | How it arises | Debug aid |
| --- | --- | --- |
| `ChatChecking` | Chat has no plan until the shell says what the phone is: network, free space, memory (`RoomRequest.facts`). | `hold=1` in the debug facts withholds them |
| `ChatUpdateNeeded` | Files in the models directory, none of them a bundle this release can use (`AssistPlan.update_needed`). | `cargo xtask model-fake needed` stages one retired model |
| `ChatModelUpdate` | A working bundle is loaded and the manifest names a newer one (`stand = UsePrevious`, `offer_bytes > 0`). | `cargo xtask model-fake update` stages the working bundle and a newer manifest |
| `ChatsError` | A change to a chat the vault will not take: the status line says "That change wasn't saved." | none: the way below is real |
| `NotifyPaused` | The platform's pending cap is full, so the last slot becomes "Reminders paused" (`notify/desired.rs`). It is not the permission being off. | `cap=3` in the debug facts lowers the cap |

## The debug facts

`network=<wifi|cellular|offline>`, `free=<bytes>`, `memory=<bytes>`, `hold=1` and `cap=<n>`, comma-separated, any subset. Android reads them from the launch extra `dev.centraid.DEBUG_FACTS`, and only when the build is debuggable (`kit/ChatDeviceFacts.kt`, `MainActivity`). iOS reads the launch environment variable `CENTRAID_DEBUG_FACTS`, and only under `#if DEBUG` (`Chat/ChatDeviceFacts.swift`). A release build ignores both. Without the demo vault the launch needs the seed: `mobile/scripts/demo-vault.sh` prints `CENTRAID_DEMO_SEED`, passed as `--es dev.centraid.DEV_SEED <hex>` on Android and `SIMCTL_CHILD_CENTRAID_DEV_SEED` on iOS. The iOS simulator's reseed script turns the stand-in model on; every Chat model board needs `SIMCTL_CHILD_CENTRAID_MOCK_MODEL=0`, because the stand-in hides the lifecycle.

## The two staged conditions

`cargo xtask model-fake <update|needed> [--out <dir>] [--bytes <n>]` writes under `target/model-fake/<condition>/` and serves nothing:

- `models/`: the files for the phone's models directory. `update` holds a working bundle (two small files whose names are their SHA-256, and `active_bundle.json`); `needed` holds one retired model.
- `manifest.json` (`update` only): the bundle the build plans against. Its `current` is a newer base that is not on the phone, and its `compatible` is the working bundle. The newer base declares `--bytes` (default 604000000, the size on the board).
- `chat-script.json` (`update` only): `{}`, so the debug scripted model (`CENTRAID_DEV_CHAT_SCRIPT`) loads and Chat can answer while the banner shows. Without it no engine loads and the page is not the banner.

The debug core reads the manifest from `CENTRAID_DEV_MODEL_MANIFEST` (a path), or on Android from `/data/local/tmp/centraid-dev-model-manifest.json` (`crates/core/src/assist/dev_manifest.rs`). It is read when the core opens, so relaunch after changing it.

### Emulator (the package is `dev.centraid`, models directory `no_backup/models`)

```bash
cargo xtask model-fake needed      # or: update
stage=target/model-fake/needed     # or: update
adb push "$stage/models/." /data/local/tmp/centraid-fake-models
adb shell run-as dev.centraid sh -c 'mkdir -p no_backup/models && rm -f no_backup/models/*.gguf no_backup/models/active_bundle.json && cp /data/local/tmp/centraid-fake-models/* no_backup/models/'
# update only:
adb push "$stage/manifest.json" /data/local/tmp/centraid-dev-model-manifest.json
adb push "$stage/chat-script.json" /data/local/tmp/centraid-dev-chat-script.json
adb shell chmod a+r /data/local/tmp/centraid-dev-model-manifest.json /data/local/tmp/centraid-dev-chat-script.json
adb shell am start -S -n dev.centraid/dev.centraid.android.MainActivity --es dev.centraid.DEV_SEED <hex>
```

Open Chat. To go back to a real phone: `adb shell rm /data/local/tmp/centraid-dev-*.json` and clear the models directory the same way.

### Simulator (`dev.centraid.Centraid`, models directory `Library/Application Support/models` in the data container)

With `CENTRAID_MOCK_MODEL=0` the simulator downloads and runs the real bundle on the CPU, text-only: `ModelLoader::runs_vision` is false there, so the host loads it without the projector and the health check's colour test does not run. A phone loads the projector on Metal.

```bash
cargo xtask model-fake needed      # or: update
stage=target/model-fake/needed     # or: update
models="$(xcrun simctl get_app_container booted dev.centraid.Centraid data)/Library/Application Support/models"
mkdir -p "$models" && rm -f "$models"/*.gguf "$models/active_bundle.json" && cp "$stage"/models/* "$models"
SIMCTL_CHILD_CENTRAID_DEV_SEED=<hex> SIMCTL_CHILD_CENTRAID_MOCK_MODEL=0 \
  xcrun simctl launch --terminate-running-process booted dev.centraid.Centraid
# update only, add to the launch line:
#   SIMCTL_CHILD_CENTRAID_DEV_MODEL_MANIFEST="$PWD/$stage/manifest.json" SIMCTL_CHILD_CENTRAID_DEV_CHAT_SCRIPT="$PWD/$stage/chat-script.json"
```

Tapping Download or Update from these states asks Hugging Face for a file that is not there and fails; a local server that hands the staged bundle over is (target), because Android blocks cleartext HTTP and the transfer is HTTPS only.

## Per board

- `ChatChecking`: launch with `hold=1` (Android `--es dev.centraid.DEBUG_FACTS hold=1`, simulator `SIMCTL_CHILD_CENTRAID_DEBUG_FACTS=hold=1`), open Chat. It stays on "Checking this phone" until the next launch without it.
- `ChatUpdateNeeded`: stage `needed`, launch with `network=wifi`, open Chat. The page offers "Download on Wi-Fi" and "Use mobile data instead".
- `ChatModelUpdate`: stage `update`, launch with `network=wifi`, open Chat. The composer is drawn and the banner reads "A newer model is ready" with the size and Update.
- `ChatsError`: open a chat from Chats, choose Rename from its menu, clear the title and tap Save. The sheet stays and the status line says "That change wasn't saved." The core's test also covers Delete all chats confirmed after every chat it names is already gone.
- `NotifyPaused`: launch with `cap=3` and Notifications allowed. The core holds the two soonest alerts and a third notification, "Reminders paused", which sounds at the second alert's time. Add two reminders with a time in the next two minutes (so they are the soonest, ahead of any in the demo vault) and wait: the shade shows both reminders and "Reminders paused". Opening Centraid refills the cap and the notice goes. The permission-off state is a different board.

## What proves it

- `crates/screens/tests/suite/room_chat_live.rs`: the update-needed page from a retired model, the banner over a Chat that answers (manifest newer than the working bundle), and `Checking` before the facts.
- `crates/screens/tests/suite/chats_error.rs`: the blank rename and the stale delete-all each refuse on the status line.
- `crates/core/src/assist/files.rs`: the plan for both model states. `crates/core/tests/suite/notify.rs`: `a_full_cap_ends_with_reminders_paused_at_the_last_alert_held`.
- `crates/xtask/src/model_fake.rs`: what `model-fake` stages parses as a manifest, and every staged file's name is its digest.

## What a release build does

Nothing here is reachable in one. `CENTRAID_DEV_MODEL_MANIFEST` and `centraid-dev-model-manifest.json` are read only in functions gated on `debug_assertions` and have a release twin that reads nothing; `dev_paths.rs` lists both names, so the `release-build` gate step fails if either is read outside such a function or found in the release core library (`cargo xtask gate --profile nightly --lane release-build`). `Hub::use_manifest` and the scripted model do not exist outside `debug_assertions`, and a release-profile test asserts the planner uses `model.json`. On Android the facts extra is read only when `FLAG_DEBUGGABLE` is set; on iOS the override is `Override()` outside `#if DEBUG`, so `hold` and `cap` do nothing.
