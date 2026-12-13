//! What the UI asks of its `SlintActivity` over JNI, where the shell's socket cannot serve:
//! the system back, which must reach the UI whatever holds its focus, the surface a waiting UI
//! missed, leaving the screen, and the selection tick, which cannot wait for a socket round trip.

use crate::panics::LockExt;
use crate::AppWindow;
use std::sync::Mutex;

static UI: Mutex<Option<slint::Weak<AppWindow>>> = Mutex::new(None);

pub(crate) fn set_ui(ui: &AppWindow) {
    *UI.locked() = Some(slint::ComponentHandle::as_weak(ui));
}

/// `SlintActivity.nativeBack`: false when no UI runs to take it.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn back() -> bool {
    let Some(ui) = UI.locked().clone() else {
        return false;
    };
    ui.upgrade_in_event_loop(|ui| ui.invoke_system_back())
        .is_ok()
}

/// `handleClose` without the shell: the task goes back, else the activity finishes. Ending the
/// event loop instead left the activity on screen with nothing drawing into it.
pub(crate) fn leave(minimize: bool) {
    #[cfg(target_os = "android")]
    if jni::leave(minimize) {
        return;
    }
    #[cfg(not(target_os = "android"))]
    let _ = minimize;
    let _ = slint::quit_event_loop();
}

/// `HapticFeedback.selectionClick`: a light tick as a selection moves under the finger.
pub(crate) fn haptic() {
    #[cfg(target_os = "android")]
    jni::haptic();
}

#[cfg(target_os = "android")]
pub(crate) use jni::{attach, detach, resurface};

#[cfg(target_os = "android")]
mod jni {
    //! Raw JNI through the function tables' slots (jni.h order), so the crate adds no binding.

    use crate::panics::LockExt;
    use std::ffi::{c_char, c_void, CStr};
    use std::ptr::null_mut;
    use std::sync::Mutex;

    type Env = *mut *const *const c_void;
    type Vm = *mut *const *const c_void;
    type Object = *mut c_void;

    const JNI_OK: i32 = 0;
    const JNI_VERSION_1_6: i32 = 0x0001_0006;

    const VM_ATTACH_CURRENT_THREAD: usize = 4;
    const VM_DETACH_CURRENT_THREAD: usize = 5;
    const VM_GET_ENV: usize = 6;
    const EXCEPTION_CLEAR: usize = 17;
    const DELETE_LOCAL_REF: usize = 23;
    const GET_OBJECT_CLASS: usize = 31;
    const GET_METHOD_ID: usize = 33;
    const CALL_BOOLEAN_METHOD_A: usize = 39;
    const CALL_VOID_METHOD_A: usize = 63;
    const REGISTER_NATIVES: usize = 215;
    const EXCEPTION_CHECK: usize = 228;

    /// The running instance's JavaVM and activity (a global reference android-activity holds).
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Host {
        vm: usize,
        activity: usize,
    }

    static HOST: Mutex<Option<Host>> = Mutex::new(None);

    fn host_of(app: &slint::android::AndroidApp) -> Host {
        Host {
            vm: app.vm_as_ptr() as usize,
            activity: app.activity_as_ptr() as usize,
        }
    }

    /// Takes over the activity of the instance that now holds the UI turn.
    pub(crate) fn attach(app: &slint::android::AndroidApp) {
        let host = host_of(app);
        *HOST.locked() = Some(host);
        // Unregistered, the shell's back falls back to moving the task back.
        let _ = with_env(host, |env| unsafe { register_back(env, host) });
    }

    pub(crate) fn detach(app: &slint::android::AndroidApp) {
        let host = host_of(app);
        let mut current = HOST.locked();
        if *current == Some(host) {
            *current = None;
        }
    }

    pub(super) fn leave(minimize: bool) -> bool {
        let Some(host) = *HOST.locked() else {
            return false;
        };
        let activity = host.activity as Object;
        let done = with_env(host, |env| unsafe {
            if minimize && call_bool(env, activity, c"moveTaskToBack", c"(Z)Z", &[1]) {
                return true;
            }
            call_void(env, activity, c"finish", c"()V", &[])
        });
        done.unwrap_or(false)
    }

    pub(super) fn haptic() {
        let Some(host) = *HOST.locked() else {
            return;
        };
        let activity = host.activity as Object;
        let _ = with_env(host, |env| unsafe {
            call_void(env, activity, c"haptic", c"()V", &[])
        });
    }

    /// Slint builds its renderer on InitWindow, which a UI that waited for its turn dropped.
    pub(crate) fn resurface() -> bool {
        let Some(host) = *HOST.locked() else {
            return false;
        };
        let activity = host.activity as Object;
        let done = with_env(host, |env| unsafe {
            call_void(env, activity, c"resurface", c"()V", &[])
        });
        done.unwrap_or(false)
    }

