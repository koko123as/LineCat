//! The JNI glue between SeasonCat's `:core` module and Concord's C ABI.

#[cfg(target_os = "android")]
mod concord;
#[cfg(target_os = "android")]
mod glue;
#[cfg(target_os = "android")]
mod logcat;
mod open;
