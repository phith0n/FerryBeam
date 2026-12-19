package app.ferrybeam

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.Application
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import android.os.SystemClock
import android.util.Log
import androidx.core.content.ContextCompat
import io.flutter.embedding.engine.plugins.FlutterPlugin
import io.flutter.embedding.engine.plugins.activity.ActivityAware
import io.flutter.embedding.engine.plugins.activity.ActivityPluginBinding
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.plugin.common.PluginRegistry
import java.util.UUID

/**
 * Bluetooth LE link layer for the `app.ferrybeam/ble` channel
 * (docs/ble-design.md 3.1 and 6). It only moves opaque chunks: it does not
 * know who a peer is, never looks inside a chunk, and never splits or joins
 * them. Recognising peers, fragmenting packets and flow control are all in
 * the Rust core.
 *
 * Both roles at once: as central it scans for the FerryBeam service and
 * connects (GATT client, writes RX, receives TX notifications); as
 * peripheral it advertises and serves the GATT service (receives RX
 * writes, notifies TX).
 *
 * Threading: every piece of state below is touched only on the main
 * thread. Callbacks that arrive on binder threads (GATT client and server)
 * copy what they need and post to [main]; calls into Dart happen there too.
 *
 * Lifetime: the state lives in this process-level object; the Flutter side
 * is a [Plugin] added to the engine. An engine that goes away takes its
 * Dart node with it, so its links are closed; a new engine starts from a
 * clean state and Dart calls `start` again.
 */
@SuppressLint("MissingPermission")
object BleLink {
    private const val TAG = "FerryBeam"
    private const val CHANNEL = "app.ferrybeam/ble"

    private val SERVICE: UUID = UUID.fromString("1271f6b1-9285-47cf-ad1e-f5071bd2fa4b")
    private val RX: UUID = UUID.fromString("d78143b4-326f-4bda-abe9-0c05a408d080")
    private val TX: UUID = UUID.fromString("71c1dcb9-ae6e-4734-bc2a-9b78960bdea9")

    /** Client Characteristic Configuration descriptor (Bluetooth SIG). */
    private val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

    private const val REQUEST_MTU = 517
    private const val DEFAULT_MTU = 23
    private const val MAX_CHUNK = 509
    /** Connections we start (including ones being set up). */
    private const val MAX_CENTRAL_LINKS = 4

    /** Links from centrals that connected to us; counted separately so
     *  strangers connecting in cannot stop us from connecting out. */
    private const val MAX_PERIPHERAL_LINKS = 8

    /** One address may open at most this many peripheral links per window. */
    private const val PEER_LINKS_PER_WINDOW = 3
    private const val PEER_LINK_WINDOW_MS = 10 * 60_000L

    /** Connect + MTU + discovery + subscription must finish in this time. */
    private const val SETUP_TIMEOUT_MS = 10_000L

    /** After a failed or abandoned attempt, leave that address alone this long. */
    private const val BACKOFF_MS = 30_000L
    private const val BAN_MS = 10 * 60_000L

    /**
     * Android silently ignores a sixth `startScan` within 30 seconds, and
     * may demote a scan that runs for 30 minutes to opportunistic; restart
     * well before that.
     */
    private const val SCAN_WINDOW_MS = 30_000L
    private const val SCAN_STARTS_PER_WINDOW = 4
    private const val SCAN_REFRESH_MS = 25 * 60_000L

    private const val RETRY_MS = 30_000L

    /**
     * A central may subscribe before the MTU exchange completes (Windows
     * does); the chunk size is fixed at `linkUp`, so wait this long for it.
     */
    private const val MTU_WAIT_MS = 1_000L
    private const val MAX_EARLY = 64
    private const val BUSY_RETRY_MS = 10L
    private const val BUSY_RETRIES = 200

    /** Lower 16 bits only (FlutterActivity forwards these to plugins). */
    private const val REQUEST_PERMISSIONS = 0x4246
    private const val PREFS = "ble"
    private const val PREF_ASKED = "permission_asked"

    private val PERMISSIONS = arrayOf(
        Manifest.permission.BLUETOOTH_SCAN,
        Manifest.permission.BLUETOOTH_ADVERTISE,
        Manifest.permission.BLUETOOTH_CONNECT,
    )

    private val main = Handler(Looper.getMainLooper())
    private var ctx: Context? = null
    private var channel: MethodChannel? = null
    private var activity: Activity? = null
    private val permissionWaiters = mutableListOf<MethodChannel.Result>()

    /** Dart asked for `start` and has not called `stop`. */
    private var wanted = false

    /** Advertising and scanning (or trying to): `wanted` and the adapter is usable. */
    private var running = false
    private var reportedOn: Boolean? = null

    private var nextLink = 1
    private val links = HashMap<Int, Link>()

    /** Central side: our connections to advertisers, by their address. */
    private val clients = HashMap<String, Client>()

    /** Peripheral side: devices connected to our GATT server, by address. */
    private val peers = HashMap<String, Peer>()

    private val backoff = HashMap<String, Long>()

    /** When each address last opened peripheral links (see PEER_LINKS_PER_WINDOW). */
    private val peerLinkTimes = HashMap<String, ArrayDeque<Long>>()
    private val banned = HashMap<String, Long>()

    private var server: BluetoothGattServer? = null
    private var serverGen = 0
    private var serviceReady = false
    private var serverOpenFailures = 0
    private var txChar: BluetoothGattCharacteristic? = null
    private var advertising = false
    private var scanning = false
    private val scanStarts = ArrayDeque<Long>()

