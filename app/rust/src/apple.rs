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
