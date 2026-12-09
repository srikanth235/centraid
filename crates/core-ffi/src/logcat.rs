//! The core's tracing, routed to logcat while `debug.centraid.log` names a filter.
//!
//! `adb shell setprop debug.centraid.log "noq=trace,iroh=debug,centraid=debug"`, then start the
//! app: the filter is read once, as the first core opens. Unset, nothing is installed and nothing
//! is logged.

use std::ffi::{CStr, CString, c_char, c_int};
use std::io::Write;
use std::sync::Once;

const PROP_VALUE_MAX: usize = 92;
const TAG: &CStr = c"centraid";
const DEBUG: c_int = 3;

#[link(name = "log")]
unsafe extern "C" {}

struct Logcat(Vec<u8>);

impl Write for Logcat {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Logcat {
    fn drop(&mut self) {
        let line: Vec<u8> = self.0.iter().copied().filter(|byte| *byte != 0).collect();
        if let Ok(text) = CString::new(line) {
            unsafe extern "C" {
                fn __android_log_write(p: c_int, tag: *const c_char, text: *const c_char) -> c_int;
            }
            // SAFETY: both pointers are NUL-terminated strings alive for the call.
            unsafe { __android_log_write(DEBUG, TAG.as_ptr(), text.as_ptr()) };
        }
    }
}

struct Lines;

impl tracing_subscriber::fmt::MakeWriter<'_> for Lines {
    type Writer = Logcat;

    fn make_writer(&self) -> Logcat {
        Logcat(Vec::new())
    }
}

fn filter() -> Option<String> {
    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
    }
    let mut value = [0 as c_char; PROP_VALUE_MAX];
    // SAFETY: the name is NUL-terminated and `value` holds the platform's maximum.
    let length =
        unsafe { __system_property_get(c"debug.centraid.log".as_ptr(), value.as_mut_ptr()) };
    if length <= 0 {
        return None;
    }
    // SAFETY: the platform wrote a NUL-terminated string into `value`.
    let text = unsafe { CStr::from_ptr(value.as_ptr()) };
    Some(text.to_string_lossy().into_owned())
}

pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(filter) = filter() else { return };
        let Ok(env) = tracing_subscriber::EnvFilter::try_new(filter) else {
            return;
        };
        let _ = tracing_subscriber::fmt()
            .with_env_filter(env)
            .with_ansi(false)
            .without_time()
            .with_writer(Lines)
            .try_init();
    });
}
