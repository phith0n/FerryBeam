package app.ferrybeam

import android.annotation.SuppressLint
import android.app.Activity
import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.net.wifi.WifiNetworkSpecifier
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.core.content.ContextCompat
import io.flutter.embedding.engine.plugins.FlutterPlugin
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.net.DatagramSocket
import java.net.Inet6Address
import java.net.InetSocketAddress
import java.net.NetworkInterface

/**
 * Joins the temporary Wi-Fi network a computer starts, for the
 * `app.ferrybeam/wifi_link` channel (docs/architecture/wifi-link.md, "Native
 * contract"). The network is requested with a [WifiNetworkSpecifier]: the
 * system asks the user the first time, connects next to the current Wi-Fi
 * connection, and forgets the network when the request is released.
 *
 * Threading: everything here runs on the main thread; the system's callbacks
 * are asked for on [main].
 *
 * Lifetime: as for [BleLink], the state lives in this process-level object
 * and the Flutter side is a [Plugin]. An engine that goes away ends its link.
 */
object WifiLink {
    private const val TAG = "FerryBeam"
    private const val CHANNEL = "app.ferrybeam/wifi_link"

    /** Includes the time the user takes to answer the system's prompt. */
    private const val JOIN_TIMEOUT_MS = 60_000

    /** From being connected to having a usable address. */
    private const val ADDRESS_TIMEOUT_MS = 5_000L
    private const val ADDRESS_POLL_MS = 100L

    private val main = Handler(Looper.getMainLooper())
    private var ctx: Context? = null
    private var channel: MethodChannel? = null

    /** Dart handed this side to the core; events are wanted. */
    private var attached = false

    /** Activities on screen: the system refuses a request made without one. */
    private val visible = HashSet<Activity>()

    /** Wi-Fi networks the device itself uses (never the link's). */
    private val ownWifi = HashSet<Network>()
    private var reportedJoin: Boolean? = null

    private var joining: Join? = null

    // --------------------------------------------------------- Flutter side

    /** Added to the engine in [MainActivity.configureFlutterEngine]. */
    class Plugin : FlutterPlugin {
        private var channel: MethodChannel? = null

        override fun onAttachedToEngine(binding: FlutterPlugin.FlutterPluginBinding) {
            init(binding.applicationContext)
            val channel = MethodChannel(binding.binaryMessenger, CHANNEL)
            channel.setMethodCallHandler { call, result -> handle(call, result) }
            this.channel = channel
            detach()
            WifiLink.channel = channel
        }

        override fun onDetachedFromEngine(binding: FlutterPlugin.FlutterPluginBinding) {
            val channel = channel ?: return
            this.channel = null
            channel.setMethodCallHandler(null)
            // Not when a newer engine has taken over already.
            if (WifiLink.channel !== channel) return
            detach()
            WifiLink.channel = null
        }
    }

