//! JNI entry points called from Kotlin (`app.ferrybeam.NativeBridge`).
//!
//! The same shared object is loaded twice in the app process: once by Kotlin
//! (`System.loadLibrary`) and once by Dart FFI (`DynamicLibrary.open`). The
//! Android linker hands out the same image for both, so statics set from here
//! are visible to the flutter_rust_bridge side. `context_installed` lets the
//! Dart side prove that at runtime.

use std::sync::atomic::{AtomicBool, Ordering};

use jni::{
    objects::{JClass, JObject},
    EnvUnowned,
};

static CONTEXT_INSTALLED: AtomicBool = AtomicBool::new(false);

#[allow(dead_code)]
pub(crate) fn context_installed() -> bool {
    CONTEXT_INSTALLED.load(Ordering::SeqCst)
}

/// `NativeBridge.installContext(context: Context)`.
///
/// Publishes the JavaVM and the *application* context to `ndk_context`, which
/// iroh's DNS resolver uses to read the active network's name servers
/// (`ConnectivityManager.getLinkProperties`). Must run before the first
/// endpoint is bound.
#[no_mangle]
pub extern "system" fn Java_app_ferrybeam_NativeBridge_installContext<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    context: JObject<'caller>,
) {
    let outcome = unowned_env.with_env(|env| -> Result<(), jni::errors::Error> {
        if CONTEXT_INSTALLED.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let vm = env.get_java_vm()?;
        // Leaked on purpose: ndk_context requires both pointers to stay valid
        // until the process exits.
        let global = env.new_global_ref(&context)?;
        let context_ptr = global.into_raw();
        unsafe {
            iroh::dns::install_android_jni_context(vm.get_raw().cast(), context_ptr.cast());
        }
        Ok(())
    });
    outcome.resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

/// `NativeBridge.networkChanged()`.
///
/// Called from a `ConnectivityManager.NetworkCallback`. iroh cannot watch
/// routes on Android, so the app has to tell it when the network changes.
#[no_mangle]
pub extern "system" fn Java_app_ferrybeam_NativeBridge_networkChanged<'caller>(
    _unowned_env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
) {
    // Never block the caller: this runs on a binder thread.
    crate::runtime::runtime().spawn(async {
        let nodes = crate::api::node::live_nodes();
        let count = nodes.len();
        for node in nodes {
            node.network_changed().await;
        }
        log::info!(target: "ferrybeam", "network change forwarded to {count} node(s)");
    });
}
