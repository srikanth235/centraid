//! The five C entry points shared by the phone shells. See the
//! [ABI contract](../CONTRACT.md) for ownership, concurrency and shutdown.
//! Only the open configuration is JSON. Requests, answers and events are
//! protobuf envelopes carried as pointer/length pairs.

#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(target_os = "android")]
mod logcat;
pub mod marshal;

use std::panic::AssertUnwindSafe;

use centraid_core::{Core, CoreError, Handle};

/// Run `operation`, and answer `None` when it panicked: no panic crosses the C ABI.
pub fn guarded<T>(operation: impl FnOnce() -> T) -> Option<T> {
    match std::panic::catch_unwind(AssertUnwindSafe(operation)) {
        Ok(value) => Some(value),
        Err(payload) => {
            // A custom panic payload can itself panic on drop. Never let a
            // secondary payload run another destructor across the ABI.
            if let Err(secondary) = std::panic::catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                std::mem::forget(secondary);
            }
            None
        }
    }
}

/// The call completed. The out-buffer, if there is one, holds the answer.
pub const CENTRAID_OK: i32 = 0;
/// A pointer argument was null, or a length was impossible.
pub const CENTRAID_BAD_ARGUMENT: i32 = -1;
/// The bytes were not a decodable `Envelope`.
pub const CENTRAID_MALFORMED: i32 = -2;
/// The handle is closed. Distinct from [`CENTRAID_PANICKED`]: a closed handle
/// was closed on purpose and a poisoned one was not.
pub const CENTRAID_CLOSED: i32 = -3;
/// A panic was caught. The handle is poisoned; restart the core.
pub const CENTRAID_PANICKED: i32 = -4;
/// `next_event` returned with nothing, because its timeout elapsed. **Not an
/// error** — it is negative only because every non-`OK` code is, and a caller
/// that treats it as a failure will restart the core once a second.
pub const CENTRAID_TIMEOUT: i32 = -5;
/// `centraid_open` found the vault file damaged (a failed `quick_check`, or a page SQLite cannot
/// read). Only `open` returns it. The file is untouched and no handle is written; the shell offers
/// a restore. Added after the first five, so every other code keeps its value.
pub const CENTRAID_VAULT_DAMAGED: i32 = -6;

/// Open a core using `len` bytes of UTF-8 JSON. Never log the configuration or its secrets.
///
/// For one vault, supply `path`. Optional `create` defaults to true. The optional `vault`
/// object carries `seed` (128 hex characters) and `index`.
///
/// The phone supplies a `shelf` directory. The library opens the vaults under it with
/// the phone's secrets and routes calls to the front vault. This form ignores `path`,
/// `create` and `vault`. A debug build can receive a demo seed through `devSeed`.
///
/// A process that only fills in other apps adds `fillOnly` to the single-vault form, and
/// `storageKey` (64 hex characters) when the vault's file is sealed (`CONTRACT.md` §4a).
///
/// Both forms accept `uiThreadName`, `expectedIdentity` and `restoreDamaged`.
/// Set `restoreDamaged` to true to get a recovery handle without opening the damaged
/// vault. It defaults to false.
///
/// `expectedIdentity` checks the loaded artifact before opening. A mismatch is
/// refused. A missing digest leaves identity unchecked. The single-vault seed
/// comes from the shell's secure store (see `CONTRACT.md` §4b).
///
/// On success, release the returned handle exactly once through [`centraid_close`].
/// On failure, `out` is untouched.
///
/// # Safety
///
/// For nonzero `len`, `config` must address that many initialized bytes in
/// one allocation, readable and unchanged through the call. A null pointer
/// with nonzero length is refused. A non-null `out` must point to a separate,
/// aligned, writable slot for one handle.
// SAFETY: `no_mangle` exports this under its `centraid_`-prefixed name, which
// no other symbol in the library shares; the function is `unsafe` because the
// caller must uphold the `# Safety` contract above, and every raw pointer is
// null-checked or borrowed through `marshal` before it is used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_open(
    config: *const u8,
    len: usize,
    out: *mut *mut Handle,
) -> i32 {
    guarded(|| {
        if out.is_null() {
            return CENTRAID_BAD_ARGUMENT;
        }
        // SAFETY: the caller keeps the configuration readable through open.
        let Some(bytes) = (unsafe { marshal::slice_of(config, len) }) else {
            return CENTRAID_BAD_ARGUMENT;
        };
        match open(bytes) {
            Ok(handle) => {
                let boxed = Box::into_raw(Box::new(handle));
                // SAFETY: the caller provided a writable slot for one handle.
                unsafe { out.write(boxed) };
                CENTRAID_OK
            }
            Err(error) => {
                let code = code_for_open(&error);
                tracing::warn!("centraid_open refused with {code}: {error}");
                code
            }
        }
    })
    .unwrap_or_else(|| {
        let _ = guarded(|| tracing::warn!("centraid_open panicked; no handle was produced"));
        CENTRAID_PANICKED
    })
}

