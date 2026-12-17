# Following a phone store

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## Following a phone store (D13)

The member turns a phone store on from the More of the app that owns it (Photos: the Utilities section of Collections); the core asks the shell to read it; the vault merges what the shell read. The rooms say the state, the core owns every decision about when to read and whether to ask, and a shell reads and answers. Nothing is written back to the phone. What a member is promised is [arrive-take-out](../../product/rulings/arrive-take-out.md); the per-store wire is described in [following](../following.md).

| Store (`system`) | Owner and row in its More | The shell reads | May ask the OS |
| --- | --- | --- | --- |
| `contacts` | People: "Connect Contacts" | the address book | on the member's tap |
| `calendar` | Calendar: "Connect Calendar" | the calendars, over a window | on the member's tap |
| `reminders` | Reminders: "Connect Reminders"; Android answers `UNAVAILABLE` and the row says so | iOS Reminders | on the member's tap |
| `files` | Docs: "Connect a folder" | a folder the member picks (the picker is the ask) | the picker, on the member's tap |
| `health` | Health: "Connect Health" ("Connect health data" on Android) | the health store, read permission only; windows and a cursor | on the member's tap |
| `camera_roll` | Photos: "Connect Photos", in Collections' Utilities section (Photos has no More) | the grant only (the camera-roll walk stays the pass service's) | on the member's tap |

The iOS and Android follow adapters are implemented. They request and read their supported stores only when asked, turn changes into `TRIGGER`s, and send results to the core; Android Reminders deliberately remains `UNAVAILABLE`. Physical permission prompts, OS store contents, background refresh, and real picker/grant behavior are still unverified on devices. Source code and fixture tests do not establish those OS flows.

**The wire** is `FollowRequest`/`FollowResponse` and the shell-effect channel of [shell effects](effects.md) (`ShellStoreRead`, `ShellPhoneWatch`, `ShellOpenSettings`, `ShellReleaseGrant`, pushed as `Event.effect`). Field numbers are additive.

| Direction | Message | Meaning |
| --- | --- | --- |
| Room, on a tap | `FollowRequest{verb: ENROL, system}` through `Door::call` | The member's tap. Core mints an ask with `ask_permission` true and pushes it |
| Shell, app forward, a watch, a window | `FollowRequest{verb: TRIGGER, system}` (empty `system` is every store) | A trigger carries no data. For every store this device enrolled and the phone has not refused, core pushes one ask with `ask_permission` false. It never pushes one for a store not enrolled, refused, restricted or unavailable, and a trigger while an ask is in flight queues exactly one more |
| Core to shell | `Event.effect`: `store_read{system, ask_permission, window, cursor}`, `phone_watch{system, on}`, `release_grant{ref}`; a room's tap on a refused row asks `open_settings{system}` through `Outcome::effect` | `store_read`: read the store and answer with `PASS` (its `ask_id` is the effect's `effect_id`). `phone_watch`: start or stop watching (contacts, calendar, reminders) and send a `TRIGGER` for it on each change. `release_grant`: release the grant for one folder |
| Shell to core | `FollowRequest{verb: PASS, system, ask_id, grant, input_json, refused, background_refused}` | The answer to a `store_read`. `grant` is what the OS said; with `GRANTED`, `input_json` is the follow command's input (`origin`, `records`, `complete`, `since`, `gone`; for Health `{"workouts": …, "readings": …}`). An answer to an older ask is `stale` and ignored |
| Room, on the stop row | `FollowRequest{verb: STOP, system, input_json: {"ref"?}}` | Retires every origin of the store (or the one `ref`), forgets this device's habit, pushes `phone_watch` off and, for a folder, `release_grant`. Deletes nothing |

**Rules.**

1. **`ask_permission` is true only in the ask a member's tap made.** A trigger's ask never is. Core holds the enrolment as a device key (`follow.<store>`, D13), so "did this device enrol" is asked first, before any ask, exactly as the old keychain habit was; a vault restored onto a new phone is enrolled there once.
2. **A refusal ends reading.** A `REFUSED`, `RESTRICTED` or `UNAVAILABLE` answer sets the store's state; no trigger asks again until the member taps the row again (a `LIMITED` read is merged and said). The room offers the `OPEN_SETTINGS` effect for a plain refusal only; a restricted grant has no button that can change it.
3. **One ask in flight per store.** Triggers during it set one `queued` bit; the answer sends one more ask. A tap supersedes whatever is in flight. There is no clock: the machine is driven by triggers and answers, and tests count asks.
4. **The cursor is the origin's.** For Health and camera-roll asks, Core reads the enrolled store origins with `entity.followed_stores`, then takes the cursor from the non-retired origin for this install (`device_id`). If there is no matching origin, the ask is complete. The answer's command input carries the new one in `origin.cursor` with this install's `device_id`, which Core sets itself, so it moves in the same commit as the records. A shell keeps none.
5. **A stop never erases.** `follow.stop` per origin, then the habit goes; the rows the follow filled stay. Following again revives the same origin.
6. **State is words from core.** The rows say "Contacts · Connected", "Contacts is off", "Only part of your phone's contacts was readable" from the same report the pass left (`Follower::report`); the room reloads when it changes (the `follow` watch, as the backup ledger's).

**D13: the enrolment key.** `follow.<store>` (`contacts`, `calendar`, `reminders`, `files`, `health`, `camera_roll`): `{"v":1,"on":true,"chosen":[…]}` (`chosen` is Health's types), core-owned, in the device store beside the vault.
