package app.ferrybeam

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ComponentName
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
import androidx.core.content.FileProvider
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.io.IOException
import java.security.SecureRandom
import java.util.concurrent.Executors

/**
 * Hosts the Flutter UI and owns the `app.ferrybeam/android` method channel:
 * share-sheet intake, the photo picker and preparing picked photos
 * (PhotoPreparer), notifications, the transfer foreground service, the
 * multicast lock, what can be done with received files (ReceivedFiles), and
 * app updates (who installed the app, the browser, the system's installer).
 */
class MainActivity : FlutterActivity() {
    private var channel: MethodChannel? = null
    private val main = Handler(Looper.getMainLooper())
    private val io = Executors.newSingleThreadExecutor()

    /** A share that arrived before Dart asked for it. */
    private var pendingShare: Map<String, Any?>? = null

    /** True once Dart has called `takeInitialShare`; later shares are pushed. */
    private var dartListening = false

    /** The conversation of a notification tapped before Dart asked for it. */
    private var pendingTap: String? = null

    /** True once Dart has called `takeNotificationTap`; later taps are pushed. */
    private var tapListening = false

    /** The Dart call waiting for the notification permission dialog. */
    private var permissionResult: MethodChannel.Result? = null

    /** The Dart call waiting for the photo picker. */
    private var photoResult: MethodChannel.Result? = null

    /** Opening, sharing and saving files FerryBeam keeps. */
    private val files by lazy { ReceivedFiles(this, io) }

