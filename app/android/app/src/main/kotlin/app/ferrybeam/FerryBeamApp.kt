package app.ferrybeam

import android.app.Application
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.os.Build
import android.util.Log
import kotlin.system.exitProcess

/**
 * Process-level setup. Everything here must work without an Activity,
 * because the process can be started by a share intent or by the
 * foreground service.
 */
class FerryBeamApp : Application() {
    override fun onCreate() {
        super.onCreate()
        refuseMismatchedBuild()
        createNotificationChannels()
        NativeBridge.init(this)
        watchNetwork()
    }

    /**
     * Test hooks exist only in the separate app.ferrybeam.dev, and that app
     * always has them (build.gradle.kts refuses other builds). Checked again
     * here against the package actually installed, before anything else
     * runs: a mismatched build stops at once instead of running hooks under
     * the real FerryBeam's identity (or a hookless app under the dev one).
     */
    private fun refuseMismatchedBuild() {
        val dev = packageName == BuildConfig.FB_DEV_APPLICATION_ID
        if (BuildConfig.FB_TEST_HOOKS != dev) {
            Log.e(
                "FerryBeam",
                "refusing to start: package $packageName with test hooks " +
                    "${BuildConfig.FB_TEST_HOOKS}",
            )
            exitProcess(78)
        }
    }

    private fun createNotificationChannels() {
        // Channels exist from Android 8.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannels(
            listOf(
                NotificationChannel(
                    CHANNEL_TRANSFERS,
                    getString(R.string.channel_transfers),
                    NotificationManager.IMPORTANCE_LOW,
                ).apply {
                    description = getString(R.string.channel_transfers_description)
                    setShowBadge(false)
                },
                NotificationChannel(
                    CHANNEL_ARRIVALS,
                    getString(R.string.channel_arrivals),
                    NotificationManager.IMPORTANCE_DEFAULT,
                ),
                NotificationChannel(
                    CHANNEL_ACTIONS,
                    getString(R.string.channel_actions),
                    NotificationManager.IMPORTANCE_HIGH,
                ).apply {
                    description = getString(R.string.channel_actions_description)
                },
            ),
        )
    }

    /**
     * Android gives native code no way to observe network changes (the route
     * monitor in iroh is a stub on this platform), so they are forwarded from
     * here. Without this, an endpoint keeps using addresses of a network the
     * phone has already left.
     */
    private fun watchNetwork() {
        val connectivity = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        connectivity.registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = NativeBridge.notifyNetworkChanged("available")

                override fun onLost(network: Network) = NativeBridge.notifyNetworkChanged("lost")

                override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) =
                    NativeBridge.notifyNetworkChanged("link properties")
            },
        )
    }

    companion object {
        const val CHANNEL_TRANSFERS = "transfers"

        const val CHANNEL_ARRIVALS = "arrivals"
        const val CHANNEL_ACTIONS = "actions"

        /** A notification builder on [channel]; Android 7 has no channels. */
        fun notificationBuilder(context: Context, channel: String): Notification.Builder =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                Notification.Builder(context, channel)
            } else {
                @Suppress("DEPRECATION")
                Notification.Builder(context)
            }
    }
}
