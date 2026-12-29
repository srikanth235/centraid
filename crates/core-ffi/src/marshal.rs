//! Wire encoding and the raw pointer operations tested in
//! `tests/suite/marshal_miri.rs` without requiring SQLite.

use centraid_api_proto::core_v1 as wire;
use centraid_core::config::StorageKey;
use centraid_core::{CoreConfig, CoreError, Handle, Seed};
use prost::Message as _;

// ------------------------------------------------------------- encoding -----

/// Decode an envelope.
pub fn decode_envelope(bytes: &[u8]) -> Result<wire::Envelope, CoreError> {
    Ok(wire::Envelope::decode(bytes)?)
}

/// The request id and the request an envelope carries.
///
/// Returns `(Some(id), None)` for a `Cancel`, which names a request rather than
/// being one — the caller distinguishes the two and there is no third case that
/// reaches `call`.
#[allow(clippy::type_complexity)]
pub fn request_from_envelope(
    bytes: &[u8],
) -> Result<(Option<u64>, Option<wire::Request>), CoreError> {
    let envelope = decode_envelope(bytes)?;
    let id = (envelope.request_id != 0).then_some(envelope.request_id);
    match envelope.body {
        Some(wire::envelope::Body::Request(request)) => Ok((id, Some(request))),
        Some(wire::envelope::Body::Cancel(_)) => {
            // A CANCEL WITH NO ID names nothing. Refused rather than treated as
            // "cancel everything", which is a thing no caller meant.
            let Some(id) = id else {
                return Err(CoreError::InvalidRequest {
                    detail: "a Cancel carries request_id 0, which names no request".to_owned(),
                });
            };
            Ok((Some(id), None))
        }
        _ => Err(CoreError::Unsupported {
            type_url: "centraid.core.v1.Envelope".to_owned(),
        }),
    }
}

/// Encode a response into an envelope's bytes.
#[must_use]
pub fn encode_response(request_id: u64, response: wire::Response) -> Vec<u8> {
    wire::Envelope {
        request_id,
        body: Some(wire::envelope::Body::Response(response)),
    }
    .encode_to_vec()
}

/// An envelope with a response carrying no body — the answer to a `Cancel`.
#[must_use]
pub fn empty_response(request_id: u64) -> Vec<u8> {
    encode_response(request_id, wire::Response { kind: None })
}

/// Encode an error into an envelope's bytes.
#[must_use]
pub fn encode_error(request_id: u64, error: &CoreError) -> Vec<u8> {
    wire::Envelope {
        request_id,
        body: Some(wire::envelope::Body::Error(error.to_wire())),
    }
    .encode_to_vec()
}

/// Encode an event into an envelope's bytes.
///
/// Request id **zero**: an event is not an answer to anything, and stamping it
/// with an id would invite a shell to correlate it with a call it made.
#[must_use]
pub fn encode_event(event: wire::Event) -> Vec<u8> {
    wire::Envelope {
        request_id: 0,
        body: Some(wire::envelope::Body::Event(event)),
    }
    .encode_to_vec()
}

