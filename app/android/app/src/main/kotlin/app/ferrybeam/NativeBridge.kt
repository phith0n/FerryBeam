package app.ferrybeam

import android.content.Context
import android.util.Log

/**
 * JNI entry points implemented in Rust (`app/rust/src/android.rs`).
 *
 * The same `libferrybeam_bridge.so` is also opened by Dart FFI through
 * flutter_rust_bridge. Loading it here first, from [FerryBeamApp.onCreate],
 * matters for two reasons:
 *
 *  1. The DNS resolver inside iroh needs a JavaVM and an application Context
 *     to read the name servers of the active network; only a JNI call can
 *     hand those over.
 *  2. In phase two a push can start the process with no Activity and no
 *     Flutter engine. Kotlin must be able to reach the Rust core on its own.
 */
object NativeBridge {
    private const val TAG = "FerryBeam"

    /** True once the library is loaded and the context is installed. */
    @Volatile
    var ready: Boolean = false
        private set

    fun init(context: Context) {
        if (ready) return
        try {
            System.loadLibrary("ferrybeam_bridge")
            installContext(context.applicationContext)
            ready = true
            Log.i(TAG, "native library loaded, JNI context installed")
        } catch (e: UnsatisfiedLinkError) {
            Log.e(TAG, "native library unavailable", e)
        }
    }

    /** Tells iroh the network may have changed; safe to call at any time. */
    fun notifyNetworkChanged(reason: String) {
        if (!ready) return
        Log.i(TAG, "network changed ($reason), telling the core")
        networkChanged()
    }

    @JvmStatic
    private external fun installContext(context: Context)

    @JvmStatic
    private external fun networkChanged()
}