    private val pendingSent = LinkedHashMap<Int, Int>()
    private var sentFlushPosted = false

    // ---------------------------------------------------------------- types

    private class Link(
        val id: Int,
        val central: Boolean,
        val device: BluetoothDevice,
        val maxChunk: Int,
        val client: Client?,
    ) {
        val queue = ArrayDeque<ByteArray>()
        var busy = false
        var retries = 0
        var retryPosted = false
    }

    private enum class Stage { CONNECTING, MTU, DISCOVERING, SUBSCRIBING, UP }

    private class Client(val device: BluetoothDevice) {
        val address: String = device.address

        /** For logs: never the whole address. */
        val tail: String = address.takeLast(2)
        var gatt: BluetoothGatt? = null
        var stage = Stage.CONNECTING
        var mtu = DEFAULT_MTU
        var rx: BluetoothGattCharacteristic? = null
        var link: Link? = null
        var closed = false
        lateinit var timeout: Runnable

        /** Notifications that beat our own subscription confirmation. */
        val early = mutableListOf<ByteArray>()
    }

    private class Peer(val device: BluetoothDevice) {
        var mtu = DEFAULT_MTU
        var link: Link? = null
        var cccd: ByteArray = BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE

        /** Subscribed, waiting (at most [MTU_WAIT_MS]) for the MTU exchange. */
        var waiting: Runnable? = null

        /** RX writes that arrived while [waiting]. */
        val early = mutableListOf<ByteArray>()
    }

    // --------------------------------------------------------- Flutter side

    /** Added to the engine in [MainActivity.configureFlutterEngine]. */
    class Plugin :
        FlutterPlugin,
        ActivityAware,
        PluginRegistry.RequestPermissionsResultListener {
        private var channel: MethodChannel? = null
        private var binding: ActivityPluginBinding? = null

        override fun onAttachedToEngine(binding: FlutterPlugin.FlutterPluginBinding) {
            init(binding.applicationContext)
            val channel = MethodChannel(binding.binaryMessenger, CHANNEL)
            channel.setMethodCallHandler { call, result -> handle(call, result) }
            this.channel = channel
            attach(channel)
        }

        override fun onDetachedFromEngine(binding: FlutterPlugin.FlutterPluginBinding) {
            channel?.let {
                it.setMethodCallHandler(null)
                detach(it)
            }
            channel = null
        }

        override fun onAttachedToActivity(binding: ActivityPluginBinding) {
            this.binding = binding
            binding.addRequestPermissionsResultListener(this)
            activity = binding.activity
        }

        override fun onDetachedFromActivityForConfigChanges() = onDetachedFromActivity()

        override fun onReattachedToActivityForConfigChanges(binding: ActivityPluginBinding) =
            onAttachedToActivity(binding)

        override fun onDetachedFromActivity() {
            binding?.removeRequestPermissionsResultListener(this)
            binding = null
            activity = null
            answerPermissionWaiters()
        }

        override fun onRequestPermissionsResult(
            requestCode: Int,
            permissions: Array<out String>,
            grantResults: IntArray,
        ): Boolean {
            if (requestCode != REQUEST_PERMISSIONS) return false
            answerPermissionWaiters()
            refresh()
            return true
        }
    }