/// Read the open configuration out of JSON.
pub fn config_from_json(bytes: &[u8]) -> Result<CoreConfig, CoreError> {
    let text = std::str::from_utf8(bytes).map_err(|error| CoreError::InvalidRequest {
        detail: format!("the open configuration is not UTF-8: {error}"),
    })?;
    let parsed: serde_json::Value =
        serde_json::from_str(text).map_err(|error| CoreError::InvalidRequest {
            detail: format!("the open configuration is not JSON: {error}"),
        })?;
    // A SHELF'S DOOR (#1135, lane H2): `{"shelf": "<dir>"}` opens the core that
    // fronts every vault under the directory and holds none itself. The shell
    // names no vault file and no `path`; `create` is ignored (the front is
    // never a file) and so is `vault` (the shelf keys each vault it opens).
    let shelf = parsed
        .get("shelf")
        .and_then(serde_json::Value::as_str)
        .filter(|dir| !dir.trim().is_empty())
        .map(|dir| {
            let mut shelf = centraid_core::ShelfConfig::new(dir);
            shelf.dev_seed = parsed
                .get("devSeed")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            shelf
        });
    if let Some(shelf) = shelf {
        let mut config = CoreConfig::fronting(shelf);
        config.ui_thread_name = parsed
            .get("uiThreadName")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        config.expected_digest = parsed
            .get("expectedIdentity")
            .and_then(serde_json::Value::as_str)
            .filter(|digest| !digest.trim().is_empty())
            .map(str::to_owned);
        config.without_vault = parsed
            .get("restoreDamaged")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        return Ok(config);
    }
    let path = parsed
        .get("path")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| CoreError::InvalidRequest {
            detail: "the open configuration names no `path`".to_owned(),
        })?;
    // NO `role` KEY (#1029 §1). A shell used to name one — `gateway`,
    // `seat-replicated`, `seat-thin` — and the core branched on it. The phone
    // is the only host that opens a vault (#1029 §6), so there is one kind of
    // core and a `role` a shell still sent would be a word nothing reads. It
    // is IGNORED rather than refused: an older shell against a newer core is
    // exactly the version-skew case the handshake exists for, and refusing the
    // open would turn a stale key into a product that will not start.
    let mut config = CoreConfig {
        path: std::path::PathBuf::from(path),
        ui_thread_name: parsed
            .get("uiThreadName")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        // DEFAULTS TO THE ROLE, not to `true`: a seat whose snapshot has not
        // landed must not quietly get an empty vault, which would be a product
        // that opens and shows nothing.
        create: false,
        // NEITHER IS SETTABLE ACROSS THE ABI, on purpose. A clock is a `dyn`
        // trait object and a shell has no way to hand one over the C boundary;
        // and a shipped gateway wants the system clock, which is what `None`
        // is. `CoreConfig::with_clock` is for a test, a simulation or a fixture
        // freezer — callers that are Rust.
        clock: None,
        ids: None,
        // THE ONE IDENTITY CHECK A SHELL CAN MAKE (#1020 Artifacts, D-1020-G2;
        // wave 3 lane E finding 3). A shell that linked a prebuilt core passes
        // the digest its OWN build recorded and `Core::open` refuses a
        // mismatch. Absent means the caller claimed no expectation, which is
        // not a match — it is unchecked, and `require_digest` says so.
        expected_digest: parsed
            .get("expectedIdentity")
            .and_then(serde_json::Value::as_str)
            .filter(|digest| !digest.trim().is_empty())
            .map(str::to_owned),
        // THE VAULT'S SEED AND ITS INDEX (#1029 W15, `CONTRACT.md` §4b). Out
        // of the shell's secure store, for the length of this call; nothing
        // here writes it anywhere. Absent is a core that cannot seal and says
        // so — see `centraid_core::config::CoreConfig::seed`.
        seed: vault_seed(&parsed)?,
        // NO `device` KEY (#1080). A shell used to hand back the device secret
        // a pair or a restore minted, for signing requests to the laptop; a
        // gateway now admits a phone by the bearer token the ledger keeps, so
        // nothing reads one. It is IGNORED rather than refused, for the reason
        // `role` is above.
        //
        // THE STAGING CEILING IS NOT SETTABLE ACROSS THE ABI: a phone's staging area
        // is bounded by its free space and 512 MiB, and a smaller ceiling is a
        // drill's (`CoreConfig::with_export_ceiling`).
        export_ceiling: None,
        shelf: None,
        // THE ADDITIVE KEY A SHELL SENDS ONLY AFTER `VAULT_DAMAGED` (decision 35, `CONTRACT.md`
        // §4a: an older core ignores it): a handle over the same path that opens no vault and
        // never reads the damaged file.
        without_vault: parsed
            .get("restoreDamaged")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        pkarr_relays: None,
        fast_test: false,
        fill_only: fill_only(&parsed)?,
    };
    // DEFAULTS TO CREATING, because a shell that named a path and said nothing
    // else is founding a vault there — which is what the phone does now
    // (#1029 §1). A shell opening a vault a restore is about to write passes
    // `create: false` and is answered "there is nothing here" rather than
    // being handed a silently empty one.
    config.create = parsed
        .get("create")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    Ok(config)
}

fn fill_only(parsed: &serde_json::Value) -> Result<Option<StorageKey>, CoreError> {
    let refuse = |detail: &str| CoreError::InvalidRequest {
        detail: detail.to_owned(),
    };
    let only = match parsed.get("fillOnly") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| refuse("`fillOnly` is not true or false"))?,
    };
    let Some(key) = parsed.get("storageKey") else {
        return Ok(only.then(StorageKey::default));
    };
    if !only {
        return Err(refuse("`storageKey` belongs to a `fillOnly` open"));
    }
    key.as_str()
        .and_then(StorageKey::from_hex)
        .map(Some)
        .ok_or_else(|| refuse("`storageKey` is not 64 hex characters"))
}