fn open(bytes: &[u8]) -> Result<Handle, CoreError> {
    #[cfg(target_os = "android")]
    logcat::install();
    let handle = Core::open(marshal::config_from_json(bytes)?)?;
    // The shelf opens additional vaults later. Each one needs the same
    // process-wide model host and its own byte store, when available.
    let prepare = |handle: &Handle| {
        #[cfg(feature = "llama")]
        handle
            .assist()
            .use_host(centraid_assist_llama::process_host());
        if handle.holds_a_replica()
            && let Err(error) = handle.open_own_bytes(handle.path().with_extension("bytes"))
        {
            tracing::warn!("byte store unavailable; text remains usable: {error}");
        }
    };
    centraid_screens::attach_with(&handle, std::sync::Arc::new(prepare));
    prepare(&handle);
    Ok(handle)
}

/// Answer one request.
///
/// Pass a protobuf request or cancellation envelope. Initialize output slots
/// to null and zero. A non-null result is an owned response or error envelope.
/// Release it once with [`centraid_free`] and the returned length, even on failure.
///
/// # Safety
///
/// A non-null `handle` must come from [`centraid_open`] and stay live through
/// this call. Concurrent calls are allowed. For nonzero `len`, `req` must address
/// that many initialized bytes in one allocation, readable and unchanged
/// through the call. A null pointer with nonzero length is refused.
/// Non-null `out_buf` and `out_len` must point to separate, aligned, writable
/// slots for a pointer and a size. Neither may alias the handle or request.
// SAFETY: `no_mangle` exports this under its `centraid_`-prefixed name, which
// no other symbol in the library shares; the function is `unsafe` because the
// caller must uphold the `# Safety` contract above, and every raw pointer is
// null-checked or borrowed through `marshal` before it is used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_call(
    handle: *mut Handle,
    req: *const u8,
    len: usize,
    out_buf: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    let call = |core: &Handle, answer_id: &mut u64| {
        // SAFETY: the caller keeps the request readable until this call returns.
        let Some(bytes) = (unsafe { marshal::slice_of(req, len) }) else {
            return Reply::Status(CENTRAID_BAD_ARGUMENT);
        };
        match dispatch(core, bytes, answer_id) {
            Ok(encoded) => Reply::Buffer(CENTRAID_OK, encoded),
            Err(error) => {
                Reply::Buffer(code_for(&error), marshal::encode_error(*answer_id, &error))
            }
        }
    };
    // SAFETY: the handle and output slots satisfy the caller contract above.
    unsafe { respond(handle, out_buf, out_len, "call", call) }
}

fn dispatch(core: &Handle, bytes: &[u8], answer_id: &mut u64) -> Result<Vec<u8>, CoreError> {
    let (request_id, request) = marshal::request_from_envelope(bytes)?;
    *answer_id = request_id.unwrap_or(0);
    if let Some(cancel_id) = request_id.filter(|_| request.is_none()) {
        core.cancel(cancel_id)?;
        return Ok(marshal::empty_response(cancel_id));
    }
    let request = request.ok_or_else(|| CoreError::Unsupported {
        type_url: "centraid.core.v1.Envelope".to_owned(),
    })?;
    let response = match request_id {
        Some(id) if id != 0 => core.call_with_id(&request, id)?,
        _ => core.call(&request)?,
    };
    Ok(marshal::encode_response(*answer_id, response))
}