    private fun init(context: Context) {
        if (ctx != null) return
        val app = context.applicationContext
        ctx = app
        ContextCompat.registerReceiver(
            app,
            object : BroadcastReceiver() {
                override fun onReceive(context: Context, intent: Intent) {
                    val state = intent.getIntExtra(BluetoothAdapter.EXTRA_STATE, -1)
                    onAdapterState(state)
                }
            },
            IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        // Permissions granted in system settings while FerryBeam was in the
        // background take effect when the user comes back.
        (app as? Application)?.registerActivityLifecycleCallbacks(
            object : Application.ActivityLifecycleCallbacks {
                override fun onActivityResumed(activity: Activity) = refresh()
                override fun onActivityCreated(activity: Activity, state: Bundle?) {}
                override fun onActivityStarted(activity: Activity) {}
                override fun onActivityPaused(activity: Activity) {}
                override fun onActivityStopped(activity: Activity) {}
                override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
                override fun onActivityDestroyed(activity: Activity) {}
            },
        )
    }

    private fun attach(channel: MethodChannel) {
        if (this.channel != null) shutDown(report = false)
        this.channel = channel
        wanted = false
        reportedOn = null
    }

    private fun detach(channel: MethodChannel) {
        if (this.channel !== channel) return
        // The Dart node that owned these links is gone with its engine.
        shutDown(report = false)
        wanted = false
        this.channel = null
    }

    private fun handle(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "permission" -> result.success(permissionStatus())
            "requestPermission" -> requestPermission(result)
            "start" -> {
                start()
                result.success(null)
            }
            "stop" -> {
                stop()
                result.success(null)
            }
            "reset" -> {
                reset()
                result.success(null)
            }
            "send" -> {
                val link = (call.argument<Any>("link") as? Number)?.toInt()
                val data = call.argument<ByteArray>("data")
                if (link != null && data != null) send(link, data)
                result.success(null)
            }
            "disconnect" -> {
                val link = (call.argument<Any>("link") as? Number)?.toInt()
                if (link != null) disconnect(link, call.argument<Boolean>("ban") ?: false)
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    private fun emit(method: String, args: Map<String, Any?>) {
        channel?.invokeMethod(method, args)
    }

    private fun reportAdapter(on: Boolean, force: Boolean = false) {
        if (!force && reportedOn == on) return
        reportedOn = on
        Log.i(TAG, "ble: adapter ${if (on) "available" else "unavailable"}")
        emit("adapter", mapOf("on" to on))
    }

    // ---------------------------------------------------------- permission

    private fun supported(): Boolean {
        val c = ctx ?: return false
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            c.packageManager.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE) &&
            adapter() != null
    }

    private fun granted(): Boolean {
        val c = ctx ?: return false
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            PERMISSIONS.all { c.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
    }

    private fun asked(): Boolean =
        ctx?.getSharedPreferences(PREFS, Context.MODE_PRIVATE)?.getBoolean(PREF_ASKED, false)
            ?: false

    private fun permissionStatus(): String = when {
        !supported() -> "unsupported"
        granted() -> "granted"
        asked() -> "denied"
        else -> "needed"
    }

    private fun requestPermission(result: MethodChannel.Result) {
        when {
            !supported() -> result.success("unsupported")
            granted() -> result.success("granted")
            else -> {
                val act = activity
                if (act == null) {
                    result.success("denied")
                    return
                }
                permissionWaiters += result
                if (permissionWaiters.size == 1) {
                    ctx?.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                        ?.edit()?.putBoolean(PREF_ASKED, true)?.apply()
                    act.requestPermissions(PERMISSIONS, REQUEST_PERMISSIONS)
                }
            }
        }
    }

    private fun answerPermissionWaiters() {
        if (permissionWaiters.isEmpty()) return
        val status = if (granted()) "granted" else "denied"
        val waiters = permissionWaiters.toList()
        permissionWaiters.clear()
        waiters.forEach { it.success(status) }
    }

    // ------------------------------------------------------- start and stop

    private fun adapter(): BluetoothAdapter? =
        ctx?.getSystemService(BluetoothManager::class.java)?.adapter

    private fun available(): Boolean {
        if (!supported() || !granted()) return false
        return try {
            adapter()?.isEnabled == true
        } catch (e: SecurityException) {
            false
        }
    }

    private fun start() {
        wanted = true
        if (available()) {
            if (!running) startRadio()
            reportAdapter(true, force = true)
        } else if (running || links.isNotEmpty()) {
            shutDown(report = true)
        } else {
            reportAdapter(false, force = true)
        }
    }

    private fun stop() {
        wanted = false
        if (running) {
            Log.i(TAG, "ble: stop")
            stopRadio()
        }
    }

    /**
     * Back to a clean slate for a new (or no) Dart node: stop looking and
     * being found, close every link and connection without reporting them,
     * forget bans and back-offs. Link ids keep counting up.
     */
    private fun reset() {
        Log.i(TAG, "ble: reset")
        wanted = false
        shutDown(report = false)
        banned.clear()
        backoff.clear()
        peerLinkTimes.clear()
    }

    /** Re-checks permission and adapter; starts or shuts down to match. */
    private fun refresh() {
        if (ctx == null || channel == null) return
        if (available()) {
            if (wanted && !running) {
                startRadio()
                reportAdapter(true)
            }
        } else if (running || links.isNotEmpty()) {
            shutDown(report = true)
        }
    }

    private fun onAdapterState(state: Int) {
        when (state) {
            BluetoothAdapter.STATE_TURNING_OFF, BluetoothAdapter.STATE_OFF -> {
                if (running || links.isNotEmpty() || clients.isNotEmpty() || server != null) {
                    Log.i(TAG, "ble: adapter turned off")
                    shutDown(report = channel != null)
                }
            }
            BluetoothAdapter.STATE_ON -> refresh()
        }
    }

    private fun startRadio() {
        Log.i(TAG, "ble: start")
        running = true
        if (server == null) {
            serverOpenFailures = 0
            openServer()
        } else if (serviceReady) {
            startAdvertising()
        }
        startScan()
        main.removeCallbacks(scanRefresh)
        main.postDelayed(scanRefresh, SCAN_REFRESH_MS)
    }

    /** Stops looking and being found; links that are up stay. */
    private fun stopRadio() {
        running = false
        main.removeCallbacks(scanRefresh)
        main.removeCallbacks(scanRetry)
        main.removeCallbacks(advertiseRetry)
        main.removeCallbacks(advertiseRestart)
        main.removeCallbacks(serverRetry)
        stopAdvertising()
        stopScan()
        clients.values.filter { it.link == null }.forEach { closeClient(it) }
    }

    /**
     * Everything goes: radio, links (each reported `linkDown` when
     * [report]), GATT server; then `adapter{on:false}` when [report].
     */
    private fun shutDown(report: Boolean) {
        stopRadio()
        for (link in links.values.filter { !it.central }) {
            try {
                server?.cancelConnection(link.device)
            } catch (e: Exception) {
                // already gone
            }
        }
        for (id in links.keys.toList()) dropLink(id, report)
        clients.values.toList().forEach { closeClient(it) }
        peers.values.forEach(::cancelPeerWait)
        peers.clear()
        closeServer()
        pendingSent.clear()
        if (report) reportAdapter(false, force = true) else reportedOn = null
    }

    // ------------------------------------------------------------- scanning

    private val scanCallback = object : ScanCallback() {
        override fun onScanResult(callbackType: Int, result: ScanResult) {
            onMain { onFound(result) }
        }

        override fun onBatchScanResults(results: MutableList<ScanResult>) {
            val copy = results.toList()
            onMain { copy.forEach(::onFound) }
        }

        override fun onScanFailed(errorCode: Int) {
            onMain {
                if (errorCode == SCAN_FAILED_ALREADY_STARTED) return@onMain
                Log.w(TAG, "ble: scan failed ($errorCode)")
                scanning = false
                if (running) {
                    main.removeCallbacks(scanRetry)
                    main.postDelayed(scanRetry, RETRY_MS)
                }
            }
        }
    }

    private val scanRetry = Runnable { if (running) startScan() }

    private val scanRefresh: Runnable = object : Runnable {
        override fun run() {
            if (!running) return
            stopScan()
            startScan()
            main.postDelayed(this, SCAN_REFRESH_MS)
        }
    }

    private fun startScan() {
        if (scanning) return
        val scanner = try {
            adapter()?.bluetoothLeScanner
        } catch (e: SecurityException) {
            null
        } ?: return
        val now = SystemClock.elapsedRealtime()
        while (scanStarts.isNotEmpty() && now - scanStarts.first() >= SCAN_WINDOW_MS) {
            scanStarts.removeFirst()
        }
        if (scanStarts.size >= SCAN_STARTS_PER_WINDOW) {
            main.removeCallbacks(scanRetry)
            main.postDelayed(scanRetry, scanStarts.first() + SCAN_WINDOW_MS + 100 - now)
            return
        }
        val filter = ScanFilter.Builder().setServiceUuid(ParcelUuid(SERVICE)).build()
        val settings = ScanSettings.Builder()
            .setScanMode(ScanSettings.SCAN_MODE_BALANCED)
            .setCallbackType(ScanSettings.CALLBACK_TYPE_ALL_MATCHES)
            .build()
        try {
            scanner.startScan(listOf(filter), settings, scanCallback)
            scanning = true
            scanStarts.addLast(now)
        } catch (e: Exception) {
            Log.w(TAG, "ble: could not start scanning: ${e.message}")
            main.removeCallbacks(scanRetry)
            main.postDelayed(scanRetry, RETRY_MS)
        }
    }

    private fun stopScan() {
        if (!scanning) return
        scanning = false
        try {
            adapter()?.bluetoothLeScanner?.stopScan(scanCallback)
        } catch (e: Exception) {
            Log.w(TAG, "ble: could not stop scanning: ${e.message}")
        }
    }

    private fun onFound(result: ScanResult) {
        if (!running || !result.isConnectable) return
        val device = result.device ?: return
        val address = device.address
        if (clients.containsKey(address)) return
        if (blocked(banned, address) || blocked(backoff, address)) return
        // One connection set-up at a time: Android serialises them anyway,
        // and a queued one would eat into its own 10-second budget.
        if (clients.values.any { it.link == null }) return
        if (links.values.count { it.central } >= MAX_CENTRAL_LINKS) return
        connect(device)
    }

    private fun blocked(map: HashMap<String, Long>, address: String): Boolean {
        val until = map[address] ?: return false
        if (SystemClock.elapsedRealtime() < until) return true
        map.remove(address)
        return false
    }

    private fun block(map: HashMap<String, Long>, address: String, ms: Long) {
        map[address] = SystemClock.elapsedRealtime() + ms
    }

    // --------------------------------------------------------- central side

    private fun connect(device: BluetoothDevice) {
        val c = ctx ?: return
        val client = Client(device)
        client.timeout = Runnable {
            if (!client.closed && client.link == null) {
                Log.w(TAG, "ble: set-up timed out at ${client.stage} (${client.tail})")
                failClient(client)
            }
        }
        clients[client.address] = client
        main.postDelayed(client.timeout, SETUP_TIMEOUT_MS)
        Log.i(TAG, "ble: connecting to ${client.tail}")
        // No handler: callbacks run on a binder thread in order, so values
        // can be copied before the next notification overwrites them
        // (before API 33 the characteristic object is shared).
        val gatt = try {
            device.connectGatt(c, false, clientCallback(client), BluetoothDevice.TRANSPORT_LE)
        } catch (e: SecurityException) {
            null
        }
        if (gatt == null) {
            failClient(client)
            return
        }
        client.gatt = gatt
    }

    private fun clientCallback(client: Client) = object : BluetoothGattCallback() {
        override fun onConnectionStateChange(gatt: BluetoothGatt, status: Int, newState: Int) {
            onMain { onClientState(client, gatt, status, newState) }
        }

        override fun onMtuChanged(gatt: BluetoothGatt, mtu: Int, status: Int) {
            onMain { onClientMtu(client, gatt, mtu, status) }
        }

        override fun onServicesDiscovered(gatt: BluetoothGatt, status: Int) {
            onMain { onClientServices(client, gatt, status) }
        }

        override fun onDescriptorWrite(
            gatt: BluetoothGatt,
            descriptor: BluetoothGattDescriptor,
            status: Int,
        ) {
            onMain { onClientSubscribed(client, status) }
        }

        override fun onCharacteristicWrite(
            gatt: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            status: Int,
        ) {
            onMain { client.link?.let(::onChunkSent) }
        }

        override fun onCharacteristicChanged(
            gatt: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            value: ByteArray,
        ) {
            if (characteristic.uuid != TX) return
            val data = value.copyOf()
            onMain { onClientChunk(client, data) }
        }

        @Deprecated("Deprecated in Java")
        override fun onCharacteristicChanged(
            gatt: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
        ) {
            // API 33+ delivers through the overload above.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) return
            if (characteristic.uuid != TX) return
            @Suppress("DEPRECATION")
            val data = characteristic.value?.copyOf() ?: return
            onMain { onClientChunk(client, data) }
        }
    }

    private fun onClientState(client: Client, gatt: BluetoothGatt, status: Int, newState: Int) {
        if (client.closed) return
        if (newState == BluetoothProfile.STATE_CONNECTED && status == BluetoothGatt.GATT_SUCCESS) {
            if (client.stage != Stage.CONNECTING) return
            client.stage = Stage.MTU
            if (!gatt.requestMtu(REQUEST_MTU)) afterMtu(client, gatt)
            return
        }
        val link = client.link
        if (link != null) {
            Log.i(TAG, "ble: link ${link.id} lost (central, status $status)")
            dropLink(link.id, report = true)
        } else {
            Log.w(TAG, "ble: connection to ${client.tail} failed at ${client.stage} ($status)")
            failClient(client)
        }
    }

    private fun onClientMtu(client: Client, gatt: BluetoothGatt, mtu: Int, status: Int) {
        if (client.closed || client.stage != Stage.MTU) return
        client.mtu = if (status == BluetoothGatt.GATT_SUCCESS) mtu else DEFAULT_MTU
        afterMtu(client, gatt)
    }

    private fun afterMtu(client: Client, gatt: BluetoothGatt) {
        // Neither is an ATT request, so they do not hold up discovery.
        try {
            if (adapter()?.isLe2MPhySupported == true) {
                gatt.setPreferredPhy(
                    BluetoothDevice.PHY_LE_2M_MASK,
                    BluetoothDevice.PHY_LE_2M_MASK,
                    BluetoothDevice.PHY_OPTION_NO_PREFERRED,
                )
            }
            gatt.requestConnectionPriority(BluetoothGatt.CONNECTION_PRIORITY_HIGH)
        } catch (e: Exception) {
            Log.w(TAG, "ble: connection tuning refused: ${e.message}")
        }
        client.stage = Stage.DISCOVERING
        if (!gatt.discoverServices()) failClient(client)
    }

    private fun onClientServices(client: Client, gatt: BluetoothGatt, status: Int) {
        if (client.closed || client.stage != Stage.DISCOVERING) return
        val service = if (status == BluetoothGatt.GATT_SUCCESS) gatt.getService(SERVICE) else null
        val rx = service?.getCharacteristic(RX)
        val tx = service?.getCharacteristic(TX)
        val cccd = tx?.getDescriptor(CCCD)
        if (rx == null || cccd == null) {
            Log.w(TAG, "ble: ${client.tail} has no usable FerryBeam service ($status)")
            failClient(client)
            return
        }
        client.rx = rx
        client.stage = Stage.SUBSCRIBING
        val ok = try {
            gatt.setCharacteristicNotification(tx, true) &&
                writeDescriptor(gatt, cccd, BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE)
        } catch (e: SecurityException) {
            false
        }
        if (!ok) failClient(client)
    }

    private fun writeDescriptor(
        gatt: BluetoothGatt,
        descriptor: BluetoothGattDescriptor,
        value: ByteArray,
    ): Boolean = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        gatt.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
    } else {
        @Suppress("DEPRECATION")
        descriptor.value = value
        @Suppress("DEPRECATION")
        gatt.writeDescriptor(descriptor)
    }

    private fun onClientSubscribed(client: Client, status: Int) {
        if (client.closed || client.stage != Stage.SUBSCRIBING) return
        if (status != BluetoothGatt.GATT_SUCCESS) {
            Log.w(TAG, "ble: subscribing at ${client.tail} failed ($status)")
            failClient(client)
            return
        }
        main.removeCallbacks(client.timeout)
        client.stage = Stage.UP
        val link = Link(
            id = nextLink++,
            central = true,
            device = client.device,
            maxChunk = (client.mtu - 3).coerceIn(20, MAX_CHUNK),
            client = client,
        )
        client.link = link
        links[link.id] = link
        Log.i(TAG, "ble: link ${link.id} up (central, chunk ${link.maxChunk})")
        emit("linkUp", mapOf("link" to link.id, "central" to true, "maxChunk" to link.maxChunk))
        client.early.forEach { emit("chunk", mapOf("link" to link.id, "data" to it)) }
        client.early.clear()
    }

    private fun onClientChunk(client: Client, data: ByteArray) {
        if (client.closed) return
        val link = client.link
        if (link != null) {
            emit("chunk", mapOf("link" to link.id, "data" to data))
        } else if (client.stage == Stage.SUBSCRIBING && client.early.size < 16) {
            client.early += data
        }
    }

    /** Gives up on a connection that never became a link; backs off its address. */
    private fun failClient(client: Client) {
        closeClient(client)
        block(backoff, client.address, BACKOFF_MS)
    }

    private fun closeClient(client: Client) {
        if (client.closed) return
        client.closed = true
        main.removeCallbacks(client.timeout)
        if (clients[client.address] === client) clients.remove(client.address)
        client.gatt?.let { gatt ->
            try {
                gatt.disconnect()
            } catch (e: Exception) {
                // already gone
            }
            try {
                gatt.close()
            } catch (e: Exception) {
                // already gone
            }
        }
        // An open GATT server also holds every LE connection; without this
        // the radio link can outlive the client.
        if (peers[client.address]?.link == null) {
            try {
                server?.cancelConnection(client.device)
            } catch (e: Exception) {
                // nothing to cancel
            }
        }
    }

    // ------------------------------------------------------ peripheral side

    private val serverRetry = Runnable { if (running && server == null) openServer() }

    private fun openServer() {
        val c = ctx ?: return
        val gen = ++serverGen
        val s = try {
            c.getSystemService(BluetoothManager::class.java)
                ?.openGattServer(c, serverCallback(gen))
        } catch (e: Exception) {
            null
        }
        if (s == null) {
            // Common right after the adapter turns on.
            serverOpenFailures++
            Log.w(TAG, "ble: GATT server unavailable (attempt $serverOpenFailures)")
            if (running && serverOpenFailures < 10) main.postDelayed(serverRetry, 1_000L)
            return
        }
        server = s
        serviceReady = false
        val rx = BluetoothGattCharacteristic(
            RX,
            BluetoothGattCharacteristic.PROPERTY_WRITE_NO_RESPONSE,
            BluetoothGattCharacteristic.PERMISSION_WRITE,
        )
        val tx = BluetoothGattCharacteristic(TX, BluetoothGattCharacteristic.PROPERTY_NOTIFY, 0)
        tx.addDescriptor(
            BluetoothGattDescriptor(
                CCCD,
                BluetoothGattDescriptor.PERMISSION_READ or BluetoothGattDescriptor.PERMISSION_WRITE,
            ),
        )
        val service = BluetoothGattService(SERVICE, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        service.addCharacteristic(rx)
        service.addCharacteristic(tx)
        if (!s.addService(service)) {
            Log.w(TAG, "ble: could not add the GATT service")
            closeServer()
            if (running) main.postDelayed(serverRetry, RETRY_MS)
        }
    }

    private fun closeServer() {
        main.removeCallbacks(serverRetry)
        val s = server ?: return
        server = null
        serviceReady = false
        txChar = null
        serverGen++
        try {
            s.close()
        } catch (e: Exception) {
            // adapter already off
        }
    }

    private fun serverCallback(gen: Int) = object : BluetoothGattServerCallback() {
        private fun current() = gen == serverGen

        override fun onServiceAdded(status: Int, service: BluetoothGattService) {
            onMain {
                if (!current()) return@onMain
                if (status != BluetoothGatt.GATT_SUCCESS) {
                    Log.w(TAG, "ble: GATT service not added ($status)")
                    closeServer()
                    if (running) main.postDelayed(serverRetry, RETRY_MS)
                    return@onMain
                }
                serviceReady = true
                txChar = server?.getService(SERVICE)?.getCharacteristic(TX)
                startAdvertising()
            }
        }

        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) {
            onMain { if (current()) onPeerState(device, newState) }
        }

        override fun onMtuChanged(device: BluetoothDevice, mtu: Int) {
            onMain {
                if (!current()) return@onMain
                val peer = peers.getOrPut(device.address) { Peer(device) }
                Log.i(TAG, "ble: peer ..${device.address.takeLast(2)} mtu $mtu")
                peer.mtu = mtu
                if (peer.waiting != null) peerLinkUp(peer)
            }
        }

        override fun onDescriptorReadRequest(
            device: BluetoothDevice,
            requestId: Int,
            offset: Int,
            descriptor: BluetoothGattDescriptor,
        ) {
            onMain {
                if (!current()) return@onMain
                if (descriptor.uuid == CCCD) {
                    val value = peers[device.address]?.cccd
                        ?: BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE
                    respond(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, value)
                } else {
                    respond(device, requestId, BluetoothGatt.GATT_READ_NOT_PERMITTED, 0, null)
                }
            }
        }

        override fun onDescriptorWriteRequest(
            device: BluetoothDevice,
            requestId: Int,
            descriptor: BluetoothGattDescriptor,
            preparedWrite: Boolean,
            responseNeeded: Boolean,
            offset: Int,
            value: ByteArray?,
        ) {
            val data = value?.copyOf()
            onMain {
                if (!current()) return@onMain
                val isCccd = descriptor.uuid == CCCD && descriptor.characteristic?.uuid == TX
                if (!isCccd || preparedWrite || offset != 0 || data == null || data.size != 2) {
                    if (responseNeeded) {
                        respond(device, requestId, BluetoothGatt.GATT_WRITE_NOT_PERMITTED, 0, null)
                    }
                    return@onMain
                }
                if (responseNeeded) {
                    respond(device, requestId, BluetoothGatt.GATT_SUCCESS, 0, null)
                }
                onPeerSubscription(device, data)
            }
        }

        override fun onCharacteristicReadRequest(
            device: BluetoothDevice,
            requestId: Int,
            offset: Int,
            characteristic: BluetoothGattCharacteristic,
        ) {
            onMain {
                if (current()) {
                    respond(device, requestId, BluetoothGatt.GATT_READ_NOT_PERMITTED, 0, null)
                }
            }
        }

        override fun onCharacteristicWriteRequest(
            device: BluetoothDevice,
            requestId: Int,
            characteristic: BluetoothGattCharacteristic,
            preparedWrite: Boolean,
            responseNeeded: Boolean,
            offset: Int,
            value: ByteArray?,
        ) {
            val data = value?.copyOf()
            onMain {
                if (!current()) return@onMain
                val ok = characteristic.uuid == RX && !preparedWrite && offset == 0 && data != null
                if (responseNeeded) {
                    val status =
                        if (ok) BluetoothGatt.GATT_SUCCESS else BluetoothGatt.GATT_WRITE_NOT_PERMITTED
                    respond(device, requestId, status, 0, null)
                }
                if (!ok) return@onMain
                val peer = peers[device.address] ?: return@onMain
                val link = peer.link
                if (link != null) {
                    emit("chunk", mapOf("link" to link.id, "data" to data))
                } else if (peer.waiting != null && peer.early.size < MAX_EARLY) {
                    peer.early += data
                }
            }
        }

        override fun onExecuteWrite(device: BluetoothDevice, requestId: Int, execute: Boolean) {
            onMain {
                if (current()) {
                    respond(device, requestId, BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED, 0, null)
                }
            }
        }

        override fun onNotificationSent(device: BluetoothDevice, status: Int) {
            onMain {
                if (current()) peers[device.address]?.link?.let(::onChunkSent)
            }
        }
    }

    private fun respond(
        device: BluetoothDevice,
        requestId: Int,
        status: Int,
        offset: Int,
        value: ByteArray?,
    ) {
        try {
            server?.sendResponse(device, requestId, status, offset, value)
        } catch (e: Exception) {
            Log.w(TAG, "ble: GATT response failed: ${e.message}")
        }
    }

    private fun onPeerState(device: BluetoothDevice, newState: Int) {
        val address = device.address
        Log.i(TAG, "ble: peer ..${address.takeLast(2)} state $newState")
        if (newState == BluetoothProfile.STATE_CONNECTED) {
            peers.getOrPut(address) { Peer(device) }
            // Connectable advertising ends when a central connects; make
            // sure it is running again for the next one.
            if (running) {
                main.removeCallbacks(advertiseRestart)
                main.postDelayed(advertiseRestart, 1_000L)
            }
            return
        }
        val peer = peers.remove(address) ?: return
        cancelPeerWait(peer)
        peer.link?.let {
            Log.i(TAG, "ble: link ${it.id} lost (peripheral)")
            dropLink(it.id, report = true)
        }
    }

    private fun onPeerSubscription(device: BluetoothDevice, value: ByteArray) {
        val address = device.address
        val peer = peers.getOrPut(address) { Peer(device) }
        Log.i(TAG, "ble: peer ..${address.takeLast(2)} cccd ${value[0]} mtu ${peer.mtu}")
        peer.cccd = value
        val on = value[0].toInt() and 0x01 != 0
        val link = peer.link
        if (on && link == null) {
            if (peer.waiting != null) return
            val peripheralLinks =
                links.values.count { !it.central } + peers.values.count { it.waiting != null }
            if (peripheralLinks >= MAX_PERIPHERAL_LINKS) {
                Log.w(TAG, "ble: peripheral link limit reached; subscription ignored")
                return
            }
            if (blocked(banned, address) || tooManyPeerLinks(address)) {
                try {
                    server?.cancelConnection(device)
                } catch (e: Exception) {
                    // already gone
                }
                return
            }
            if (peer.mtu != DEFAULT_MTU) {
                peerLinkUp(peer)
            } else {
                val wait = Runnable { if (peers[address] === peer) peerLinkUp(peer) }
                peer.waiting = wait
                main.postDelayed(wait, MTU_WAIT_MS)
            }
        } else if (!on) {
            cancelPeerWait(peer)
            if (link != null) {
                Log.i(TAG, "ble: link ${link.id} unsubscribed (peripheral)")
                dropLink(link.id, report = true)
            }
        }
    }

    /**
     * Counts this subscription against the address; past the limit the
     * address is banned like a `disconnect{ban:true}` (re-subscribing in a
     * loop would otherwise get a fresh link, and a fresh handshake from the
     * core, every time).
     */
    private fun tooManyPeerLinks(address: String): Boolean {
        val now = SystemClock.elapsedRealtime()
        val times = peerLinkTimes.getOrPut(address) { ArrayDeque() }
        while (times.isNotEmpty() && now - times.first() >= PEER_LINK_WINDOW_MS) times.removeFirst()
        if (times.size >= PEER_LINKS_PER_WINDOW) {
            Log.w(TAG, "ble: a central keeps re-subscribing; refusing it for 10 minutes")
            block(banned, address, BAN_MS)
            peerLinkTimes.remove(address)
            return true
        }
        times.addLast(now)
        return false
    }

    private fun cancelPeerWait(peer: Peer) {
        peer.waiting?.let(main::removeCallbacks)
        peer.waiting = null
        peer.early.clear()
    }

    private fun peerLinkUp(peer: Peer) {
        peer.waiting?.let(main::removeCallbacks)
        peer.waiting = null
        if (peer.link != null) return
        val up = Link(
            id = nextLink++,
            central = false,
            device = peer.device,
            maxChunk = (peer.mtu - 3).coerceIn(20, MAX_CHUNK),
            client = null,
        )
        peer.link = up
        links[up.id] = up
        Log.i(TAG, "ble: link ${up.id} up (peripheral, chunk ${up.maxChunk})")
        emit("linkUp", mapOf("link" to up.id, "central" to false, "maxChunk" to up.maxChunk))
        peer.early.forEach { emit("chunk", mapOf("link" to up.id, "data" to it)) }
        peer.early.clear()
    }

    // ---------------------------------------------------------- advertising

    private val advertiseCallback = object : AdvertiseCallback() {
        override fun onStartSuccess(settingsInEffect: AdvertiseSettings) {
            onMain { Log.i(TAG, "ble: advertising") }
        }

        override fun onStartFailure(errorCode: Int) {
            onMain {
                if (errorCode == ADVERTISE_FAILED_ALREADY_STARTED) return@onMain
                Log.w(TAG, "ble: advertising failed ($errorCode)")
                advertising = false
                if (running) {
                    main.removeCallbacks(advertiseRetry)
                    main.postDelayed(advertiseRetry, RETRY_MS)
                }
            }
        }
    }

    private val advertiseRetry = Runnable { startAdvertising() }

    private val advertiseRestart = Runnable {
        if (running && serviceReady) {
            stopAdvertising()
            startAdvertising()
        }
    }

    private fun startAdvertising() {
        if (!running || advertising || !serviceReady) return
        val advertiser = try {
            adapter()?.bluetoothLeAdvertiser
        } catch (e: SecurityException) {
            null
        }
        if (advertiser == null) {
            Log.w(TAG, "ble: this device cannot advertise; central role only")
            return
        }
        val settings = AdvertiseSettings.Builder()
            .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_BALANCED)
            .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_MEDIUM)
            .setConnectable(true)
            .setTimeout(0)
            .build()
        // The service UUID and nothing else: no name, no power level, no
        // manufacturer data. Every FerryBeam device advertises the same bytes.
        val data = AdvertiseData.Builder()
            .addServiceUuid(ParcelUuid(SERVICE))
            .setIncludeDeviceName(false)
            .setIncludeTxPowerLevel(false)
            .build()
        try {
            advertiser.startAdvertising(settings, data, advertiseCallback)
            advertising = true
        } catch (e: Exception) {
            Log.w(TAG, "ble: could not start advertising: ${e.message}")
            main.removeCallbacks(advertiseRetry)
            main.postDelayed(advertiseRetry, RETRY_MS)
        }
    }

