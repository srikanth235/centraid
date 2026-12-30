//! How a buffer and a panic cross a C ABI: the rules of `crates/core-ffi/CONTRACT.md`, clauses 1, 2 and 9,
//! shared by the libraries that keep them. It knows nothing of the core, so the iPhone's fill extension
//! links these rules without the entry points that open a vault (#1301).

#![deny(unsafe_op_in_unsafe_fn)]

use std::panic::AssertUnwindSafe;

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

/// Hand a buffer to the caller, transferring ownership.
///
/// Uses `Box<[u8]>` (or a 1-byte `Box<u8>` sentinel for `len == 0`) so the
/// allocation layout is exact regardless of allocator over-allocation.
///
/// # Safety
///
/// `out_buf` and `out_len` must point to separate, aligned, writable slots for a
/// pointer and a `usize`. The caller owns the buffer afterwards and must release
/// it with the library's free, and with nothing else.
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
/// The inverse of [`hand_over`], and the thing a library's free is.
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
}