/// Wait for the next event, up to `timeout_ms`.
///
/// Initialize output slots to null and zero. [`CENTRAID_TIMEOUT`] leaves them
/// untouched. Release every non-null result with [`centraid_free`], including
/// an error envelope returned with [`CENTRAID_PANICKED`].
///
/// # Safety
///
/// The output slots follow [`centraid_call`]'s rules. Keep the handle live
/// through entry. Once waiting, the reader owns a shared reference to the
/// core and [`centraid_close`] may wake it. If entry cannot be synchronized,
/// stop polling and join the reader before closing the handle.
// SAFETY: `no_mangle` exports this under its `centraid_`-prefixed name, which
// no other symbol in the library shares; the function is `unsafe` because the
// caller must uphold the `# Safety` contract above, and every raw pointer is
// null-checked or borrowed through `marshal` before it is used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_next_event(
    handle: *mut Handle,
    timeout_ms: u32,
    out_buf: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    let read = |core: &Handle, _: &mut u64| match core
        .next_event(std::time::Duration::from_millis(u64::from(timeout_ms)))
    {
        Ok(Some(event)) => Reply::Buffer(CENTRAID_OK, marshal::encode_event(event)),
        Ok(None) => Reply::Status(CENTRAID_TIMEOUT),
        Err(error @ CoreError::Poisoned { .. }) => {
            Reply::Buffer(CENTRAID_PANICKED, marshal::encode_error(0, &error))
        }
        Err(error) => Reply::Status(code_for(&error)),
    };
    // SAFETY: the handle and output slots satisfy the caller contract above.
    unsafe { respond(handle, out_buf, out_len, "next_event", read) }
}

enum Reply {
    Status(i32),
    Buffer(i32, Vec<u8>),
}

/// # Safety
///
/// The handle and output slots must meet [`centraid_call`]'s preconditions.
unsafe fn respond(
    handle: *mut Handle,
    out_buf: *mut *mut u8,
    out_len: *mut usize,
    operation: &str,
    run: impl FnOnce(&Handle, &mut u64) -> Reply,
) -> i32 {
    guarded(|| {
        if out_buf.is_null() || out_len.is_null() {
            return CENTRAID_BAD_ARGUMENT;
        }
        // SAFETY: the caller keeps the boxed handle alive through entry.
        let Some(core) = (unsafe { marshal::clone_handle(handle) }) else {
            return CENTRAID_BAD_ARGUMENT;
        };
        let mut request_id = 0;
        // Keep even panic reporting and release of the last owner inside
        // the outer guard. Publish the buffer only after both have finished.
        let reply = guarded(|| run(&core, &mut request_id)).unwrap_or_else(|| {
            let error = CoreError::Poisoned {
                diagnostic_id: core.poison(operation),
            };
            Reply::Buffer(CENTRAID_PANICKED, marshal::encode_error(request_id, &error))
        });
        drop(core);
        match reply {
            Reply::Status(code) => code,
            Reply::Buffer(code, bytes) => {
                // SAFETY: the caller supplied two distinct, writable output slots.
                unsafe { marshal::hand_over(bytes, out_buf, out_len) };
                code
            }
        }
    })
    .unwrap_or(CENTRAID_PANICKED)
}

/// Release a buffer this library allocated.
///
/// A null pointer is a no-op.
///
/// # Safety
///
/// A non-null `buf` must be a live allocation returned by this library, with
/// exactly the reported `len`. No borrow of the buffer may survive this call.
/// Never free the same allocation twice.
// SAFETY: `no_mangle` exports this under its `centraid_`-prefixed name, which
// no other symbol in the library shares; the function is `unsafe` because the
// caller must uphold the `# Safety` contract above, and every raw pointer is
// null-checked or borrowed through `marshal` before it is used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_free(buf: *mut u8, len: usize) {
    let _ = guarded(|| {
        if !buf.is_null() {
            // SAFETY: ownership of this exact allocation was returned once.
            unsafe { marshal::reclaim(buf, len) };
        }
    });
}

