//! **THE RESTORE DRILL, ACROSS THE REAL GATEWAY**
//! ([#1080](https://github.com/srikanth235/centraid/issues/1080), Validation).
//!
//! `crates/vault/tests/restore_drill.rs` proves the snapshot plane against an
//! in-memory store: a vault backed up, its ledger and spool destroyed, and the
//! file brought back row for row. This drill proves the product: the phone's
//! core, through its own doors, against `centraid_gateway::server::harness` —
//! the gateway a member runs, TLS, SQLite and object files included, on
//! `127.0.0.1:0` — with nothing below the socket faked.
//!
//! One test, in the order a member lives it:
//!
//! 1. **A phone pairs and backs up a real library**: a JPEG the core derives
//!    its own thumbnail and preview from, a photograph and a film whose
//!    derivatives the shell staged, a photograph the operating system's
//!    library holds (asked for with `need_bytes`, streamed again through the
//!    stage door, which seals it into staging), and a film above three 4 MiB
//!    chunks, so one file is several objects. The pass runs to completion,
//!    every name every file implies is held by the gateway (asked with
//!    `exists`) and the status says every class is backed up, and the
//!    gateway's data directory holds no plaintext, no plaintext hash and no
//!    key (the canary, over real media).
//! 2. **Fifty more commits and a second snapshot**, so the head the restore
//!    finds is not the first one.
//! 3. **The phone is lost.** A new phone holds nothing (no vault, no device
//!    state, no staging, no bytes) and restores from the 24 words and the
//!    gateway's pairing payload, claiming the vault at writer epoch 2 (the
//!    pairing was epoch 1).
//! 4. **It is the vault that was lost, in the order R3 says**: the records
//!    first (every row of every table equals the lost vault's, the vault
//!    opens), then every derivative (fetched by the restore), then the
//!    originals, which are not there when the vault opens and arrive with the
//!    passes after, newest first, each verifying against its hash. A note written before the
//!    first backup is found by search over the restored vault once its index has drained.
//! 5. **The lost phone freezes**: its next pass is refused `VAULT_MOVED`.
//!
//! The lost phone is kept rather than deleted, because #1029 F1 is about a
//! phone that is still there; the destruction of a vault, its device state and
//! its staging is the vault drill's half.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_gateway::server::harness::{self, Spawned};
use centraid_media::sealed::{self, CHUNK_BYTES, Class, Name};
use centraid_vault::backup::state::DeviceState;
use centraid_vault::commands::{Command, Registry};
use centraid_vault::{CommandStatus, Principal};

/// The BIP-39 test vector: the whole input to a restore.
const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";

/// Above two 4 MiB chunks, so the file is three objects and is fetched as three.
const LARGE_FILM_BYTES: usize = 2 * CHUNK_BYTES + 1024 * 1024 + 7;

fn seed() -> centraid_core::Seed {
    centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed()
}

struct Gateway {
    runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
    spawned: Spawned,
}

fn gateway() -> Gateway {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime");
    let dir = tempfile::tempdir().expect("a directory");
    let spawned = runtime
        .block_on(harness::spawn(dir.path()))
        .expect("the gateway starts");
    Gateway {
        runtime,
        _dir: dir,
        spawned,
    }
}

impl Gateway {
    fn payload(&self) -> String {
        self.spawned.payload().to_json()
    }

    fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).expect("lists") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    walk(&path, out);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    out.push((path, bytes));
                }
            }
        }
        let mut out = Vec::new();
        walk(self.spawned.data_dir(), &mut out);
        out
    }
}

#[path = "../../core/tests/common/writer.rs"]
mod test_writer;

fn ask(handle: &Handle, kind: wire::request::Kind) -> wire::response::Kind {
    test_writer::with_writer_credentials(kind, |request| {
        handle
            .call(&wire::Request {
                kind: Some(request),
            })
            .map(|reply| reply.kind.expect("an answer has a kind"))
    })
    .unwrap_or_else(|error| panic!("refused: {error}"))
}