/// `{"vault": {"seed": "<128 lowercase hex>", "index": 0}}`.
///
/// **Present and unreadable IS an error** (`CONTRACT.md` §4b): carrying on
/// without it would leave a shell believing it had unlocked a core that cannot
/// seal a single byte, and the member would find that out on the day their
/// phone is gone.
fn vault_seed(parsed: &serde_json::Value) -> Result<Option<(Seed, u32)>, CoreError> {
    let Some(vault) = parsed.get("vault") else {
        return Ok(None);
    };
    let refuse = |detail: String| CoreError::InvalidRequest { detail };
    let hex_text = vault
        .get("seed")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| refuse("`vault` carries no `seed`".to_owned()))?;
    let raw = hex::decode(hex_text.trim())
        .map_err(|error| refuse(format!("the vault seed is not hex: {error}")))?;
    let raw: [u8; centraid_core::SEED_BYTES] = raw.try_into().map_err(|_| {
        refuse(format!(
            "a vault seed is {} bytes",
            centraid_core::SEED_BYTES
        ))
    })?;
    let index = vault
        .get("index")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| refuse("`vault` carries no `index`".to_owned()))?;
    let index = u32::try_from(index)
        .map_err(|_| refuse("a vault index is a 32-bit unsigned integer".to_owned()))?;
    Ok(Some((Seed::from_bytes(raw), index)))
}

// --------------------------------------------------------------- unsafe -----

/// Borrow `len` bytes at `data`.
///
/// `None` for a null pointer with a non-zero length. A null pointer with length
/// **zero** is the empty slice, because that is what a shell passing "no
/// configuration" naturally produces and refusing it would be a boundary
/// nobody tested.
///
/// # Safety
///
/// When `len > 0`, `data` must point to `len` initialised bytes that stay valid
/// and unmutated for the returned slice's lifetime. The slice is **borrowed**:
/// this library keeps nothing past the call that made it.
// SAFETY: `unsafe` because the caller must uphold the `# Safety` contract
// above; the one unsafe operation in the body carries its own note.
#[must_use]
pub unsafe fn slice_of<'bytes>(data: *const u8, len: usize) -> Option<&'bytes [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if data.is_null() || len > isize::MAX as usize {
        return None;
    }
    // SAFETY: `0 < len <= isize::MAX` and `data` is non-null, and the caller's
    // contract promises `len` initialised bytes valid for the borrow.
    Some(unsafe { std::slice::from_raw_parts(data, len) })
}

/// Take a shared owner before waiting on the core or running callbacks.
///
/// # Safety
///
/// A non-null pointer must refer to a handle from `centraid_open`. The caller
/// must prevent `centraid_close` from freeing the box until this clone returns.
#[must_use]
pub unsafe fn clone_handle(handle: *mut Handle) -> Option<Handle> {
    // SAFETY: the caller keeps any non-null box live and shared for this
    // borrow only. The returned handle owns its own reference to the state.
    unsafe { handle.as_ref() }.cloned()
}

/// Hand a buffer to the caller, transferring ownership.
///
/// Uses `Box<[u8]>` (or a 1-byte `Box<u8>` sentinel for `len == 0`) so the
/// allocation layout is exact regardless of allocator over-allocation.
///
/// # Safety
///
/// `out_buf` and `out_len` must point to separate, aligned, writable slots for a
/// pointer and a `usize`. The caller owns the buffer afterwards and must release
/// it with `centraid_free`, and with nothing else.
// SAFETY: `unsafe` because the caller must uphold the `# Safety` contract
// above; the one unsafe operation in the body carries its own note.
pub unsafe fn hand_over(bytes: Vec<u8>, out_buf: *mut *mut u8, out_len: *mut usize) {
    let len = bytes.len();
    let pointer = if len == 0 {
        Box::into_raw(Box::new(0_u8))
    } else {
        let boxed: Box<[u8]> = bytes.into_boxed_slice();
        Box::into_raw(boxed).cast::<u8>()
    };
    // SAFETY: both pointers are the caller's promise above, checked non-null by
    // every entry point before it reaches here.
    unsafe {
        out_buf.write(pointer);
        out_len.write(len);
    }
}