    private fun stopAdvertising() {
        if (!advertising) return
        advertising = false
        try {
            adapter()?.bluetoothLeAdvertiser?.stopAdvertising(advertiseCallback)
        } catch (e: Exception) {
            Log.w(TAG, "ble: could not stop advertising: ${e.message}")
        }
    }

    // ------------------------------------------------------------ links

    private fun send(id: Int, data: ByteArray) {
        val link = links[id] ?: return
        link.queue.addLast(data)
        pump(link)
    }

    /** Hands the next queued chunk to the stack unless one is still in flight. */
    private fun pump(link: Link) {
        if (link.busy || links[link.id] !== link) return
        val data = link.queue.firstOrNull() ?: return
        val ok = try {
            if (link.central) writeRx(link, data) else notifyTx(link, data)
        } catch (e: SecurityException) {
            false
        }
        if (ok) {
            link.queue.removeFirst()
            link.busy = true
            link.retries = 0
            return
        }
        // The stack is busy (or the chunk is refused). Try again shortly;
        // drop the chunk if it never goes, QUIC resends what matters.
        link.retries++
        if (link.retries > BUSY_RETRIES) {
            Log.w(TAG, "ble: link ${link.id} dropped a chunk the stack kept refusing")
            link.queue.removeFirst()
            link.retries = 0
            addSent(link.id)
        }
        if (!link.retryPosted) {
            link.retryPosted = true
            main.postDelayed({
                link.retryPosted = false
                pump(link)
            }, BUSY_RETRY_MS)
        }
    }

