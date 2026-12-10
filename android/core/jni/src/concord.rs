use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

pub type Callback = unsafe extern "C" fn(context: *mut c_void);

#[repr(C)]
pub struct PlatformHost {
    pub context: *mut c_void,
    pub protect: unsafe extern "C" fn(context: *mut c_void, fd: i32) -> bool,
    pub resolve_uid: unsafe extern "C" fn(
        context: *mut c_void,
        protocol: i32,
        source: *const c_char,
        target: *const c_char,
    ) -> i32,
    pub resolve_package: unsafe extern "C" fn(
        context: *mut c_void,
        uid: i32,
        buffer: *mut u8,
        capacity: usize,
    ) -> usize,
    pub release: Option<Callback>,
}

pub type Deliver = unsafe extern "C" fn(context: *mut c_void, data: *const u8, len: usize) -> bool;

type Start = unsafe extern "C" fn(on_thread_start: Option<Callback>, context: *mut c_void) -> i32;
type SetPlatformHost = unsafe extern "C" fn(host: *const PlatformHost) -> i32;
type OpenCallback =
    unsafe extern "C" fn(deliver: Deliver, context: *mut c_void, release: Option<Callback>) -> u64;
type SendFrame = unsafe extern "C" fn(session: u64, data: *const u8, len: usize) -> i32;
type Close = unsafe extern "C" fn(session: u64);
type AdoptFd = unsafe extern "C" fn(fd: i32) -> u64;
type SetProviderFileWatch = unsafe extern "C" fn(enabled: bool);

/// Concord's C ABI, resolved from whichever `libconcord.so` [load] opened: the APK's own or
/// one the in-app kernel update put under the app's files.
pub struct Api {
    pub start: Start,
    pub set_platform_host: SetPlatformHost,
    pub open_callback: OpenCallback,
    pub send: SendFrame,
    pub close: Close,
    pub adopt_fd: AdoptFd,
    /// Absent from a Core built before it, which keeps polling its provider files.
    pub set_provider_file_watch: Option<SetProviderFileWatch>,
}

const RTLD_NOW: i32 = 2;

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flag: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

static API: OnceLock<Api> = OnceLock::new();

pub fn api() -> Option<&'static Api> {
    API.get()
}

fn last_error() -> String {
    let e = unsafe { dlerror() };
    if e.is_null() {
        return "unknown".into();
    }
    unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned()
}

/// Why a library could not serve as the Core, numbered as `KernelLoader` reads them.
pub enum LoadError {
    Open(String),
    Symbol(&'static str),
}

/// Opens `library` (a path, or the bare name for the APK's copy) and resolves every
/// function of the ABI. Nothing is kept until [keep] takes the library that started.
pub fn load(library: &CStr) -> Result<Api, LoadError> {
    let handle = unsafe { dlopen(library.as_ptr(), RTLD_NOW) };
    if handle.is_null() {
        return Err(LoadError::Open(last_error()));
    }
    let find = |name: &'static CStr| {
        let f = unsafe { dlsym(handle, name.as_ptr()) };
        if f.is_null() {
            Err(LoadError::Symbol(name.to_str().unwrap_or("?")))
        } else {
            Ok(f)
        }
    };
    let api = unsafe {
        Api {
            start: std::mem::transmute::<*mut c_void, Start>(find(c"concord_start")?),
            set_platform_host: std::mem::transmute::<*mut c_void, SetPlatformHost>(find(
                c"concord_set_platform_host",
            )?),
            open_callback: std::mem::transmute::<*mut c_void, OpenCallback>(find(
                c"concord_open_callback",
            )?),
            send: std::mem::transmute::<*mut c_void, SendFrame>(find(c"concord_send")?),
            close: std::mem::transmute::<*mut c_void, Close>(find(c"concord_close")?),
            adopt_fd: std::mem::transmute::<*mut c_void, AdoptFd>(find(c"concord_adopt_fd")?),
            set_provider_file_watch: find(c"concord_set_provider_file_watch")
                .ok()
                .map(|f| std::mem::transmute::<*mut c_void, SetProviderFileWatch>(f)),
        }
    };
    Ok(api)
}

/// Keeps the library whose start succeeded for the life of the process.
pub fn keep(api: Api) {
    let _ = API.set(api);
}

type AgentStart = unsafe extern "C" fn(home: *const c_char) -> i32;

/// `start_agent`'s codes: 0 runs, 1 no library, 2 no entry, 3 its start failed.
pub fn start_agent(home: &str) -> i32 {
    let Ok(home) = std::ffi::CString::new(home) else {
        return 3;
    };
    let handle = unsafe { dlopen(c"libseasoncat_agent.so".as_ptr(), RTLD_NOW) };
    if handle.is_null() {
        crate::logcat::error(&format!("dlopen libseasoncat_agent.so: {}", last_error()));
        return 1;
    }
    let entry = unsafe { dlsym(handle, c"seasoncat_agent_start".as_ptr()) };
    if entry.is_null() {
        crate::logcat::error("libseasoncat_agent.so has no seasoncat_agent_start");
        return 2;
    }
    let start = unsafe { std::mem::transmute::<*mut c_void, AgentStart>(entry) };
    match unsafe { start(home.as_ptr()) } {
        0 => 0,
        code => {
            crate::logcat::error(&format!("the agent did not start: {code}"));
            3
        }
    }
}
