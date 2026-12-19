//! The process-wide tokio runtime.
//!
//! Everything long-lived (the iroh endpoint now, the `ferrybeam-core` node in
//! phase two) runs here rather than on flutter_rust_bridge's own executor, so
//! its lifetime is the lifetime of the *process*, not of whichever Dart
//! isolate happened to make the first call. That is what lets an Android
//! foreground service keep transfers running after the UI isolate is gone.

use std::sync::OnceLock;

use tokio::runtime::Runtime;

pub(crate) fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("ferrybeam-rt")
            .build()
            .expect("failed to start tokio runtime")
    })
}