    private fun handle(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "attach" -> attach()
            "detach" -> detach()
            "join" -> {
                val ssid = call.argument<String>("ssid")
                val passphrase = call.argument<String>("passphrase")
                if (ssid == null || passphrase == null) {
                    result.error("bad_args", "join expects {ssid, passphrase}", null)
                    return
                }
                join(ssid, passphrase)
            }
            "stop" -> leave()
            // A phone only joins, and says so (`able`).
            "host" -> send("down")
            else -> {
                result.notImplemented()
                return
            }
        }
        result.success(null)
    }

    private fun send(method: String, args: Map<String, Any>? = null) {
        if (attached) channel?.invokeMethod(method, args)
    }

    private fun attach() {
        leave()
        attached = true
        reportedJoin = null
        refresh()
    }

    private fun detach() {
        leave()
        attached = false
    }

    // ------------------------------------------------- what the device can do

    private fun init(context: Context) {
        if (ctx != null) return
        val app = context.applicationContext
        ctx = app
        // Android 12 would ask the user again every time: it remembers the
        // approval for one access point address only. Older versions cannot
        // hold a second Wi-Fi connection.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return

        (app as? Application)?.registerActivityLifecycleCallbacks(
            object : Application.ActivityLifecycleCallbacks {
                override fun onActivityStarted(activity: Activity) {
                    visible.add(activity)
                    refresh()
                }

                override fun onActivityStopped(activity: Activity) {
                    visible.remove(activity)
                    refresh()
                }

                override fun onActivityCreated(activity: Activity, state: Bundle?) {}
                override fun onActivityResumed(activity: Activity) {}
                override fun onActivityPaused(activity: Activity) {}
                override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
                override fun onActivityDestroyed(activity: Activity) {}
            },
        )
        ContextCompat.registerReceiver(
            app,
            object : BroadcastReceiver() {
                override fun onReceive(context: Context, intent: Intent) = refresh()
            },
            IntentFilter(WifiManager.WIFI_STATE_CHANGED_ACTION),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        // Asking for the internet capability leaves the link's own network
        // out: a network from a specifier never has it.
        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .build()
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                ownWifi.add(network)
                refresh()
            }

            override fun onLost(network: Network) {
                ownWifi.remove(network)
                refresh()
            }
        }
        try {
            app.getSystemService(ConnectivityManager::class.java)
                .registerNetworkCallback(request, callback, main)
        } catch (e: RuntimeException) {
            Log.w(TAG, "wifi link: cannot watch Wi-Fi: $e")
        }
    }

    /** Works out whether this device can join now; tells Dart when it changed. */
    private fun refresh() {
        if (!attached) return
        val join = canJoin()
        if (join == reportedJoin) return
        reportedJoin = join
        send("able", mapOf("host" to false, "join" to join))
    }

    private fun canJoin(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || visible.isEmpty()) return false
        val wifi = ctx?.getSystemService(WifiManager::class.java) ?: return false
        // Without a second connection, joining would replace the current one.
        return wifi.isWifiEnabled &&
            (wifi.isStaConcurrencyForLocalOnlyConnectionsSupported || ownWifi.isEmpty())
    }

    // --------------------------------------------------------------- the link

    private fun join(ssid: String, passphrase: String) {
        leave()
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || !canJoin()) {
            // Things changed while the command was on its way.
            Log.i(TAG, "wifi link: cannot join now")
            send("down")
            return
        }
        val join = Join()
        joining = join
        try {
            join.start(ssid, passphrase)
        } catch (e: RuntimeException) {
            // Bad name or passphrase, no permission, too many requests. The
            // class only: a message could quote the passphrase.
            join.end("request refused (${e.javaClass.simpleName})")
        }
    }

    /** Leaves the network or gives up joining it. Reports nothing. */
    private fun leave() {
        val join = joining ?: return
        joining = null
        join.release()
        Log.i(TAG, "wifi link: left")
    }

    /**
     * One request to the system. Reports `up` at most once and `down` at
     * most once, and nothing at all once it is no longer [joining].
     */
    private class Join : ConnectivityManager.NetworkCallback() {
        private var up = false
        private val hadOwnWifi = ownWifi.isNotEmpty()
        private var properties: LinkProperties? = null
        private val noAddress =
            Runnable { end("no address on ${properties?.interfaceName}") }
        private val retry = Runnable { reportUp() }

        // CHANGE_NETWORK_STATE is in the manifest; lint does not see it here.
        @SuppressLint("MissingPermission")
        @RequiresApi(Build.VERSION_CODES.TIRAMISU)
        fun start(ssid: String, passphrase: String) {
            val request = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .setNetworkSpecifier(
                    WifiNetworkSpecifier.Builder()
                        .setSsid(ssid)
                        .setWpa2Passphrase(passphrase)
                        .build(),
                )
                .build()
            Log.i(TAG, "wifi link: joining $ssid")
            val system = connectivity() ?: throw IllegalStateException()
            system.requestNetwork(request, this, main, JOIN_TIMEOUT_MS)
        }

        fun release() {
            main.removeCallbacks(noAddress)
            main.removeCallbacks(retry)
            try {
                connectivity()?.unregisterNetworkCallback(this)
            } catch (_: IllegalArgumentException) {
                // Never registered, or released by the system (onUnavailable).
            }
        }

        /** The network is gone or never came. */
        fun end(why: String) {
            if (joining !== this) return
            joining = null
            release()
            Log.i(TAG, "wifi link: down ($why)")
            send("down")
        }

        override fun onAvailable(network: Network) {
            if (joining !== this || up) return
            // canJoin only knows what the device supports in general. Android
            // itself refuses when it has no second connection to give right
            // now; should a device give up its own connection instead, let go,
            // so that it goes back to it.
            if (hadOwnWifi && ownWifi.isEmpty()) {
                end("replaced the device's own Wi-Fi")
                return
            }
            main.postDelayed(noAddress, ADDRESS_TIMEOUT_MS)
        }

        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            this.properties = properties
            reportUp()
        }

        /**
         * Reports `up` once the link-local address can be used. The system
         * first checks that nobody else has it (about a second), and does not
         * announce the end of that check, so the address is simply tried.
         */
        private fun reportUp() {
            if (joining !== this || up) return
            val properties = properties ?: return
            val addr = linkLocal(properties) ?: return
            val scope = interfaceIndex(properties.interfaceName) ?: return
            main.removeCallbacks(retry)
            if (!canBind(addr, scope)) {
                main.postDelayed(retry, ADDRESS_POLL_MS)
                return
            }
            up = true
            main.removeCallbacks(noAddress)
            Log.i(TAG, "wifi link: up on ${properties.interfaceName}")
            send("up", mapOf("addr" to addr.address, "scope" to scope))
        }

        /** Declined, not found in time, or refused (not in the foreground). */
        override fun onUnavailable() = end("unavailable")

        override fun onLost(network: Network) = end("lost")
    }

    private fun connectivity(): ConnectivityManager? =
        ctx?.getSystemService(ConnectivityManager::class.java)

    private fun linkLocal(properties: LinkProperties): Inet6Address? =
        properties.linkAddresses.firstNotNullOfOrNull { entry ->
            (entry.address as? Inet6Address)?.takeIf { it.isLinkLocalAddress }
        }

    private fun canBind(addr: Inet6Address, scope: Int): Boolean = try {
        val scoped = Inet6Address.getByAddress(null, addr.address, scope)
        DatagramSocket(InetSocketAddress(scoped, 0)).close()
        true
    } catch (_: java.io.IOException) {
        false
    }

    private fun interfaceIndex(name: String?): Int? = try {
        name?.let { NetworkInterface.getByName(it) }?.index?.takeIf { it > 0 }
    } catch (_: java.io.IOException) {
        null
    }
}