    private fun writeRx(link: Link, data: ByteArray): Boolean {
        val client = link.client ?: return false
        val gatt = client.gatt ?: return false
        val rx = client.rx ?: return false
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            gatt.writeCharacteristic(
                rx,
                data,
                BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE,
            ) == BluetoothStatusCodes.SUCCESS
        } else {
            rx.writeType = BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
            @Suppress("DEPRECATION")
            rx.value = data
            @Suppress("DEPRECATION")
            gatt.writeCharacteristic(rx)
        }
    }

    private fun notifyTx(link: Link, data: ByteArray): Boolean {
        val s = server ?: return false
        val tx = txChar ?: return false
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            s.notifyCharacteristicChanged(link.device, tx, false, data) ==
                BluetoothStatusCodes.SUCCESS
        } else {
            @Suppress("DEPRECATION")
            tx.value = data
            @Suppress("DEPRECATION")
            s.notifyCharacteristicChanged(link.device, tx, false)
        }
    }

    private fun onChunkSent(link: Link) {
        if (links[link.id] !== link || !link.busy) return
        link.busy = false
        addSent(link.id)
        pump(link)
    }

    private fun addSent(id: Int) {
        pendingSent[id] = (pendingSent[id] ?: 0) + 1
        if (!sentFlushPosted) {
            sentFlushPosted = true
            main.post(flushSent)
        }
    }

    private val flushSent = Runnable {
        sentFlushPosted = false
        val batch = pendingSent.toList()
        pendingSent.clear()
        for ((id, count) in batch) {
            if (links.containsKey(id)) emit("sent", mapOf("link" to id, "count" to count))
        }
    }

    private fun disconnect(id: Int, ban: Boolean) {
        val link = links[id] ?: return
        val address = link.device.address
        Log.i(TAG, "ble: link $id disconnect requested${if (ban) " (ban)" else ""}")
        dropLink(id, report = true)
        if (ban) {
            block(banned, address, BAN_MS)
        } else if (link.central) {
            // Dropped on purpose: do not reconnect at the next scan result.
            block(backoff, address, BACKOFF_MS)
        }
        if (!link.central) {
            try {
                server?.cancelConnection(link.device)
            } catch (e: Exception) {
                // already gone
            }
        }
    }

    /** Forgets a link (reporting `linkDown` when [report]); a central one is closed. */
    private fun dropLink(id: Int, report: Boolean) {
        val link = links.remove(id) ?: return
        pendingSent.remove(id)
        link.queue.clear()
        if (link.central) {
            link.client?.let { closeClient(it) }
        } else {
            peers[link.device.address]?.let { if (it.link === link) it.link = null }
        }
        if (report) emit("linkDown", mapOf("link" to id))
    }

    private inline fun onMain(crossinline block: () -> Unit) {
        if (Looper.myLooper() == main.looper) block() else main.post { block() }
    }
}
