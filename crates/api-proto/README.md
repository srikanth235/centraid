# `crates/api-proto` — the schema workspace

One protobuf package, one generator ([#1020](https://github.com/srikanth235/centraid/issues/1020)).

## The promise

| Package | Files | `buf breaking` runs against | What the promise means |
| --- | --- | --- | --- |
| `centraid.core.v1` | `proto/centraid/core/v1/*.proto` | the PR base **and every released `v*` tag inside the version window** (N = 3 minors) | The shell and core ship in one artifact. Most messages live for the process and can change with that artifact; only the Android notification cache persists serialized protobuf bytes (`ScheduleNotifications` in `notify_screens.proto`), behind its explicit cache version and compatibility conversion. Buf keeps full WIRE_JSON checks on that file. For the other explicitly listed process-lifetime files, only the two reserve-on-delete checks are excluded; lint and all field type, cardinality, name, JSON-name and wire-compatibility checks stay active. |

The screen runtime's wire (route stacks, events, view states, effects) is part of this package: `screens.proto` and the per-app `*_screens.proto` files ([#1135](https://github.com/srikanth235/centraid/issues/1135)).

## The tree

| File | What it defines |
| --- | --- |
| `value.proto` | `Value` (SQLite's five storage classes), `NullValue`, `RecordKey` |
| `row.proto` | `RowImage`, `PriorDelta` — the absent-versus-NULL and delta-prior contracts |
| `query.proto` | `PageQuery`, `PageOrder`, `PageCursor`, `PageRequest`, `Page`, `Row` |
| `change.proto` | `ChangeEvent`, `HealthEvent`, `ConnectivityEvent` |
| `handshake.proto` | `Hello`, `UpgradeRequired`, `Unsupported` |
| `error.proto` | `ErrorCode` (closed), `Error`, and `VaultMoved`, the one companion a refusal carries |
| `envelope.proto` | `Envelope`, `Request`, `Response`, `Event`, `Cancel` |
| `vault.proto` | `FoundRequest` — founding a vault over the ABI |
| `phone.proto` | the phone's backup plane: pair, drain (with `os_uploads` and the `os_bundles` it answers), pins, fetch an original, restore, status per class (`ClassStatus`), `held_whole`, releasable/released, library_assets, and, deprecated in comments and answered empty, the old hand-off, settle and reconcile messages (`HandoffPart` stays: it is the shape of one bundle upload), and `TransferRule`, the member's one setting for originals ([#1080](https://github.com/srikanth235/centraid/issues/1080)) |
| `originals.proto` | the originals on this phone and the albums whose originals stay |

Each file carries its own reasoning in comments.

## How the Rust types are generated

`build.rs`: [`protox`](https://docs.rs/protox) parses the tree in pure Rust and produces a `FileDescriptorSet`; [`prost-build`](https://docs.rs/prost-build) emits the Rust. **There is no `protoc` binary** on the build machines, and a codegen step that shells out to one is a step that works on one laptop.

`buf` is not in the build path. `buf.gen.yaml` documents what the other consumers (Swift, Kotlin) generate, and `buf lint` / `buf breaking` are steps of `cargo xtask gate --profile pr`.

`build.rs` names every file rather than globbing. `tests/tree.rs` asserts the list and the directory agree, and that there is exactly one package, declaring the package its directory implies.

## How to add a field

1. Add it with a **new field number**. For persisted `ScheduleNotifications` fields, reserve both the number and name when removing a field. Process-lifetime ABI messages may remove obsolete fields without reservations because old and new shell/core artifacts never communicate; do not reuse numbers for any field that remains in the schema.
2. Ask whether the field is `optional`. On a scalar, proto3's `optional` is the only way to tell "absent" from "the default": a `uint64 commit_seq = 3` cannot say "there is no commit yet", and `optional uint64` can. `row.proto`'s `PriorDelta` is the case where the distinction is load-bearing — absent means "no prior is known", present-and-empty means "the statement touched only the key" — and `tests/roundtrip.rs` is what holds it.
3. Write the comment before the field. A field whose meaning lives only in a lane's head is a field the next reader guesses at.
4. Run `cargo test -p centraid-api-proto` and `cargo xtask gate --profile local`.
5. Run `buf lint` and `buf breaking --against '.git#branch=main,subdir=crates/api-proto/proto'`.

## What `buf breaking` refuses

The PR-base and released-tag comparisons use **WIRE_JSON**. `buf.yaml` exempts only the two field-deletion reservation rules from the explicitly listed process-lifetime files. It does not exempt lint, field/cardinality/type/name/JSON-name compatibility or any file outside that list. `notify_screens.proto` is deliberately absent from the list, so the persisted `ScheduleNotifications` payload still requires both number and name reservations. Deleting a message, an enum or a file, moving a message between files, and renaming a message are allowed by WIRE_JSON.

The deletion-reservation exception is scoped to process-lifetime files. Buf still rejects changing the name, JSON name, or type of a field that exists on both sides of a comparison; the gate runs a regression for that boundary. The exception does not grant permission to recycle a removed number. Prefer a new field number, and always reserve both name and number for persisted `ScheduleNotifications` fields.

## Unknown fields

#1020 requires that unknown fields be preserved and unknown message types be answered with `Unsupported{type}`. **prost 0.14 does not retain unknown fields** — verified against the vendored sources, not assumed. The invariant is held one layer out, at the frame, and the reasoning is **D-1020-C13** in `src/lib.rs`'s module documentation. The short form: nothing in the plane relays a _decoded_ message, every payload that crosses a version boundary is `bytes`, and `Unsupported` carries the type name. `tests/roundtrip.rs::prost_drops_unknown_fields_which_is_why_nothing_relays_a_decoded_message` is the test that keeps the premise honest, and it is written to turn red if prost ever gains the feature — which would be a welcome red, because the decision could then be re-made with evidence.
