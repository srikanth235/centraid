//! What the iPhone's fill extension links (#1301): the rooms of `centraid_screens::room::fill_host` over the
//! sealed copy, behind four C functions, none of which can open a vault. The buffer, panic and status rules
//! are `crates/core-ffi/CONTRACT.md`'s, and nothing of that library is linked: its entry points could.

#![deny(unsafe_op_in_unsafe_fn)]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use centraid_api_proto::core_v1 as wire;
use centraid_ffi_buffer::{guarded, hand_over, reclaim, slice_of};
use centraid_screens::room::fill_host::FillHost;
use prost::Message as _;

/// The call completed.
pub const CENTRAID_FILL_OK: i32 = 0;
/// A pointer argument was null, or the folder was not an absolute path.
pub const CENTRAID_FILL_BAD_ARGUMENT: i32 = -1;
/// The bytes were not a `LockerFillCall`.
pub const CENTRAID_FILL_MALFORMED: i32 = -2;
/// A panic was caught. Close the pages.
pub const CENTRAID_FILL_PANICKED: i32 = -4;

/// Open the fill pages over the sealed copy in `folder`, an absolute path in UTF-8. Nothing is read until a
/// call asks, and a folder with no copy still opens: its pages say so.
///
/// # Safety
/// `folder` must point to `len` readable bytes for the call, and `out` to a writable slot for one pointer.
// SAFETY: `no_mangle` exports this under a name no other symbol in the library has; every raw pointer is
// null-checked or borrowed through `slice_of` before it is used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_fill_open(
    folder: *const u8,
    len: usize,
    out: *mut *mut FillHost,
) -> i32 {
    guarded(|| {
        if out.is_null() {
            return CENTRAID_FILL_BAD_ARGUMENT;
        }
        // SAFETY: the caller keeps the path readable through this call.
        let Some(bytes) = (unsafe { slice_of(folder, len) }) else {
            return CENTRAID_FILL_BAD_ARGUMENT;
        };
        let folder = Path::new(OsStr::from_bytes(bytes));
        if !folder.is_absolute() {
            return CENTRAID_FILL_BAD_ARGUMENT;
        }
        let host = Box::into_raw(Box::new(FillHost::at(folder)));
        // SAFETY: the caller provided a writable slot for one handle.
        unsafe { out.write(host) };
        CENTRAID_FILL_OK
    })
    .unwrap_or(CENTRAID_FILL_PANICKED)
}

/// Answer one `LockerFillCall` with one `LockerFillAnswered`, in a buffer for [`centraid_fill_free`]. A
/// refused call is answered as `not_done`, with nothing of what it carried.
///
/// # Safety
/// `host` must come from [`centraid_fill_open`] and not be closed, `req` must point to `len` readable bytes
/// for the call, and `out_buf` and `out_len` to separate writable slots.
// SAFETY: as for `centraid_fill_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_fill_call(
    host: *const FillHost,
    req: *const u8,
    len: usize,
    out_buf: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    guarded(|| {
        if out_buf.is_null() || out_len.is_null() {
            return CENTRAID_FILL_BAD_ARGUMENT;
        }
        // SAFETY: the caller keeps the host open and the request readable through this call.
        let (host, bytes) = unsafe { (host.as_ref(), slice_of(req, len)) };
        let (Some(host), Some(bytes)) = (host, bytes) else {
            return CENTRAID_FILL_BAD_ARGUMENT;
        };
        let Ok(call) = wire::LockerFillCall::decode(bytes) else {
            return CENTRAID_FILL_MALFORMED;
        };
        let answered = host.call(&call).unwrap_or(wire::LockerFillAnswered {
            kind: Some(wire::locker_fill_answered::Kind::NotDone(
                wire::LockerFillNotDone {},
            )),
        });
        // SAFETY: the caller supplied two distinct, writable output slots.
        unsafe { hand_over(answered.encode_to_vec(), out_buf, out_len) };
        CENTRAID_FILL_OK
    })
    .unwrap_or(CENTRAID_FILL_PANICKED)
}

/// Release a buffer [`centraid_fill_call`] gave, once.
///
/// # Safety
/// `buf` and `len` must be exactly what one call wrote, not released before.
// SAFETY: as for `centraid_fill_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_fill_free(buf: *mut u8, len: usize) {
    let _ = guarded(|| {
        if !buf.is_null() {
            // SAFETY: ownership of this exact allocation is returned once.
            unsafe { reclaim(buf, len) };
        }
    });
}

/// Close the pages and drop what they hold. The pointer is gone afterwards.
///
/// # Safety
/// `host` must come from [`centraid_fill_open`], and no call may be running on it.
// SAFETY: as for `centraid_fill_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn centraid_fill_close(host: *mut FillHost) -> i32 {
    guarded(|| {
        if host.is_null() {
            return CENTRAID_FILL_BAD_ARGUMENT;
        }
        // SAFETY: the box was made at open, and this consumes it once.
        drop(unsafe { Box::from_raw(host) });
        CENTRAID_FILL_OK
    })
    .unwrap_or(CENTRAID_FILL_PANICKED)
}