/// Close a core and release its handle.
///
/// Wake waiting event readers. Accepted events precede [`CENTRAID_CLOSED`].
///
/// # Safety
///
/// A non-null handle must come from [`centraid_open`]. Finish outstanding
/// calls and prevent new entries before closing it. Already waiting event
/// readers are allowed (see [`centraid_next_event`]). The pointer is consumed
/// even on error. Clear the caller's copy and never reuse it.
// SAFETY: `no_mangle` exports this under its `centraid_`-prefixed name, which
// no other symbol in the library shares; the function is `unsafe` because the
// caller must uphold the `# Safety` contract above, and every raw pointer is
// null-checked or borrowed through `marshal` before it is used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_close(handle: *mut Handle) -> i32 {
    guarded(|| {
        if handle.is_null() {
            return CENTRAID_BAD_ARGUMENT;
        }
        // SAFETY: close consumes the sole box allocated at open, exactly once.
        let boxed = unsafe { Box::from_raw(handle) };
        boxed.close();
        CENTRAID_OK
    })
    .unwrap_or(CENTRAID_PANICKED)
}

/// The status code one core error becomes.
fn code_for(error: &CoreError) -> i32 {
    match error {
        CoreError::Closed => CENTRAID_CLOSED,
        CoreError::Poisoned { .. } => CENTRAID_PANICKED,
        CoreError::Decode(_) => CENTRAID_MALFORMED,
        CoreError::InvalidRequest { .. } => CENTRAID_BAD_ARGUMENT,
        // EVERYTHING ELSE IS A SUCCESSFUL CALL WITH A REFUSING ANSWER. The
        // reason is in the response bytes' closed `ErrorCode`, which is what a
        // shell branches on; collapsing them into status codes here would be a
        // second, smaller error vocabulary for the shell to learn.
        _ => CENTRAID_OK,
    }
}

/// The status code one core error becomes **at `open`**, where there is no
/// response body to carry a reason (#1029 W5).
///
/// ## The bug this exists for
///
/// [`centraid_open`] used [`code_for`], and [`code_for`]'s last arm is
/// `_ => CENTRAID_OK` — which is right for [`centraid_call`], where a refusal
/// travels as an encoded `Error` in the out-buffer and the status code says only
/// whether the CALL worked. **`open` has no out-buffer.** So every refusal that
/// was not one of the five named arms came back as `CENTRAID_OK` with a null
/// handle, which is exactly what [`code_for`]'s own comment says open must never
/// do — the shell reads a success and has nothing to read it from.
///
/// It was reachable from an ordinary case, not a contrived one: open a file that
/// is not a Centraid vault (`VaultError::NotAVault` — a `.db` copied away from
/// its `-wal` sidecar has `application_id 0`) and the JNA binding answered
/// "`centraid_open` returned OK and a null handle". `AbiRoundTripSpec`'s
/// two-paths assertion had been failing on precisely that, unseen: the spec's
/// stale event-drain expectation failed the test a dozen lines earlier.
///
/// ## The mapping
///
/// The named codes keep their meanings and **everything else is
/// [`CENTRAID_BAD_ARGUMENT`]**: from a caller's side, an open that will not
/// produce a handle is an argument — a path, a create flag, a digest — this core
/// cannot open. It is still not an error vocabulary (the ABI has six codes and
/// `CONTRACT.md` governs the table); the reason is in the log line the core
/// already emits.
fn code_for_open(error: &CoreError) -> i32 {
    if matches!(
        error,
        CoreError::Vault(centraid_vault::VaultError::Damaged { .. })
    ) {
        return CENTRAID_VAULT_DAMAGED;
    }
    match code_for(error) {
        CENTRAID_OK => CENTRAID_BAD_ARGUMENT,
        code => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarded_operation_contains_panics_while_releasing_the_payload() {
        struct Fault;
        impl Drop for Fault {
            fn drop(&mut self) {
                panic!("test panic while dropping the payload");
            }
        }
        assert!(guarded::<()>(|| std::panic::panic_any(Fault)).is_none());
        assert_eq!(guarded(|| 7), Some(7));
    }

    #[test]
    fn a_panicking_open_diagnostic_leaves_the_handle_untouched() {
        let subscriber = tracing_subscriber::fmt()
            .with_writer(|| -> std::io::Sink { panic!("test diagnostic writer failed") })
            .finish();
        let config = b"{}";
        let mut handle = std::ptr::null_mut();
        let status = tracing::subscriber::with_default(subscriber, || {
            // SAFETY: live configuration bytes and a distinct writable handle slot.
            unsafe { centraid_open(config.as_ptr(), config.len(), &raw mut handle) }
        });
        assert_eq!(status, CENTRAID_PANICKED);
        assert!(handle.is_null());
    }
}
