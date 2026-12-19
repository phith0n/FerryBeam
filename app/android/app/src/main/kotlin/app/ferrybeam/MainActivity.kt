package app.ferrybeam

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ContentResolver
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Log
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executors

/**
 * Hosts the Flutter UI and owns the `app.ferrybeam/android` method channel:
 * share-sheet intake, notifications, the transfer foreground service, the
 * multicast lock, and what can be done with received files (ReceivedFiles).
 */
class MainActivity : FlutterActivity() {
    private var channel: MethodChannel? = null
    private val main = Handler(Looper.getMainLooper())
    private val io = Executors.newSingleThreadExecutor()

    /** A share that arrived before Dart asked for it. */
    private var pendingShare: Map<String, Any?>? = null

    /** True once Dart has called `takeInitialShare`; later shares are pushed. */
    private var dartListening = false

    /** The Dart call waiting for the notification permission dialog. */
    private var permissionResult: MethodChannel.Result? = null

    /** The Dart call waiting for the photo picker. */
    private var photoResult: MethodChannel.Result? = null

    /** Opening, sharing and saving files FerryBeam keeps. */
    private val files by lazy { ReceivedFiles(this, io) }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, CHANNEL).also {
            it.setMethodCallHandler { call, result ->
                when (call.method) {
                    "takeInitialShare" -> {
                        dartListening = true
                        result.success(pendingShare)
                        pendingShare = null
                    }
                    "launchArgs" -> {
                        // Debug launch options exist only in test-hook builds;
                        // otherwise any app could steer FerryBeam through them.
                        result.success(
                            if (BuildConfig.FB_TEST_HOOKS) intent?.getStringExtra(EXTRA_ARGS) else null,
                        )
                    }
                    // lib/main.dart checks that a test-hooks build runs as
                    // app.ferrybeam.dev (FerryBeamApp has checked already).
                    "packageName" -> result.success(packageName)
                    "nodeEnvironment" -> io.execute {
                        // Keystore calls can take a moment; keep them off
                        // the main thread.
                        val env = nodeEnvironment()
                        main.post { result.success(env) }
                    }
                    "updateTransferService" -> {
                        TransferService.update(
                            this,
                            call.argument<String>("title") ?: getString(R.string.app_name),
                            call.argument<String>("text") ?: "",
                            call.argument<Int>("progress") ?: -1,
                        )
                        result.success(null)
                    }
                    "stopTransferService" -> {
                        TransferService.stop(this)
                        result.success(null)
                    }
                    "requestNotificationPermission" -> requestNotificationPermission(result)
                    "notify" -> {
                        showNotification(
                            call.argument<Int>("id") ?: 1,
                            call.argument<String>("title") ?: getString(R.string.app_name),
                            call.argument<String>("body") ?: "",
                            call.argument<Boolean>("important") ?: false,
                        )
                        result.success(null)
                    }
                    "setFilesRoot" -> {
                        files.setRoot(call.argument<String>("root"))
                        result.success(null)
                    }
                    "previewFile" -> result.success(files.preview(call.argument<String>("path")))
                    "openWith" -> result.success(files.openWith(call.argument<String>("path")))
                    "copyImage" -> result.success(files.copyImage(call.argument<String>("path")))
                    "saveToPhone" ->
                        files.save(call.argument<String>("path"), call.argument<String>("kind"), result)
                    "pickPhotos" -> pickPhotos(result)
                    "setMulticastLock" -> {
                        MulticastLock.set(this, call.arguments as? Boolean ?: false)
                        Log.i(TAG, "multicast lock held=${MulticastLock.isHeld()}")
                        result.success(null)
                    }
                    else -> result.notImplemented()
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Only a fresh launch carries a share; a recreated activity (rotation,
        // process restore) would otherwise send the same thing twice.
        if (savedInstanceState == null) handleShare(intent)
        if (!BuildConfig.FB_TEST_HOOKS && intent?.hasExtra(EXTRA_ARGS) == true) {
            Log.w(TAG, "ignoring launch options: this build has no test hooks")
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleShare(intent)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (files.onActivityResult(requestCode, resultCode, data)) return
        if (requestCode == REQUEST_PHOTOS) {
            onPhotosPicked(resultCode, data)
            return
        }
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
    }

    override fun onDestroy() {
        io.shutdown()
        super.onDestroy()
    }

    /**
     * Where the core keeps its data (app-private; received files live inside
     * it, docs/design.md 14), the device name, and the key-encryption key
     * that seals the identity key (see KeyVault).
     */
    private fun nodeEnvironment(): Map<String, Any?> {
        val kek = try {
            KeyVault.keyEncryptionKey(this)
        } catch (e: Exception) {
            Log.e(TAG, "Keystore unavailable; identity key will not be sealed", e)
            null
        }
        val name = Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)
            ?.takeIf { it.isNotBlank() } ?: Build.MODEL
        return mapOf(
            "dataDir" to File(filesDir, "ferrybeam").absolutePath,
            "deviceName" to name,
            "keyEncryptionKey" to kek,
            // Copies of shared and picked files waiting to be handed to the
            // core (lib/state/outbox.dart cleans them up).
            "outboxDir" to File(cacheDir, OUTBOX).absolutePath,
        )
    }

    private fun requestNotificationPermission(result: MethodChannel.Result) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            result.success(true)
            return
        }
        permissionResult?.success(false)
        permissionResult = result
        requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQUEST_NOTIFICATIONS)
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQUEST_NOTIFICATIONS) {
            permissionResult?.success(
                grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED,
            )
            permissionResult = null
        }
    }

    private fun showNotification(id: Int, title: String, body: String, important: Boolean) {
        val manager = getSystemService(NotificationManager::class.java)
        if (!manager.areNotificationsEnabled()) return
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val channel =
            if (important) FerryBeamApp.CHANNEL_ACTIONS else FerryBeamApp.CHANNEL_ARRIVALS
        val notification = Notification.Builder(this, channel)
            .setSmallIcon(R.drawable.ic_stat_ferrybeam)
            .setContentTitle(title)
            .setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setContentIntent(open)
            .setAutoCancel(true)
            .build()
        manager.notify(id, notification)
    }

    private fun handleShare(intent: Intent?) {
        if (intent == null) return
        val action = intent.action
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return

        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
        val all = collectUris(intent)
        val uris = all.filter(::acceptableShareUri)
        if (uris.size != all.size) Log.w(TAG, "refused ${all.size - uris.size} shared item(s)")
        // A share whose files were all refused is dropped as a whole (its
        // EXTRA_TEXT would only be a caption).
        if (all.isNotEmpty() && uris.isEmpty()) {
            intent.action = Intent.ACTION_MAIN
            return
        }
        // Consume the intent so it is not handled again.
        intent.action = Intent.ACTION_MAIN

        io.execute {
            // The read grant on a shared content URI lasts only as long as
            // this activity, and the core needs a real file path, so the bytes
            // are copied into app-private storage first.
            val paths = uris.mapNotNull { copyToOutbox(it) }
            val share = mapOf<String, Any?>(
                // Apps often put a caption in EXTRA_TEXT next to a file; keep
                // text only when it is the thing being shared.
                "text" to if (paths.isEmpty()) text else null,
                "paths" to paths,
            )
            main.post { deliver(share) }
        }
    }

    /**
     * The system photo picker (Android 13+; no storage permission needed),
     * or the document picker limited to images and videos before that.
     * Picked items are copied into the outbox like shared ones.
     */
    private fun pickPhotos(result: MethodChannel.Result) {
        if (photoResult != null) {
            result.error("busy", "a photo picker is already open", null)
            return
        }
        val intent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            Intent(MediaStore.ACTION_PICK_IMAGES)
                .putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, MediaStore.getPickImagesMaxLimit())
        } else {
            Intent(Intent.ACTION_GET_CONTENT)
                .setType("*/*")
                .addCategory(Intent.CATEGORY_OPENABLE)
                .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("image/*", "video/*"))
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
        }
        photoResult = result
        try {
            @Suppress("DEPRECATION")
            startActivityForResult(intent, REQUEST_PHOTOS)
        } catch (e: Exception) {
            photoResult = null
            result.error("unavailable", e.message, null)
        }
    }

    private fun onPhotosPicked(resultCode: Int, data: Intent?) {
        val result = photoResult ?: return
        photoResult = null
        val uris = if (resultCode == RESULT_OK && data != null) {
            collectUris(data).ifEmpty { listOfNotNull(data.data) }
        } else {
            emptyList()
        }
        io.execute {
            val paths = uris.filter(::acceptableShareUri).mapNotNull(::copyToOutbox)
            main.post { result.success(paths) }
        }
    }

    private fun collectUris(intent: Intent): List<Uri> {
        val uris = LinkedHashSet<Uri>()
        val clip: ClipData? = intent.clipData
        if (clip != null) {
            for (i in 0 until clip.itemCount) clip.getItemAt(i).uri?.let(uris::add)
        }
        if (uris.isEmpty()) {
            @Suppress("DEPRECATION")
            when (intent.action) {
                Intent.ACTION_SEND ->
                    (intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))?.let(uris::add)
                Intent.ACTION_SEND_MULTIPLE ->
                    intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)?.let(uris::addAll)
            }
        }
        return uris.toList()
    }

    /**
     * Only `content://` URIs from *another* app's provider. Refuses
     * `file://` (it would let any app make FerryBeam read and send its own
     * private files), every other scheme, and content URIs served by this
     * app's own providers.
     */
    private fun acceptableShareUri(uri: Uri): Boolean {
        if (uri.scheme != ContentResolver.SCHEME_CONTENT) return false
        val authority = uri.authority ?: return false
        if (authority == packageName || authority.startsWith("$packageName.")) return false
        val provider = packageManager.resolveContentProvider(authority, 0) ?: return false
        return provider.packageName != packageName
    }

    private fun deliver(share: Map<String, Any?>) {
        val channel = channel
        if (dartListening && channel != null) {
            channel.invokeMethod("onShare", share)
        } else {
            pendingShare = share
        }
    }

    /** Copies a shared item to `cache/outbox/<n>/<display name>`; null on failure. */
    private fun copyToOutbox(uri: Uri): String? {
        val dir = File(File(cacheDir, OUTBOX), System.nanoTime().toString())
        return try {
            val name = sanitize(displayName(uri) ?: uri.lastPathSegment ?: "file")
            dir.mkdirs()
            val target = File(dir, name)
            contentResolver.openInputStream(uri)?.use { input ->
                target.outputStream().use { output -> input.copyTo(output) }
            } ?: return null
            target.absolutePath
        } catch (e: Exception) {
            Log.w(TAG, "could not read a shared item", e)
            dir.deleteRecursively()
            null
        }
    }

    private fun displayName(uri: Uri): String? {
        if (uri.scheme != "content") return null
        return contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { cursor -> if (cursor.moveToFirst()) cursor.getString(0) else null }
    }

    /** A display name comes from another app; never let it leave the outbox. */
    private fun sanitize(name: String): String {
        val cleaned = name.replace(Regex("[\\\\/:*?\"<>|\\u0000-\\u001f]"), "_").trim().trim('.')
        return cleaned.ifEmpty { "file" }.take(200)
    }

    companion object {
        private const val TAG = "FerryBeam"
        private const val CHANNEL = "app.ferrybeam/android"
        private const val REQUEST_NOTIFICATIONS = 41

        /** `cache/outbox/<n>/<name>`, one folder per file (lib/state/outbox.dart). */
        private const val OUTBOX = "outbox"
        private const val REQUEST_PHOTOS = 7301

        /** Debug launch options, e.g. `--es fb_args "--open=probe"`. */
        private const val EXTRA_ARGS = "fb_args"
    }
}
