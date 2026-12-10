//! `libseasoncat_agent.so`: the Core's process loads it (`Mobile.startAgent` in the core JNI
//! glue) and starts the agent in `seasoncat_ui::agent` over the app's files.

use std::ffi::{c_char, CStr};

/// Starts the agent once per process over `home` (the app's files directory): 0 when it runs,
/// 3 when it could not start.
///
/// # Safety
/// `home` is a NUL-terminated path, or null.
#[no_mangle]
pub unsafe extern "C" fn seasoncat_agent_start(home: *const c_char) -> i32 {
    if home.is_null() {
        return 3;
    }
    // SAFETY: the caller hands a NUL-terminated string that lives through the call.
    let home = unsafe { CStr::from_ptr(home) }
        .to_string_lossy()
        .into_owned();
    std::panic::catch_unwind(|| seasoncat_ui::agent::start(home.into())).unwrap_or(3)
}