/// Bytes nobody else has: a label's hash, stretched.
fn bytes_of(label: &str, size: usize) -> Vec<u8> {
    let mut reader = blake3::Hasher::new()
        .update(label.as_bytes())
        .finalize_xof();
    let mut out = vec![0_u8; size];
    reader.fill(&mut out);
    out
}

/// A real photograph: a JPEG the core's decoder reads and derives from.
fn jpeg() -> Vec<u8> {
    let picture = image::RgbImage::from_fn(640, 480, |x, y| {
        image::Rgb([
            u8::try_from(x % 256).expect("fits"),
            u8::try_from(y % 256).expect("fits"),
            u8::try_from((x + y) % 256).expect("fits"),
        ])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&picture)
        .expect("encodes");
    out
}

fn stage(handle: &Handle, begin: wire::StageBegin, bytes: &[u8]) -> wire::StageHandle {
    let send = |kind: wire::stage_request::Kind| {
        let wire::response::Kind::Stage(answer) = ask(
            handle,
            wire::request::Kind::Stage(wire::StageRequest {
                kind: Some(kind),
                owner_vault_id: String::new(),
            }),
        ) else {
            panic!("a stage frame answers");
        };
        answer.kind.expect("a stage answer has a kind")
    };
    let wire::stage_response::Kind::Begun(begun) =
        send(wire::stage_request::Kind::Begin(begin.into()))
    else {
        panic!("begun");
    };
    let ceiling = usize::try_from(begun.chunk_bytes).expect("fits");
    for (seq, window) in bytes.chunks(ceiling).enumerate() {
        send(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: seq as u64,
            payload: window.to_vec(),
        }));
    }
    let wire::stage_response::Kind::Handle(staged) =
        send(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("a handle");
    };
    staged
}

fn owned(media_type: &str, bytes: &[u8]) -> wire::StageBegin {
    wire::StageBegin {
        media_type: media_type.to_owned(),
        byte_size: bytes.len() as u64,
        source: wire::StageSource::Owned as i32,
        ..wire::StageBegin::default()
    }
}

fn library(media_type: &str, os_ref: &str, bytes: &[u8]) -> wire::StageBegin {
    wire::StageBegin {
        media_type: media_type.to_owned(),
        byte_size: bytes.len() as u64,
        source: wire::StageSource::OsLibrary as i32,
        os_ref: os_ref.to_owned(),
        ..wire::StageBegin::default()
    }
}

fn derivative(parent: &wire::StageHandle, tier: &str, bytes: &[u8]) -> wire::StageBegin {
    wire::StageBegin {
        for_hash: hex::decode(&parent.content_hash).expect("hex"),
        tier: tier.to_owned(),
        ..owned("image/jpeg", bytes)
    }
}

