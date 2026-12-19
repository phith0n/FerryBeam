package app.ferrybeam

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.util.Log
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.concurrent.Executor

/**
 * What Android can do with a file FerryBeam keeps (`lib/ui/files/file_actions.dart`):
 * open it in another app (`ACTION_VIEW`), pick the app (a chooser), save a
 * copy to the photo library or through the system's "save to" screen, put a
 * picture on the clipboard ("Copy image").
 *
 * Other apps only ever get a `content://` address from our [FileProvider]
 * (`res/xml/file_paths.xml` exposes `ferrybeam/files/received/`,
 * `ferrybeam/files/sent/` and, for MainActivity's update hand-over only, the
 * cache's `update/`; never the data directory with the identity key and
 * database), for one file at a time and read-only
 * ([Intent.FLAG_GRANT_READ_URI_PERMISSION], no write). Every path is checked
 * against `<data dir>/files` ([setRoot], first call wins): a finished
 * regular file below it, never a partial download (`.fbpart`).
 *
 * The type handed to other apps comes from the file's (already cleaned)
 * extension, not from the type the sending device claimed.
 */
class ReceivedFiles(private val activity: Activity, private val io: Executor) {
    private val main = Handler(Looper.getMainLooper())
    private var root: File? = null

    /** A "save to" screen that is open: the file and the Dart call waiting. */
    private var pendingSave: Pair<File, MethodChannel.Result>? = null

    fun setRoot(path: String?) {
        if (root != null || path.isNullOrEmpty()) return
        root = File(path).canonicalFile
    }

    /** [path] if it is a finished file inside FerryBeam's storage. */
    private fun checked(path: String?): File? {
        val root = root ?: return null
        if (path.isNullOrEmpty()) return null
        val file = try {
            File(path).canonicalFile
        } catch (e: Exception) {
            return null
        }
        val inside = file.path.startsWith(root.path + File.separator)
        if (!inside || file.name.endsWith(".fbpart") || !file.isFile) {
            Log.w(TAG, "refused a file outside FerryBeam's storage")
            return null
        }
        return file
    }

    private fun contentUri(file: File): Uri =
        FileProvider.getUriForFile(activity, "${activity.packageName}.files", file)

    private fun typeOf(file: File): String {
        val ext = file.extension.lowercase()
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
    }

    private fun viewIntent(file: File): Intent {
        val uri = contentUri(file)
        return Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, typeOf(file))
            // The grant travels with the intent (and through a chooser via
            // the clip data); it ends when the receiving activity's task does.
            clipData = ClipData.newRawUri("", uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    }

    /** "opened", "noApp" or "failed". */
    fun preview(path: String?): String {
        val file = checked(path) ?: return "failed"
        return try {
            activity.startActivity(viewIntent(file))
            "opened"
        } catch (e: ActivityNotFoundException) {
            "noApp"
        } catch (e: Exception) {
            Log.w(TAG, "could not open a file", e)
            "failed"
        }
    }

    /** The system's app chooser for the file. */
    fun openWith(path: String?): String {
        val file = checked(path) ?: return "failed"
        return try {
            activity.startActivity(Intent.createChooser(viewIntent(file), null))
            "opened"
        } catch (e: Exception) {
            Log.w(TAG, "could not offer apps for a file", e)
            "failed"
        }
    }

    /**
     * "Copy image": the picture's `content://` address on the clipboard. The
     * clipboard service lets the app that pastes it read that one file (our
     * provider allows grants; it stays unexported), for as long as the clip
     * is current. The file goes as it is; Android reads the usual picture
     * types itself. True if it is on the clipboard.
     */
    fun copyImage(path: String?): Boolean {
        val file = checked(path) ?: return false
        return try {
            val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return false
            clipboard.setPrimaryClip(ClipData.newUri(activity.contentResolver, file.name, contentUri(file)))
            true
        } catch (e: Exception) {
            Log.w(TAG, "could not copy a picture", e)
            false
        }
    }

    /**
     * Pictures and videos into the photo library (Pictures/FerryBeam,
     * Movies/FerryBeam; no permission needed on Android 10+), anything else
     * (and everything on older Android) through the system's "save to"
     * screen. Answers "photos", "files", or null when the user cancelled.
     */
    fun save(path: String?, kind: String?, result: MethodChannel.Result) {
        val file = checked(path)
        if (file == null) {
            result.error("refused", "not a received file", null)
            return
        }
        val media = kind == "image" || kind == "video"
        if (media && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            io.execute {
                val saved = try {
                    saveToMediaStore(file, video = kind == "video")
                } catch (e: Exception) {
                    Log.w(TAG, "photo library refused the file", e)
                    false
                }
                main.post { if (saved) result.success("photos") else saveToDocument(file, result) }
            }
        } else {
            saveToDocument(file, result)
        }
    }

    private fun saveToMediaStore(file: File, video: Boolean): Boolean {
        val resolver = activity.contentResolver
        val collection = if (video) {
            MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        } else {
            MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        }
        val folder = if (video) Environment.DIRECTORY_MOVIES else Environment.DIRECTORY_PICTURES
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
            put(MediaStore.MediaColumns.MIME_TYPE, typeOf(file))
            put(MediaStore.MediaColumns.RELATIVE_PATH, "$folder/$MEDIA_FOLDER")
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = resolver.insert(collection, values) ?: return false
        try {
            resolver.openOutputStream(uri)?.use { out -> file.inputStream().use { it.copyTo(out) } }
                ?: throw IllegalStateException("no output stream")
            resolver.update(
                uri,
                ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) },
                null,
                null,
            )
            return true
        } catch (e: Exception) {
            resolver.delete(uri, null, null)
            throw e
        }
    }

    private fun saveToDocument(file: File, result: MethodChannel.Result) {
        if (pendingSave != null) {
            result.success(null)
            return
        }
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType(typeOf(file))
            .putExtra(Intent.EXTRA_TITLE, file.name)
        pendingSave = file to result
        try {
            @Suppress("DEPRECATION")
            activity.startActivityForResult(intent, REQUEST_SAVE)
        } catch (e: ActivityNotFoundException) {
            pendingSave = null
            result.error("no_saver", "no app can save files", null)
        }
    }

    /** From [MainActivity.onActivityResult]; true if it was ours. */
    fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?): Boolean {
        if (requestCode != REQUEST_SAVE) return false
        val (file, result) = pendingSave ?: return true
        pendingSave = null
        val target = data?.data
        if (resultCode != Activity.RESULT_OK || target == null) {
            result.success(null)
            return true
        }
        io.execute {
            val error = try {
                activity.contentResolver.openOutputStream(target, "wt")?.use { out ->
                    file.inputStream().use { it.copyTo(out) }
                } ?: throw IllegalStateException("no output stream")
                null
            } catch (e: Exception) {
                Log.w(TAG, "could not save a file", e)
                e
            }
            main.post {
                if (error == null) {
                    result.success("files")
                } else {
                    result.error("save_failed", error.toString(), null)
                }
            }
        }
        return true
    }

    companion object {
        private const val TAG = "FerryBeam"

        /** Pictures/…, Movies/…: the dev app (test hooks) keeps its own. */
        private val MEDIA_FOLDER = if (BuildConfig.FB_TEST_HOOKS) "FerryBeam-dev" else "FerryBeam"
        private const val REQUEST_SAVE = 42
    }
}