    /** Converting picked photos before they are sent; one photo at a time. */
    private val photoWork = Executors.newSingleThreadExecutor()
    private val photoPreparer by lazy { PhotoPreparer(File(cacheDir, OUTBOX)) }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        // The `app.ferrybeam/ble` channel (BleLink.kt).
        flutterEngine.plugins.add(BleLink.Plugin())
        // The `app.ferrybeam/wifi_link` channel (WifiLink.kt).
        flutterEngine.plugins.add(WifiLink.Plugin())
        channel =MethodChannel(flutterEngine.dartExecutor.binaryMessenger, CHANNEL).also {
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
                            call.argument<String>("target"),
                        )
                        result.success(null)
                    }
                    "takeNotificationTap" -> {
                        tapListening = true
                        result.success(pendingTap)
                        pendingTap = null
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
                    "preparePhotos" -> preparePhotos(call.argument<List<Any?>>("paths"), result)
                    "setMulticastLock" -> {
                        MulticastLock.set(this, call.arguments as? Boolean ?: false)
                        Log.i(TAG, "multicast lock held=${MulticastLock.isHeld()}")
                        result.success(null)
                    }
                    // lib/platform/real_platform_services.dart (updateMode):
                    // an app from Google Play is updated by the store.
                    "installerPackage" -> result.success(installerPackage())
                    "openUrl" -> openUrl(call.argument<String>("url"), setOf("https"), result)
                    // A web address in a message (lib/ui/timeline/links.dart).
                    "openLink" ->
                        openUrl(call.argument<String>("url"), setOf("https", "http"), result)
                    "installUpdate" -> installUpdate(call.argument<String>("path"), result)
                    else -> result.notImplemented()
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Only a fresh launch carries a share; a recreated activity (rotation,
        // process restore) would otherwise send the same thing twice.
        if (savedInstanceState == null) {
            handleShare(intent)
            handleNotificationTap(intent)
        }
        if (!BuildConfig.FB_TEST_HOOKS && intent?.hasExtra(EXTRA_ARGS) == true) {
            Log.w(TAG, "ignoring launch options: this build has no test hooks")
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleShare(intent)
        handleNotificationTap(intent)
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
        photoWork.shutdown()
        super.onDestroy()
    }

    /**
     * Where the core keeps its data (app-private; received files live inside
     * it, docs/architecture/file-transfer.md), the device name, and the key-encryption key
     * that seals the identity key (see KeyVault).
     */
    private fun nodeEnvironment(): Map<String, Any?> {
        val kek = try {
            KeyVault.keyEncryptionKey(this)
        } catch (e: Exception) {
            Log.e(TAG, "Keystore unavailable; identity key will not be sealed", e)
            NativeBridge.log("Keystore unavailable (${e.javaClass.simpleName}); identity key will not be sealed", warn = true)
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
            // Where lib/state/update_controller.dart downloads a new APK;
            // installUpdate hands over files from here only.
            "updateDir" to File(cacheDir, UPDATE).absolutePath,
        )
    }

    /** The package that installed FerryBeam (`com.android.vending` for Google Play), or null. */
    private fun installerPackage(): String? = try {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            packageManager.getInstallSourceInfo(packageName).installingPackageName
        } else {
            @Suppress("DEPRECATION")
            packageManager.getInstallerPackageName(packageName)
        }
    } catch (e: Exception) {
        Log.w(TAG, "installer package unknown", e)
        null
    }

    /** Opens a new version's download page in the browser; only https addresses. */
    private fun openUrl(url: String?, schemes: Set<String>, result: MethodChannel.Result) {
        val uri = url?.let(Uri::parse)
        if (uri == null || uri.scheme !in schemes || uri.host.isNullOrEmpty()) {
            result.error("invalid_url", "only $schemes addresses are opened", null)
            return
        }
        try {
            startActivity(
                Intent(Intent.ACTION_VIEW, uri)
                    .addCategory(Intent.CATEGORY_BROWSABLE)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            result.success(null)
        } catch (e: ActivityNotFoundException) {
            result.error("no_browser", "no app opens web addresses", null)
        }
    }

    /**
     * Hands a downloaded update (already checked against the signed manifest's
     * size and SHA-256 in Rust) to the system's package installer. Only a
     * regular `.apk` file directly inside `<cache>/update` is accepted; it goes
     * out as a read-only `content://` address from our FileProvider
     * (`res/xml/file_paths.xml`, `update/`). The installer asks the user, and
     * on Android 8+ first asks them to allow FerryBeam as a source if they
     * have not (REQUEST_INSTALL_PACKAGES in the manifest makes that possible).
     * Android itself refuses an APK not signed with FerryBeam's key.
     *
     * The intent names the system's installer ([systemInstaller]): other apps
     * may say they open APK files too (file-transfer tools do), and the
     * system would then ask the user which app to use.
     */
    private fun installUpdate(path: String?, result: MethodChannel.Result) {
        val file = try {
            val dir = File(cacheDir, UPDATE).canonicalFile
            path?.let { File(it).canonicalFile }
                ?.takeIf { it.parentFile == dir && it.name.endsWith(".apk") && it.isFile }
        } catch (e: IOException) {
            null
        }
        if (file == null) {
            Log.w(TAG, "refused an update outside the update folder")
            result.error("invalid_path", "not a downloaded update", null)
            return
        }
        try {
            val uri = FileProvider.getUriForFile(this, "$packageName.files", file)
            val intent = Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, APK_TYPE)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            systemInstaller(intent)?.let { intent.component = it }
            startActivity(intent)
            result.success(null)
        } catch (e: ActivityNotFoundException) {
            result.error("no_installer", "no app installs packages", null)
        } catch (e: Exception) {
            Log.w(TAG, "could not start the package installer", e)
            result.error("install_failed", e.javaClass.simpleName, null)
        }
    }

    /**
     * The activity of a system app that opens [intent] (an APK): the system's
     * package installer. Apps the user installed are left out. Null when the
     * system names none; the intent then goes out as it is and the system
     * picks. The manifest's `<queries>` entry lets us see the installer.
     */
    private fun systemInstaller(intent: Intent): ComponentName? {
        val flags = PackageManager.MATCH_SYSTEM_ONLY or PackageManager.MATCH_DEFAULT_ONLY
        val found = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            packageManager.queryIntentActivities(
                intent,
                PackageManager.ResolveInfoFlags.of(flags.toLong()),
            )
        } else {
            @Suppress("DEPRECATION")
            packageManager.queryIntentActivities(intent, flags)
        }
        val activity = found.firstOrNull()?.activityInfo ?: return null
        return ComponentName(activity.packageName, activity.name)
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

    private fun showNotification(
        id: Int,
        title: String,
        body: String,
        important: Boolean,
        target: String?,
    ) {
        val manager = getSystemService(NotificationManager::class.java)
        if (!manager.areNotificationsEnabled()) return
        val launch = Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        if (target != null && target.length <= MAX_TARGET) {
            // A tap opens the conversation. The token is FerryBeam's own
            // secret, so another app starting this activity with the same
            // extras is not taken for a tap.
            launch.action = ACTION_OPEN_CONVERSATION
            launch.putExtra(EXTRA_TARGET, target)
            launch.putExtra(EXTRA_TAP_TOKEN, tapToken())
        }
        val open = PendingIntent.getActivity(
            this,
            // One per notification id, so each keeps its own conversation.
            id,
            launch,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val channel =
            if (important) FerryBeamApp.CHANNEL_ACTIONS else FerryBeamApp.CHANNEL_ARRIVALS
        val notification = FerryBeamApp.notificationBuilder(this, channel)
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
        if (uris.size != all.size) NativeBridge.log("refused ${all.size - uris.size} shared item(s)", warn = true)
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

    /**
     * Converts picked photos for sending (PhotoPreparer), one at a time on
     * [photoWork] so a slow conversion never holds up share intake or the
     * Keystore. Answers one path per input, in the same order.
     */
    private fun preparePhotos(raw: List<Any?>?, result: MethodChannel.Result) {
        if (raw == null || raw.any { it !is String }) {
            result.error("invalid", "paths must be a list of strings", null)
            return
        }
        val paths = raw.map { it as String }
        photoWork.execute {
            val prepared = try {
                photoPreparer.prepare(paths)
            } catch (e: Throwable) {
                if (e is VirtualMachineError && e !is OutOfMemoryError) throw e
                NativeBridge.log("photos not prepared (${e.javaClass.simpleName})", warn = true)
                paths
            }
            main.post { result.success(prepared) }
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

    /**
     * A tap on one of FerryBeam's notifications: hands its conversation to
     * Dart, which opens it only if it is one it knows. Anything else that
     * starts the activity with these extras (no or a wrong token) is ignored.
     */
    private fun handleNotificationTap(intent: Intent?) {
        if (intent?.action != ACTION_OPEN_CONVERSATION) return
        val target = intent.getStringExtra(EXTRA_TARGET)
        val token = intent.getStringExtra(EXTRA_TAP_TOKEN)
        // Consume it so a recreated activity does not open it again.
        intent.action = Intent.ACTION_MAIN
        intent.removeExtra(EXTRA_TARGET)
        intent.removeExtra(EXTRA_TAP_TOKEN)
        if (target == null || target.length > MAX_TARGET || token == null || token != tapToken()) {
            Log.w(TAG, "ignoring a notification tap that FerryBeam did not create")
            return
        }
        val channel = channel
        if (tapListening && channel != null) {
            channel.invokeMethod("notificationTapped", mapOf("target" to target))
        } else {
            pendingTap = target
        }
    }

    /**
     * A random secret kept in app-private storage (so it survives a restart
     * of the process, when the notification may still be on screen).
     */
    private fun tapToken(): String {
        val file = File(filesDir, TAP_TOKEN_FILE)
        try {
            val existing = file.takeIf { it.isFile }?.readText()?.trim()
            if (existing != null && existing.length == 32) return existing
        } catch (e: Exception) {
            Log.w(TAG, "notification token unreadable: ${e.message}")
        }
        val bytes = ByteArray(16).also { SecureRandom().nextBytes(it) }
        val token = bytes.joinToString("") { "%02x".format(it) }
        try {
            file.writeText(token)
        } catch (e: Exception) {
            Log.w(TAG, "notification token not saved: ${e.message}")
        }
        return token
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

        /** `cache/update/`: a downloaded update (lib/state/update_controller.dart). */
        private const val UPDATE = "update"
        private const val APK_TYPE = "application/vnd.android.package-archive"

        /** Debug launch options, e.g. `--es fb_args "--open=probe"`. */
        private const val EXTRA_ARGS = "fb_args"

        /** A notification tap: open the conversation in [EXTRA_TARGET]. */
        private const val ACTION_OPEN_CONVERSATION = "app.ferrybeam.OPEN_CONVERSATION"
        private const val EXTRA_TARGET = "app.ferrybeam.target"
        private const val EXTRA_TAP_TOKEN = "app.ferrybeam.tap_token"
        private const val TAP_TOKEN_FILE = "notification-token"

        /** `with:` and a 64-character device id fit with room to spare. */
        private const val MAX_TARGET = 80
    }
}