fn command(handle: &Handle, name: &str, input: &serde_json::Value, key: &str) -> serde_json::Value {
    let outcome = handle
        .command(name, input, key)
        .unwrap_or_else(|error| panic!("{name} refused: {error}"));
    assert_eq!(
        outcome.status,
        centraid_core::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
    outcome.output
}

fn add_asset(handle: &Handle, staged: &wire::StageHandle, kind: &str) {
    let media_type = if kind == "video" {
        "video/mp4"
    } else {
        "image/jpeg"
    };
    command(
        handle,
        "photo.add",
        &serde_json::json!({
            "blob": staged.content_hash,
            "size": staged.byte_size,
            "media_type": media_type,
        }),
        &format!("photo.add:{}", staged.content_hash),
    );
}

fn at_home() -> wire::DrainRequest {
    wire::DrainRequest {
        deadline_ms: 0,
        rule: wire::TransferRule::WifiOnly as i32,
        metered: false,
        charging: true,
        wants_snapshot: true,
        exclude_videos: false,
        asked: false,
        reach_now: true,
        records_only: false,
    }
}

fn drain(handle: &Handle) -> wire::DrainResponse {
    let wire::response::Kind::Drain(drained) = ask(handle, wire::request::Kind::Drain(at_home()))
    else {
        panic!("a drain answers");
    };
    drained
}

fn status(handle: &Handle) -> wire::BackupStatusResponse {
    let wire::response::Kind::BackupStatus(status) = ask(
        handle,
        wire::request::Kind::BackupStatus(wire::BackupStatusRequest {}),
    ) else {
        panic!("a status answers");
    };
    status
}

/// Every row of every table, through the vault's own door.
fn dump(vault: &centraid_vault::Vault) -> BTreeMap<String, Vec<String>> {
    centraid_vault::backup::drill::dump(vault).expect("dumps")
}

/// Which of `needles` appear anywhere in `haystacks`. One pass per file over
/// a first-byte table, because the haystack is the whole gateway — a film
/// above 64 MiB included — and a naive window scan per needle is minutes.
fn found_in(haystacks: &[(PathBuf, Vec<u8>)], needles: &[(String, Vec<u8>)]) -> Vec<String> {
    let mut first = [false; 256];
    for (_, needle) in needles {
        first[usize::from(needle[0])] = true;
    }
    let mut found = BTreeSet::new();
    for (path, held) in haystacks {
        for (at, byte) in held.iter().enumerate() {
            if !first[usize::from(*byte)] {
                continue;
            }
            for (label, needle) in needles {
                if held[at..].starts_with(needle) {
                    found.insert(format!("{label} in {}", path.display()));
                }
            }
        }
    }
    found.into_iter().collect()
}

#[test]
fn lose_the_phone_restore_from_the_words_and_the_old_phone_freezes() {
    run_restore_drill(256 * 1024, 64 * 1024, 5, 64 * 1024, false);
}

#[test]
#[ignore = "full-volume multi-chunk film + 50-commit drill runs on Nightly"]
fn lose_the_phone_full_volume_multi_chunk_restore_drill() {
    run_restore_drill(
        LARGE_FILM_BYTES,
        2 * 1024 * 1024,
        50,
        10 * 1024 * 1024,
        true,
    );
}

fn run_restore_drill(
    film_bytes: usize,
    photo_bytes: usize,
    extra_notes: usize,
    min_held_bytes: usize,
    require_multi_chunk: bool,
) {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = Core::open(
        CoreConfig::new(&old_path)
            .with_seed(seed(), 0)
            .with_pkarr_relays(Vec::new()),
    )
    .expect("opens");
    old.with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("founds");
    old.with_vault(|vault| {
        let registry = Registry::with_system_commands()?;
        let outcome = vault.execute(
            &registry,
            &Principal::owner("restore-drill"),
            &Command::teaching_starter_note(serde_json::json!({
                "title": "A teaching note",
                "body": "The marker belongs in the restored vault."
            })),
        )?;
        assert_eq!(outcome.status, CommandStatus::Executed);
        assert!(outcome.output["id"].as_str().is_some(), "{outcome:?}");
        Ok(())
    })
    .expect("creates a trusted teaching note");
    old.open_own_bytes(old_dir.path().join("vault.bytes"))
        .expect("the store opens");
    let wire::response::Kind::PairPhone(paired) = ask(
        &old,
        wire::request::Kind::PairPhone(wire::PairRequest {
            credentials: None,
            payload: gateway.payload(),
            short_code: String::new(),
            ..Default::default()
        }),
    ) else {
        panic!("a pairing answers");
    };
    let gateway_id = paired.destination.expect("a destination").gateway_id;

    // ---- 1. A REAL LIBRARY, BACKED UP ------------------------------------
    let real = jpeg();
    let real_handle = stage(&old, owned("image/jpeg", &real), &real);
    add_asset(&old, &real_handle, "photo");
    let photo = bytes_of("a photograph the app holds", photo_bytes);
    let photo_handle = stage(&old, owned("image/heic", &photo), &photo);
    // A photograph is named first: its thumbnail and preview are claimed beside it.
    add_asset(&old, &photo_handle, "photo");
    let photo_thumb = bytes_of("the photograph's thumbnail", 9_000);
    stage(
        &old,
        derivative(&photo_handle, "thumb", &photo_thumb),
        &photo_thumb,
    );
    let photo_preview = bytes_of("the photograph's preview", 32_000);
    stage(
        &old,
        derivative(&photo_handle, "preview", &photo_preview),
        &photo_preview,
    );
    let still = bytes_of("a photograph the library holds", 48_000);
    // The row is named from bytes that really exist in this device store. The library stage
    // records the OS reference for backup/rebuild; it deliberately does not copy those bytes.
    let still_owned = stage(&old, owned("image/heic", &still), &still);
    add_asset(&old, &still_owned, "photo");
    stage(&old, library("image/heic", "lib-still", &still), &still);
    old.bytes()
        .expect("the device byte store is open")
        .store()
        .remove(centraid_blobs::ContentHash::from_bytes(
            *blake3::hash(&still).as_bytes(),
        ))
        .expect("remove the temporary owned copy");
    let film = bytes_of("a film above one part", film_bytes);
    let film_handle = stage(&old, owned("video/mp4", &film), &film);
    add_asset(&old, &film_handle, "video");
    let poster = bytes_of("the film's poster", 12_000);
    stage(&old, derivative(&film_handle, "poster", &poster), &poster);

    // NOTHING IS SEALED AT IMPORT: the pass asks for the library's photograph, the shell streams
    // it again, and the stage door seals its chunks into staging.
    let asked = drain(&old);
    assert_eq!(asked.stopped, wire::DrainStop::Empty as i32, "{asked:?}");
    assert_eq!(asked.need_bytes.len(), 1, "{asked:?}");
    stage(&old, library("image/heic", "lib-still", &still), &still);
    let first = drain(&old);
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");
    assert!(first.acked_at_ms.is_some(), "the head moved: {first:?}");
    assert_eq!(first.pending_bytes, 0);
    assert!(first.need_bytes.is_empty(), "{first:?}");
    let backed = status(&old);
    assert_eq!(backed.content_confirmed, backed.content_total, "{backed:?}");
    assert!(backed.content_total >= 4, "{backed:?}");

    // EVERY NAME EVERY FILE IMPLIES IS CONFIRMED, AND THE GATEWAY HOLDS IT.
    let keys = centraid_core::phone::Keyring::derive(&seed(), 0).expect("keys");
    let files = old
        .with_vault(|vault| Ok(centraid_vault::backup::files::content_files(vault)))
        .expect("reads")
        .expect("lists");
    let derivatives: Vec<_> = files.iter().filter(|file| file.variant.is_some()).collect();
    assert!(
        derivatives.len() >= 5,
        "the core derived the JPEG's tiers beside the shell's: {files:?}"
    );
    let door = old.bytes().expect("a door");
    let plaintext_of = |file: &centraid_vault::backup::files::ContentFile| {
        door.store()
            .read(centraid_blobs::ContentHash::from_bytes(*file.h.as_bytes()))
            // The library's photograph is not in the app's store; its bytes are the test's own.
            .unwrap_or_else(|_| still.clone())
    };
    let names: Vec<Name> = files
        .iter()
        .flat_map(|file| {
            let class = if file.variant.is_none() {
                Class::Originals
            } else {
                Class::Thumbnails
            };
            plaintext_of(file)
                .chunks(CHUNK_BYTES)
                .map(|chunk| sealed::name_of(&keys.backup, class, chunk))
                .collect::<Vec<_>>()
        })
        .collect();
    if require_multi_chunk {
        assert!(
            names.len() > files.len(),
            "the film of more than two chunks is more than one object"
        );
    }
    let state = DeviceState::open_beside(&old_path).expect("the device state opens");
    let destination = state.gateway(&gateway_id).expect("reads").expect("paired");
    assert_eq!(destination.epoch, 1, "pairing is the first claim");
    assert!(
        status(&old)
            .classes
            .iter()
            .all(|class| class.backed_up && class.owed == 0),
        "every class is backed up"
    );
    let token = old.plane().tokens()[&gateway_id];
    // The gateway's own name type: the same 32 bytes, declared by the protocol.
    let asked: Vec<centraid_gateway::rules::Name> = names
        .iter()
        .map(|name| centraid_gateway::rules::Name::from_bytes(*name.as_bytes()))
        .collect();
    let missing = gateway
        .runtime
        .block_on(
            gateway
                .spawned
                .client(token)
                .exists(&keys.vault_id(), &asked),
        )
        .expect("the gateway answers");
    assert!(missing.is_empty(), "the gateway lacks {missing:?}");

    // THE CANARY, OVER REAL MEDIA: no plaintext, no plaintext hash, no key.
    let mut needles: Vec<(String, Vec<u8>)> = Vec::new();
    for file in &files {
        let label = format!("{} {:?}", file.media_type, file.variant);
        let hash = blake3::Hash::from_bytes(*file.h.as_bytes());
        needles.push((format!("{label}'s hash"), hash.as_bytes().to_vec()));
        needles.push((
            format!("{label}'s hash in hex"),
            hash.to_hex().as_bytes().to_vec(),
        ));
        let plaintext = plaintext_of(file);
        if plaintext.len() >= 64 {
            let middle = plaintext.len() / 2;
            needles.push((
                format!("{label}'s bytes"),
                plaintext[middle..middle + 32].to_vec(),
            ));
        }
    }
    for (label, key) in [
        ("K_backup", keys.backup.k_backup().to_vec()),
        ("K_name", keys.backup.k_name().to_vec()),
        ("the root key", keys.vault.root.as_bytes().to_vec()),
    ] {
        needles.push((label.to_owned(), key));
    }
    let held = gateway.files();
    let held_bytes: usize = held.iter().map(|(_, bytes)| bytes.len()).sum();
    assert!(
        held_bytes > min_held_bytes,
        "the gateway holds the objects on disk ({} files, {} bytes)",
        held.len(),
        held_bytes
    );
    let leaked = found_in(&held, &needles);
    assert!(leaked.is_empty(), "the gateway can read: {leaked:?}");

    // ---- 2. ADDITIONAL COMMITS AND A SECOND SNAPSHOT ---------------------
    for index in 0..extra_notes {
        command(
            &old,
            "note.create",
            &serde_json::json!({
                "title": format!("after the first backup {index}"),
                "body": format!("a note written after the first snapshot, number {index}"),
                "format": "plain",
            }),
            &format!("drill-note-{index}"),
        );
    }
    let second = drain(&old);
    assert_eq!(second.stopped, wire::DrainStop::Empty as i32, "{second:?}");
    assert!(second.acked_at_ms.is_some(), "the second head moved");
    let lost = old
        .with_vault(|vault| Ok(dump(vault)))
        .expect("the lost vault dumps");
    assert!(
        lost.get("note")
            .is_some_and(|rows| rows.len() >= extra_notes),
        "the extra notes are in what was lost"
    );

    // ---- 3. THE PHONE IS LOST; A NEW ONE RESTORES FROM THE WORDS ----------
    let new_dir = tempfile::tempdir().expect("a directory");
    let shelf = Core::open(
        CoreConfig::new(new_dir.path().join("custody.db"))
            .opening_existing()
            .with_pkarr_relays(Vec::new()),
    )
    .expect("a core with no vault opens");
    let wire::response::Kind::Restore(restored) = ask(
        &shelf,
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: gateway.payload(),
            confirm_unproven: true,
            ..wire::RestoreRequest::default()
        }),
    ) else {
        panic!("a restore answers");
    };
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    let path = PathBuf::from(&restored.vaults[0].path);
    let claimed = DeviceState::open_beside(&path)
        .expect("the restored device state opens")
        .gateway(&gateway_id)
        .expect("reads")
        .expect("the restore paired the gateway");
    assert_eq!(
        claimed.epoch, 2,
        "the restore claimed the next writer epoch"
    );

    // ---- 4. IT IS THE VAULT THAT WAS LOST ---------------------------------
    let reopened = centraid_vault::Vault::open(&path).expect("opens through the ladder");
    // The full table dump below compares every restored row, including the private provenance
    // marker, against the pre-loss vault without exposing that marker through a test-only API.
    let came_back = dump(&reopened);
    reopened.close().expect("closes");
    assert_eq!(
        came_back.keys().collect::<Vec<_>>(),
        lost.keys().collect::<Vec<_>>()
    );
    for (table, rows) in &lost {
        assert_eq!(
            came_back.get(table),
            Some(rows),
            "`{table}` did not come back row for row"
        );
    }
    let bytes = centraid_blobs::ByteStore::open(path.with_extension("bytes")).expect("opens");
    assert_eq!(
        restored.vaults[0].derivatives_landed, 0,
        "the vault opens before thumbnails arrive in the background (R3): {restored:?}"
    );
    assert!(
        restored.vaults[0].derivatives_total > 0,
        "the restore reports how many thumbnails are owed: {restored:?}"
    );
    let film_hash = centraid_blobs::ContentHash::parse_hex(&film_handle.content_hash).expect("hex");
    assert!(
        !bytes.is_complete(film_hash).expect("answers"),
        "the vault opens before the originals: they arrive after (R3)"
    );
    let phone = Core::open(
        CoreConfig::new(&path)
            .with_seed(seed(), 0)
            .with_pkarr_relays(Vec::new()),
    )
    .expect("opens");
    phone
        .open_own_bytes(path.with_extension("bytes"))
        .expect("the store opens");
    // THE SHELL'S HALF: the restore handed back the tokens, the shell's secret store kept them,
    // and a core it opens is given them again (the core keeps none on disk).
    ask(
        &phone,
        wire::request::Kind::GatewayTokens(wire::GatewayTokensRequest {
            tokens: restored.tokens.clone(),
            ..Default::default()
        }),
    );
    // R3, PHASES 2 & 3: the pass after the restore brings the thumbnails (batched) and originals
    // back, and it owes the gateway nothing (the restored tree is the head it holds).
    let after = drain(&phone);
    assert_eq!(after.stopped, wire::DrainStop::Empty as i32, "{after:?}");
    assert!(after.need_bytes.is_empty(), "{after:?}");
    for file in &derivatives {
        let hash = centraid_blobs::ContentHash::from_bytes(*file.h.as_bytes());
        assert!(
            bytes.is_complete(hash).expect("answers"),
            "the {:?} of a {} did not arrive in the background pass",
            file.variant,
            file.media_type
        );
    }
    for _ in 0..1_000 {
        let owed = phone
            .with_vault(|vault| Ok(vault.reindex_owed()?))
            .expect("the index drains");
        if owed == 0 {
            break;
        }
    }
    let found = phone
        .with_vault(|vault| {
            Ok(vault.read(|connection| {
                use centraid_search::Search as _;
                let door = centraid_search::SqliteDoor::open(connection, vault.words())
                    .expect("the restored vault opens for search");
                let request = centraid_search::EachRequest::new(["note".to_owned()], "marker", 10);
                Ok(door
                    .query_each(&centraid_search::Principal::Owner, &request)
                    .expect("the restored vault searches"))
            })?)
        })
        .expect("the restored vault reads");
    assert!(
        found.iter().any(|hit| hit.title == "A teaching note"),
        "search finds the note written before the backup: {found:?}"
    );
    let wire::response::Kind::FetchOriginal(fetched) = ask(
        &phone,
        wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
            paint_marks: false,
            content_hash: hex::decode(&film_handle.content_hash).expect("hex"),
        }),
    ) else {
        panic!("a fetch answers");
    };
    assert_eq!(fetched.outcome, wire::FetchOutcome::AlreadyHeld as i32);
    let landed = std::fs::read(&fetched.path).expect("reads");
    assert_eq!(landed.len(), film_bytes);
    assert_eq!(
        blake3::hash(&landed).to_hex().as_str(),
        film_handle.content_hash,
        "the original verifies against its hash"
    );
    assert!(
        bytes.is_complete(film_hash).expect("answers"),
        "the original arrived after the vault opened"
    );

    // ---- 5. THE LOST PHONE FREEZES ----------------------------------------
    let refused = old
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Drain(at_home())),
        })
        .expect_err("a superseded phone's pass is refused");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert!(status(&old).frozen);

    eprintln!(
        "restore drill across the gateway: {} files ({} derivatives, {} objects), {} tables, {} rows",
        files.len(),
        derivatives.len(),
        names.len(),
        lost.len(),
        lost.values().map(Vec::len).sum::<usize>(),
    );
}
