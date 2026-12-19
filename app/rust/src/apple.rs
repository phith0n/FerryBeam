//! C entry points for the Swift side on Apple platforms
//! (`macos/Runner/NetworkWatcher.swift`), the counterpart of the Android
//! JNI entry points in `android.rs`.
//!
//! The library is statically linked into `ferrybeam_bridge.framework`, which
//! the app loads at launch; Swift finds these with `dlsym`.

/// Tells every live node that the network changed. Called from an
/// `NWPathMonitor` callback; returns at once, the work runs on the bridge's
/// runtime.
#[no_mangle]
pub extern "C" fn ferrybeam_network_changed() {
    crate::runtime::runtime().spawn(async {
        let nodes = crate::api::node::live_nodes();
        let count = nodes.len();
        for node in nodes {
            node.network_changed().await;
        }
        log::info!(target: "ferrybeam", "network change forwarded to {count} node(s)");
    });
}

/// Writes one line from Swift into the persistent log, as
/// `app::ios: <message>` (or `app::macos`). `level`: 0 info, 1 warn,
/// 2 error. Before a node opened the log the line waits in memory (a launch
/// by a push is logged this way). Never pass message text, file names,
/// tokens or pairing codes.
///
/// # Safety
///
/// `message` is null or a NUL-terminated string that stays valid for the
/// call.
#[no_mangle]
pub unsafe extern "C" fn ferrybeam_log(level: i32, message: *const std::ffi::c_char) {
    if message.is_null() {
        return;
    }
    // SAFETY: the caller passes a valid NUL-terminated string.
    let text = unsafe { std::ffi::CStr::from_ptr(message) }.to_string_lossy();
    let level = match level {
        1 => tracing::Level::WARN,
        2 => tracing::Level::ERROR,
        _ => tracing::Level::INFO,
    };
    let source = if cfg!(target_os = "ios") {
        "ios"
    } else {
        "macos"
    };
    crate::diag::app_line(level, source, &text);
}