    unsafe fn slot<T: Copy>(table: *mut *const *const c_void, index: usize) -> T {
        unsafe { std::mem::transmute_copy(&*(*table).add(index)) }
    }

    fn with_env<R>(host: Host, f: impl FnOnce(Env) -> R) -> Option<R> {
        let vm = host.vm as Vm;
        unsafe {
            let get_env: unsafe extern "system" fn(Vm, *mut Env, i32) -> i32 = slot(vm, VM_GET_ENV);
            let mut env: Env = null_mut();
            if get_env(vm, &mut env, JNI_VERSION_1_6) == JNI_OK {
                return Some(f(env));
            }
            let attach_thread: unsafe extern "system" fn(Vm, *mut Env, *mut c_void) -> i32 =
                slot(vm, VM_ATTACH_CURRENT_THREAD);
            if attach_thread(vm, &mut env, null_mut()) != JNI_OK {
                return None;
            }
            let result = f(env);
            let detach_thread: unsafe extern "system" fn(Vm) -> i32 =
                slot(vm, VM_DETACH_CURRENT_THREAD);
            detach_thread(vm);
            Some(result)
        }
    }

    unsafe fn exception_cleared(env: Env) -> bool {
        unsafe {
            let check: unsafe extern "system" fn(Env) -> u8 = slot(env, EXCEPTION_CHECK);
            if check(env) == 0 {
                return false;
            }
            let clear: unsafe extern "system" fn(Env) = slot(env, EXCEPTION_CLEAR);
            clear(env);
            true
        }
    }

    unsafe fn method(env: Env, object: Object, name: &CStr, sig: &CStr) -> Option<*mut c_void> {
        unsafe {
            let get_class: unsafe extern "system" fn(Env, Object) -> Object =
                slot(env, GET_OBJECT_CLASS);
            let get_method: unsafe extern "system" fn(
                Env,
                Object,
                *const c_char,
                *const c_char,
            ) -> *mut c_void = slot(env, GET_METHOD_ID);
            let delete: unsafe extern "system" fn(Env, Object) = slot(env, DELETE_LOCAL_REF);
            let class = get_class(env, object);
            if class.is_null() {
                exception_cleared(env);
                return None;
            }
            let id = get_method(env, class, name.as_ptr(), sig.as_ptr());
            delete(env, class);
            if exception_cleared(env) || id.is_null() {
                return None;
            }
            Some(id)
        }
    }

    /// `args` are `jvalue`s; a boolean is the first of their eight bytes.
    unsafe fn call_void(env: Env, object: Object, name: &CStr, sig: &CStr, args: &[u64]) -> bool {
        unsafe {
            let Some(id) = method(env, object, name, sig) else {
                return false;
            };
            let call: unsafe extern "system" fn(Env, Object, *mut c_void, *const u64) =
                slot(env, CALL_VOID_METHOD_A);
            call(env, object, id, args.as_ptr());
            !exception_cleared(env)
        }
    }

    unsafe fn call_bool(env: Env, object: Object, name: &CStr, sig: &CStr, args: &[u64]) -> bool {
        unsafe {
            let Some(id) = method(env, object, name, sig) else {
                return false;
            };
            let call: unsafe extern "system" fn(Env, Object, *mut c_void, *const u64) -> u8 =
                slot(env, CALL_BOOLEAN_METHOD_A);
            let answer = call(env, object, id, args.as_ptr());
            !exception_cleared(env) && answer != 0
        }
    }

    #[repr(C)]
    struct NativeMethod {
        name: *const c_char,
        signature: *const c_char,
        function: *mut c_void,
    }

    extern "system" fn native_back(_env: Env, _this: Object) -> u8 {
        crate::panics::catch(super::back).unwrap_or(false) as u8
    }

    unsafe fn register_back(env: Env, host: Host) -> bool {
        unsafe {
            let get_class: unsafe extern "system" fn(Env, Object) -> Object =
                slot(env, GET_OBJECT_CLASS);
            let register: unsafe extern "system" fn(Env, Object, *const NativeMethod, i32) -> i32 =
                slot(env, REGISTER_NATIVES);
            let delete: unsafe extern "system" fn(Env, Object) = slot(env, DELETE_LOCAL_REF);
            let class = get_class(env, host.activity as Object);
            if class.is_null() {
                exception_cleared(env);
                return false;
            }
            let methods = [NativeMethod {
                name: c"nativeBack".as_ptr(),
                signature: c"()Z".as_ptr(),
                function: native_back as *mut c_void,
            }];
            let result = register(env, class, methods.as_ptr(), methods.len() as i32);
            delete(env, class);
            !exception_cleared(env) && result == JNI_OK
        }
    }
}
