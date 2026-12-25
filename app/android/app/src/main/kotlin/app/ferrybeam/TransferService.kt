package app.ferrybeam

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.util.Log

/**
 * Foreground service that keeps the process alive, and tells the user why,
 * while files are moving.
 *
 * The Dart side reports progress through MainActivity
 * (`updateTransferService` / `stopTransferService`) and this service shows
 * it. See docs/development/app.md, "Android foreground service".
 *
 * Type `dataSync`: since Android 15 it may run for at most six hours in any
 * 24; the system then calls [onTimeout] and the service must stop.
 */
class TransferService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            // Only if nothing newer: a start may already wait behind this
            // stop, and Android kills the app when the service ends first.
            stopSelf(startId)
            return START_NOT_STICKY
        }
        val title = intent?.getStringExtra(EXTRA_TITLE) ?: getString(R.string.app_name)
        val text = intent?.getStringExtra(EXTRA_TEXT) ?: ""
        val progress = intent?.getIntExtra(EXTRA_PROGRESS, -1) ?: -1
        try {
            val notification = buildNotification(title, text, progress)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
                )
            } else {
                // Android 9 and earlier: no service types.
                startForeground(NOTIFICATION_ID, notification)
            }
        } catch (e: Exception) {
            // ForegroundServiceStartNotAllowedException when started from the
            // background without an exemption, or when the dataSync budget is
            // used up.
            Log.w(TAG, "could not enter the foreground", e)
            NativeBridge.log("transfer service could not enter the foreground: ${e.javaClass.simpleName}", warn = true)
            stopSelf()
        }
        // Not restarted if the process dies: nothing here could resume the
        // transfers on its own.
        return START_NOT_STICKY
    }

    /** Android 15+: the dataSync time budget is exhausted. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        NativeBridge.log("transfer service: foreground time limit reached", warn = true)
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private fun buildNotification(title: String, text: String, progress: Int): Notification {
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val builder = FerryBeamApp.notificationBuilder(this, FerryBeamApp.CHANNEL_TRANSFERS)
            .setSmallIcon(R.drawable.ic_stat_ferrybeam)
            .setContentTitle(title)
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(Notification.CATEGORY_PROGRESS)
        // Android 12+; earlier versions show it at once anyway.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        if (progress in 0..PROGRESS_MAX) {
            builder.setProgress(PROGRESS_MAX, progress, false)
        } else {
            builder.setProgress(0, 0, true)
        }
        return builder.build()
    }

    companion object {
        private const val TAG = "FerryBeam"
        private const val NOTIFICATION_ID = 100
        private const val ACTION_UPDATE = "app.ferrybeam.transfer.UPDATE"
        private const val ACTION_STOP = "app.ferrybeam.transfer.STOP"
        private const val EXTRA_TITLE = "title"
        private const val EXTRA_TEXT = "text"
        private const val EXTRA_PROGRESS = "progress"
        const val PROGRESS_MAX = 1000

        @Volatile
        private var running = false

        /** Starts the service or updates its notification. */
        fun update(context: Context, title: String, text: String, progress: Int) {
            val intent = Intent(context, TransferService::class.java)
                .setAction(ACTION_UPDATE)
                .putExtra(EXTRA_TITLE, title)
                .putExtra(EXTRA_TEXT, text)
                .putExtra(EXTRA_PROGRESS, progress)
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    context.startForegroundService(intent)
                } else {
                    // Android 7: a started service enters the foreground itself.
                    context.startService(intent)
                }
                if (!running) NativeBridge.log("transfer service started")
                running = true
            } catch (e: Exception) {
                Log.w(TAG, "could not start the transfer service", e)
                NativeBridge.log("transfer service not started: ${e.javaClass.simpleName}", warn = true)
            }
        }

        fun stop(context: Context) {
            if (!running) return
            running = false
            NativeBridge.log("transfer service stopped")
            try {
                context.startService(
                    Intent(context, TransferService::class.java).setAction(ACTION_STOP),
                )
            } catch (e: Exception) {
                // Already gone, or we are in the background and may not start
                // it just to stop it.
                context.stopService(Intent(context, TransferService::class.java))
            }
        }
    }
}

/**
 * Wi-Fi multicast lock. Without it the Wi-Fi chip filters out multicast
 * packets, so mDNS discovery of other FerryBeam devices on the LAN silently
 * finds nothing.
 */
object MulticastLock {
    private var lock: WifiManager.MulticastLock? = null

    @Synchronized
    fun set(context: Context, held: Boolean) {
        if (held) {
            if (lock?.isHeld == true) return
            val wifi =
                context.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            lock = wifi.createMulticastLock("ferrybeam-mdns").apply {
                setReferenceCounted(false)
                acquire()
            }
        } else {
            lock?.takeIf { it.isHeld }?.release()
            lock = null
        }
    }

    @Synchronized
    fun isHeld(): Boolean = lock?.isHeld == true
}
