pub mod api;
mod ble;
mod diag;
mod frb_generated;
mod keys;
mod runtime;

#[cfg(target_os = "android")]
mod android;

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;