/// Reclaim a buffer `hand_over` gave out.
///
/// The inverse of [`hand_over`], and the thing `centraid_free` is.
///
/// # Safety
///
/// `buf` must be non-null and a pointer [`hand_over`] produced, with the exact
/// `len` it reported, not yet reclaimed.
// SAFETY: `unsafe` because the caller must uphold the `# Safety` contract
// above; the one unsafe operation in the body carries its own note.
pub unsafe fn reclaim(buf: *mut u8, len: usize) {
    // SAFETY: `hand_over` produced either `Box::into_raw(Box::new(0_u8))` for
    // `len == 0` or `Box::into_raw(Box<[u8]>)` of exact length `len`.
    unsafe {
        if len == 0 {
            drop(Box::from_raw(buf));
        } else {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(buf, len)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CONFIGURATION IS A PATH AND A CHOICE ABOUT CREATING (#1029 §1).
    ///
    /// The enrolment record — the endpoint secret, the gateway address, the
    /// relay decision, the enrolled public key — is gone with the pairing it
    /// described, and so is `role`. What is left is what a phone actually
    /// needs to open its own vault.
    #[test]
    fn a_configuration_defaults_to_founding_and_an_explicit_choice_wins() {
        let founding = config_from_json(br#"{"path":"/tmp/v.db"}"#).expect("it parses");
        assert!(founding.create, "a shell that names a path founds a vault");
        assert!(
            !config_from_json(br#"{"path":"/tmp/v.db","create":false}"#)
                .expect("parses")
                .create,
            "a shell waiting on a restore must not be handed an empty vault"
        );
    }

    /// THE SHELL HANDS OVER A DIRECTORY, NOT A VAULT (#1135, lane H2): the core
    /// that opens is the front of a shelf, holds no vault and is never created.
    /// Decision 35: the additive `restoreDamaged` key asks for a handle that opens no vault at
    /// `path`; absent, a shell gets an ordinary open.
    #[test]
    fn restore_damaged_opens_no_vault_at_the_path() {
        let plain = config_from_json(br#"{"path":"/data/vault.db"}"#).expect("parses");
        assert!(!plain.without_vault);
        let damaged = config_from_json(br#"{"path":"/data/vault.db","restoreDamaged":true}"#)
            .expect("parses");
        assert!(damaged.without_vault);
        assert_eq!(damaged.path, std::path::PathBuf::from("/data/vault.db"));
    }

    #[test]
    fn a_fill_only_open_takes_the_storage_key_and_quotes_none_it_cannot_read() {
        let key = "5a".repeat(32);
        let plain = config_from_json(br#"{"path":"/data/vault.db"}"#).expect("parses");
        assert!(plain.fill_only.is_none());
        let bare = config_from_json(br#"{"path":"/data/vault.db","fillOnly":true}"#)
            .expect("parses")
            .fill_only
            .expect("fills only");
        assert!(bare.0.is_none());
        let sealed = config_from_json(
            format!(r#"{{"path":"/data/vault.db","fillOnly":true,"storageKey":"{key}"}}"#)
                .as_bytes(),
        )
        .expect("parses")
        .fill_only
        .expect("fills only");
        assert_eq!(**sealed.0.as_ref().expect("a key"), [0x5a; 32]);
        for wrong in [
            format!(r#"{{"path":"/v.db","storageKey":"{key}"}}"#),
            format!(r#"{{"path":"/v.db","fillOnly":false,"storageKey":"{key}"}}"#),
            format!(r#"{{"path":"/v.db","fillOnly":"yes","storageKey":"{key}"}}"#),
            format!(r#"{{"path":"/v.db","fillOnly":true,"storageKey":"{key}5a"}}"#),
            r#"{"path":"/v.db","fillOnly":true,"storageKey":7}"#.to_owned(),
        ] {
            let error = config_from_json(wrong.as_bytes())
                .err()
                .expect("refused")
                .to_string();
            assert!(!error.contains("5a5a"), "{error}");
        }
    }

    /// #1214, S-1: the damaged screen's reopen names the shelf, and the key reaches it.
    #[test]
    fn restore_damaged_reaches_a_shelf() {
        let plain = config_from_json(br#"{"shelf":"/data/vaults"}"#).expect("parses");
        assert!(!plain.without_vault);
        let damaged =
            config_from_json(br#"{"shelf":"/data/vaults","restoreDamaged":true}"#).expect("parses");
        assert!(damaged.without_vault);
        assert!(damaged.shelf.is_some());
    }

    #[test]
    fn a_shelf_is_a_directory_and_the_front_core_is_never_created() {
        let config = config_from_json(
            br#"{"shelf":"/data/vaults","create":true,"devSeed":"ab","uiThreadName":"main"}"#,
        )
        .expect("it parses");
        let shelf = config.shelf.as_ref().expect("a shelf");
        assert_eq!(shelf.dir, std::path::PathBuf::from("/data/vaults"));
        assert_eq!(shelf.dev_seed.as_deref(), Some("ab"));
        assert!(!config.create, "the front is never a file");
        assert_eq!(
            config.path,
            std::path::PathBuf::from("/data/vaults/custody-probe.sqlite3")
        );
        assert_eq!(config.ui_thread_name.as_deref(), Some("main"));
        assert!(
            config_from_json(br#"{"shelf":"  "}"#).is_err(),
            "a blank directory names no shelf"
        );
    }

    /// A `role` A SHELL STILL SENDS IS IGNORED, NOT REFUSED (#1029 §1).
    ///
    /// An older shell against a newer core is the version-skew case the
    /// handshake exists for, and refusing the open over a key nothing reads
    /// would turn a stale word into a product that will not start.
    #[test]
    fn a_role_left_over_from_an_older_shell_does_not_change_the_open() {
        let stale = config_from_json(br#"{"path":"/tmp/s.db","role":"seat-thin"}"#)
            .expect("an older shell's key is ignored");
        assert_eq!(stale.path, std::path::PathBuf::from("/tmp/s.db"));
        assert!(stale.create);
        assert!(
            config_from_json(br#"{"role":"gateway"}"#).is_err(),
            "no path"
        );
        assert!(config_from_json(b"not json").is_err());
        assert!(config_from_json(&[0xff, 0xfe]).is_err(), "not UTF-8");
    }

    /// `expectedIdentity` CROSSES THE ABI, and an empty one is not an
    /// expectation (#1020 Artifacts, D-1020-G2; wave 3 lane E finding 3).
    ///
    /// A shell that linked a prebuilt core has no other way to say which core
    /// its own build was made against. Absent or blank is "not checked" rather
    /// than "matched": `Core::open` then skips the comparison instead of
    /// passing an empty string to `require_digest`, which refuses one.
    #[test]
    fn an_expected_identity_crosses_the_abi_and_a_blank_one_is_not_an_expectation() {
        let config =
            config_from_json(br#"{"path":"/tmp/v.db","expectedIdentity":"abc123"}"#).expect("ok");
        assert_eq!(config.expected_digest.as_deref(), Some("abc123"));
        for blank in [
            &br#"{"path":"/tmp/v.db"}"#[..],
            &br#"{"path":"/tmp/v.db","expectedIdentity":""}"#[..],
            &br#"{"path":"/tmp/v.db","expectedIdentity":"   "}"#[..],
        ] {
            assert!(
                config_from_json(blank)
                    .expect("ok")
                    .expected_digest
                    .is_none(),
                "a blank expectation is unchecked, never a match"
            );
        }
    }

    #[test]
    fn a_cancel_with_request_id_zero_names_nothing_and_is_refused() {
        let bytes = wire::Envelope {
            request_id: 0,
            body: Some(wire::envelope::Body::Cancel(wire::Cancel {})),
        }
        .encode_to_vec();
        assert!(request_from_envelope(&bytes).is_err());
    }

    #[test]
    fn a_cancel_with_an_id_carries_the_id_and_no_request() {
        let bytes = wire::Envelope {
            request_id: 7,
            body: Some(wire::envelope::Body::Cancel(wire::Cancel {})),
        }
        .encode_to_vec();
        assert_eq!(
            request_from_envelope(&bytes).expect("it reads"),
            (Some(7), None)
        );
    }

    #[test]
    fn a_response_shaped_envelope_reaching_call_is_unsupported() {
        // A shell that sent back what it received. Refused rather than
        // interpreted, because interpreting it is how a loop starts.
        let bytes = wire::Envelope {
            request_id: 1,
            body: Some(wire::envelope::Body::Response(wire::Response {
                kind: None,
            })),
        }
        .encode_to_vec();
        assert!(matches!(
            request_from_envelope(&bytes),
            Err(CoreError::Unsupported { .. })
        ));
    }

    #[test]
    fn an_event_is_stamped_with_request_id_zero() {
        let bytes = encode_event(wire::Event { kind: None });
        let envelope = decode_envelope(&bytes).expect("it decodes");
        assert_eq!(
            envelope.request_id, 0,
            "an event answers nothing, and an id would invite a shell to correlate it"
        );
    }

    #[test]
    fn garbage_bytes_are_a_decode_error_and_not_a_panic() {
        // Field 1 as a varint with a continuation bit and no continuation.
        assert!(decode_envelope(&[0x08, 0xff]).is_err());
        assert!(request_from_envelope(&[0x08, 0xff]).is_err());
    }
}
