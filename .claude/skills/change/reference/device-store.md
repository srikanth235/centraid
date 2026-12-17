# Device state and incoming shares

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## Device store (D1–D13)

Persisted outside the vault, so frozen: every key a shell or the core writes is listed once in the **device-key registry (D5)** ([`crates/core/src/device/registry.rs`](../../../../crates/core/src/device/registry.rs)) with its version, and a test fails on an unlisted key or a JSON value without `"v"`.

| # | Shape | Version and notes |
| --- | --- | --- |
| D1 | **Drafts.** One record per `(vault_id, kind)`: `{"v":1,"kind":…,"fields":{…},"saved_at":…}`, replacing Calendar's proto-bytes-in-JSON | Never Locker. Cleared on Save, a confirmed discard and a vault switch |
| D2 | **Share-in inbox.** iOS app-group container, or Android app-private files. Per item `<uuid>/payload` and `manifest.json` `{"v":1,"type":"file\|text\|url","uti_or_mime":…,"name":…,"from_app":…,"received_at":…}` | The extension and receiver write files only; they never open the vault. The app files the item on next open and deletes it from the inbox; draining is idempotent by uuid. Mapping below |
| D3 | **View preferences** per `(vault_id, app)`: `{"v":1,"lens":…,"zoom":…,"account":…,"list":…}` | The Calendar lens, the Photos zoom, Money's last-used account, the Reminders smart list |
| D4 | **Notification and deep-link contract:** `centraid://open/<kind>/<id>`; action ids `done`, `snooze`; one category per `reminder_target` kind. The widget link `centraid://open/task/new?owner_vault_id=…` opens the Inbox capture field for its owning vault | A contract, versioned by this page; no `Route` in a payload |
| D5 | **The device-key registry** and its test | Every key below and every setting key, with owner and version |
| D6 | **Widget snapshots** (Today glance, Health glance): `{"v":1,…}` with `centraid://open` links. Today carries dated lines, separate task rows and count, tomorrow’s lines and the owner-bound Quick Add link | Renamed off `agenda`; rewritten on every commit that changes them |
| D7 | **Notification outbox and delivered store** (Android `centraid.notify.outbox`, `NotifyStore`; the iOS counterparts): `{"v":1,"items":[{"id","action":"done\|snooze","entity","date_id","field_id","at","key"}]}` | Replayed on launch through `task.complete` and `alert.snooze` with the stored `invoke_key`; deleted-store ids drive banner removal |
| D8 | **Keychain and secret keys** (recovery seed, words-saved marker, gateway tokens) and **settings keys** (backup rule and toggles, appearance, units, permission details, install id, follower device ids) | Listed in D5 with versions |
| D9 | **Followed-folder grants** (Android SAF tree URIs, iOS security-scoped bookmarks). Android imports read only the current vault's registered `grant.<opaque-ref>` keys. The app-private `grant.android.uri-owners.v1` versioned JSON index tracks which opaque refs own a persisted SAF URI across vaults; it is used only to release that OS grant after its last owner stops following it. | Both keys are listed in D5; SAF ownership metadata is written atomically in app-private files |
| D10 | **Locker clipboard lease** (vault id, item marker, digest, expiry; never the secret) | Listed in D5 |
| D11 | **The backup plane's state file** (`plane.state_path()`) | Owned by the backup plane, out of this plane's changes; listed in D5 so the registry is complete |
| D12 | **Portable files:** the "Export everything" manifest, each kind's portable JSON/CSV header, Locker's export, the index file's version header | Each states a format version; one export test per kind |
| D13 | **Follow enrolment.** `follow.<store>`: `{"v":1,"on":true,"chosen":[…]}`, one per phone store this device enrolled | Core-owned; written when the OS grants the member's tap, deleted by a stop. [Follow](../following.md) |

**Where D1–D12 live.** [`crates/core/src/device`](../../../../crates/core/src/device): `registry.rs` (D5), `store.rs` (a file per key beside the vault, written through the registry), `draft.rs` (D1), `inbox.rs` (D2, the drain), `open_url.rs` (D4), `widget.rs` (D6: `widget.today`, rewritten on every commit that touches `event`, `task` or `entity`, and `widget.health`, rewritten on every commit that touches Health's tables). A shell reads and writes device keys through `DeviceRequest`, so its keys are checked by the same registry. `.ics` files drain into `event.propose`; Money `.csv` files stay in the inbox because Money's column mapping needs its account and column layout.

**Share-in mapping (D2, N8).** The inbox item's type decides the route; the route is named by format when one exists, and sets `arrived_via` (a pair the file refuses if not in `arrival_via_kind`):

| Inbox item | Becomes | `arrived_via` |
| --- | --- | --- |
| `text`, `url` | a note | `share` |
| An image or video | a photo | `share` |
| A PDF or any other file | a document | `share` |
| `.vcf` | people | `vcard` |
| `.csv` | the CSV import that matches (Money lines, people, Locker items) | `csv` |
| `.ics` | events | `ics` |
