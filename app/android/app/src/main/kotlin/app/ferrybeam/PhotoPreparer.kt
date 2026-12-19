package app.ferrybeam

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ColorSpace
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.media.ExifInterface
import android.os.Build
import androidx.annotation.RequiresApi
import java.io.File
import java.io.FileInputStream
import kotlin.math.max
import kotlin.math.roundToInt

/**
 * Converts picked photos into a form every device can show before they are
 * sent ("+" > "Photos" with "Send photos as originals" off,
 * `lib/ui/timeline/timeline_page.dart`):
 *
 *  - HEIC / HEIF becomes a JPEG (`<base>.jpg`), its long edge scaled down to
 *    at most [MAX_LONG_EDGE] (Android 9 and later; earlier versions cannot
 *    decode it and keep it as it is).
 *  - A JPEG whose long edge is over [MAX_LONG_EDGE] is re-encoded at that
 *    size under its own name.
 *  - Everything else (smaller JPEGs, PNG, GIF, WebP, RAW, videos) is kept.
 *
 * The format is read from the file's content, not its name. Orientation is
 * applied to the pixels and the result is sRGB, written at
 * [JPEG_QUALITY]. Capture time and camera settings are copied over; GPS
 * tags never are. Any failure keeps the original: preparing never makes a
 * send fail.
 *
 * Blocking; run it on a worker thread, one call at a time.
 */
class PhotoPreparer(outboxDir: File) {
    private val outbox: File? = try {
        outboxDir.canonicalFile
    } catch (e: Exception) {
        null
    }

    /** One path per input, same order: the input, or the converted file. */
    fun prepare(paths: List<String>): List<String> = paths.map(::prepareOne)

    private fun prepareOne(path: String): String {
        val file = File(path)
        if (!insideOutbox(file)) return path
        val format = try {
            sniff(file)
        } catch (e: Exception) {
            NativeBridge.log("photo not read (${e.javaClass.simpleName})", warn = true)
            return path
        }
        val size = file.length()
        val bounds = orientedBounds(file, format)
        fun kept(): String {
            NativeBridge.log("photo kept: ${format.mime} ${dims(bounds)} $size B")
            return path
        }
        val convert = when (format) {
            Format.HEIF -> Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
            Format.JPEG -> bounds != null && max(bounds.first, bounds.second) > MAX_LONG_EDGE
            else -> false
        }
        if (!convert) return kept()

        val dir = file.parentFile ?: return kept()
        val temp = File(dir, ".${file.name}.prepare")
        try {
            var shown = bounds
            val bitmap = decode(file, format) { shown = it } ?: run {
                NativeBridge.log("photo not converted: could not decode", warn = true)
                temp.delete()
                return kept()
            }
            try {
                writeJpeg(bitmap, temp)
                try {
                    copyMetadata(file, temp)
                } catch (e: Exception) {
                    // A failed save can leave the file half-written; write
                    // the pixels again without metadata.
                    NativeBridge.log(
                        "photo metadata not copied (${e.javaClass.simpleName})",
                        warn = true,
                    )
                    temp.delete()
                    writeJpeg(bitmap, temp)
                }
                val target = targetFile(file, format)
                if (!temp.renameTo(target)) throw java.io.IOException("rename failed")
                if (target != file) file.delete()
                NativeBridge.log(
                    "photo prepared: ${format.mime} ${dims(shown)} $size B -> " +
                        "image/jpeg ${bitmap.width}x${bitmap.height} ${target.length()} B",
                )
                return target.absolutePath
            } finally {
                bitmap.recycle()
            }
        } catch (e: Throwable) {
            // OutOfMemoryError included: a photo too large to convert is
            // sent as it is.
            if (e is VirtualMachineError && e !is OutOfMemoryError) throw e
            NativeBridge.log("photo not converted (${e.javaClass.simpleName})", warn = true)
            temp.delete()
            return kept()
        }
    }

    /** Only files the app copied into its outbox are ever replaced. */
    private fun insideOutbox(file: File): Boolean {
        val root = outbox ?: return false
        return try {
            val canonical = file.canonicalFile
            canonical.isFile && canonical.path.startsWith(root.path + File.separator)
        } catch (e: Exception) {
            false
        }
    }

    /** HEIF becomes `<base>.jpg`; a JPEG keeps its name. */
    private fun targetFile(file: File, format: Format): File {
        if (format == Format.JPEG) return file
        val dot = file.name.lastIndexOf('.')
        val base = if (dot > 0) file.name.substring(0, dot) else file.name
        val dir = file.parentFile
        var target = File(dir, "$base.jpg")
        var n = 1
        while (target.exists() && target != file) {
            target = File(dir, "$base-${n++}.jpg")
        }
        return target
    }

    /** [onSize] gets the photo's size as shown, when the decoder knows it. */
    private fun decode(file: File, format: Format, onSize: (Pair<Int, Int>) -> Unit): Bitmap? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            decodeWithImageDecoder(file, onSize)
        } else if (format == Format.JPEG) {
            decodeWithBitmapFactory(file)
        } else {
            null
        }

    /**
     * ImageDecoder applies the orientation itself (EXIF in a JPEG, the
     * rotation in a HEIF; the size it reports is already turned) and
     * samples while decoding to reach the target size, so a large photo is
     * never held at full resolution.
     */
    @RequiresApi(Build.VERSION_CODES.P)
    private fun decodeWithImageDecoder(file: File, onSize: (Pair<Int, Int>) -> Unit): Bitmap =
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
            onSize(info.size.width to info.size.height)
            val (w, h) = fit(info.size.width, info.size.height)
            if (w != info.size.width || h != info.size.height) decoder.setTargetSize(w, h)
            // Pixels the encoder can read (the default may be a hardware
            // bitmap), converted to sRGB.
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            decoder.setTargetColorSpace(ColorSpace.get(ColorSpace.Named.SRGB))
        }

    /**
     * Android 7 and 8: sample down while decoding (powers of two), then
     * rotate and scale to the exact size in one step.
     */
    private fun decodeWithBitmapFactory(file: File): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.path, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= MAX_LONG_EDGE) sample *= 2
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                inPreferredColorSpace = ColorSpace.get(ColorSpace.Named.SRGB)
            }
        }
        val sampled = BitmapFactory.decodeFile(file.path, options) ?: return null
        val matrix = orientationMatrix(exifOrientation(file))
        val (w, h) = fit(sampled.width, sampled.height)
        val scale = w.toFloat() / sampled.width
        if (scale != 1f) matrix.postScale(scale, scale)
        if (matrix.isIdentity) return sampled
        val result = Bitmap.createBitmap(sampled, 0, 0, sampled.width, sampled.height, matrix, true)
        if (result !== sampled) sampled.recycle()
        return result
    }

    private fun writeJpeg(bitmap: Bitmap, target: File) {
        val ok = target.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, it) }
        if (!ok) throw java.io.IOException("encoding failed")
    }

    /**
     * Capture time and camera settings from [source] onto the new JPEG,
     * with orientation "normal" (the pixels are already turned). GPS tags
     * are not in the list and so never copied.
     */
    private fun copyMetadata(source: File, target: File) {
        val from = ExifInterface(source.path)
        val to = ExifInterface(target.path)
        val tags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            COPIED_TAGS + OFFSET_TIME_TAGS
        } else {
            COPIED_TAGS
        }
        for (tag in tags) {
            from.getAttribute(tag)?.let { to.setAttribute(tag, it) }
        }
        to.setAttribute(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL.toString())
        to.saveAttributes()
    }

    /** Width and height as shown (EXIF orientation applied); null if unknown. */
    private fun orientedBounds(file: File, format: Format): Pair<Int, Int>? {
        if (!format.image) return null
        return try {
            val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(file.path, options)
            val w = options.outWidth
            val h = options.outHeight
            if (w <= 0 || h <= 0) return null
            // BitmapFactory reports the stored size; orientations 5 to 8
            // turn the picture by a quarter.
            val turned = format == Format.JPEG && exifOrientation(file) in 5..8
            if (turned) h to w else w to h
        } catch (e: Exception) {
            null
        }
    }

    private fun exifOrientation(file: File): Int = try {
        ExifInterface(file.path).getAttributeInt(
            ExifInterface.TAG_ORIENTATION,
            ExifInterface.ORIENTATION_NORMAL,
        )
    } catch (e: Exception) {
        ExifInterface.ORIENTATION_NORMAL
    }

    private enum class Format(val mime: String, val image: Boolean) {
        JPEG("image/jpeg", true),
        HEIF("image/heic", true),
        AVIF("image/avif", true),
        PNG("image/png", true),
        GIF("image/gif", true),
        WEBP("image/webp", true),
        VIDEO("video/mp4", false),
        OTHER("application/octet-stream", false),
    }

    /** The format from the first bytes of the file. */
    private fun sniff(file: File): Format {
        val head = ByteArray(64)
        val n = FileInputStream(file).use { input ->
            var read = 0
            while (read < head.size) {
                val r = input.read(head, read, head.size - read)
                if (r < 0) break
                read += r
            }
            read
        }
        fun at(i: Int) = if (i < n) head[i].toInt() and 0xff else -1
        fun ascii(from: Int, len: Int) =
            if (from + len <= n) String(head, from, len, Charsets.ISO_8859_1) else ""
        return when {
            at(0) == 0xff && at(1) == 0xd8 && at(2) == 0xff -> Format.JPEG
            at(0) == 0x89 && ascii(1, 3) == "PNG" -> Format.PNG
            ascii(0, 4) == "GIF8" -> Format.GIF
            ascii(0, 4) == "RIFF" && ascii(8, 4) == "WEBP" -> Format.WEBP
            ascii(4, 4) == "ftyp" -> isoFormat(head, n)
            else -> Format.OTHER
        }
    }

    /**
     * An ISO base media file (`ftyp` box): HEIF, AVIF, or a video. The
     * major brand decides; for the generic `mif1` / `msf1` the compatible
     * brands tell AVIF from HEIF.
     */
    private fun isoFormat(head: ByteArray, n: Int): Format {
        val boxSize = ((head[0].toInt() and 0xff) shl 24) or
            ((head[1].toInt() and 0xff) shl 16) or
            ((head[2].toInt() and 0xff) shl 8) or
            (head[3].toInt() and 0xff)
        val end = minOf(n, if (boxSize in 16..n) boxSize else n)
        if (end < 12) return Format.OTHER
        val major = String(head, 8, 4, Charsets.ISO_8859_1)
        val compatible = (16 until end - 3 step 4).map {
            String(head, it, 4, Charsets.ISO_8859_1)
        }
        return when {
            major in AVIF_BRANDS -> Format.AVIF
            major in HEIF_BRANDS -> Format.HEIF
            major in GENERIC_IMAGE_BRANDS ->
                if (compatible.any { it in AVIF_BRANDS }) Format.AVIF else Format.HEIF
            else -> Format.VIDEO
        }
    }

    private fun dims(bounds: Pair<Int, Int>?): String =
        if (bounds == null) "?x?" else "${bounds.first}x${bounds.second}"

    companion object {
        /** The long edge of a prepared photo, in pixels. */
        const val MAX_LONG_EDGE = 2048

        /** JPEG quality of a prepared photo (0–100). */
        const val JPEG_QUALITY = 80

        private val HEIF_BRANDS =
            setOf("heic", "heix", "heim", "heis", "hevc", "hevx", "hevm", "hevs")
        private val AVIF_BRANDS = setOf("avif", "avis")
        private val GENERIC_IMAGE_BRANDS = setOf("mif1", "msf1")

        /** Capture time and camera settings. Never any GPS tag. */
        private val COPIED_TAGS = listOf(
            ExifInterface.TAG_DATETIME,
            ExifInterface.TAG_DATETIME_ORIGINAL,
            ExifInterface.TAG_DATETIME_DIGITIZED,
            ExifInterface.TAG_SUBSEC_TIME,
            ExifInterface.TAG_SUBSEC_TIME_ORIGINAL,
            ExifInterface.TAG_SUBSEC_TIME_DIGITIZED,
            ExifInterface.TAG_MAKE,
            ExifInterface.TAG_MODEL,
            ExifInterface.TAG_EXPOSURE_TIME,
            ExifInterface.TAG_EXPOSURE_PROGRAM,
            ExifInterface.TAG_EXPOSURE_MODE,
            ExifInterface.TAG_EXPOSURE_BIAS_VALUE,
            ExifInterface.TAG_SHUTTER_SPEED_VALUE,
            ExifInterface.TAG_METERING_MODE,
            ExifInterface.TAG_F_NUMBER,
            ExifInterface.TAG_APERTURE_VALUE,
            ExifInterface.TAG_MAX_APERTURE_VALUE,
            ExifInterface.TAG_ISO_SPEED_RATINGS,
            ExifInterface.TAG_FOCAL_LENGTH,
            ExifInterface.TAG_FOCAL_LENGTH_IN_35MM_FILM,
            ExifInterface.TAG_FLASH,
            ExifInterface.TAG_WHITE_BALANCE,
        )

        /** Only Android 11 and later know these tags. */
        private val OFFSET_TIME_TAGS = listOf(
            ExifInterface.TAG_OFFSET_TIME,
            ExifInterface.TAG_OFFSET_TIME_ORIGINAL,
            ExifInterface.TAG_OFFSET_TIME_DIGITIZED,
        )

        /** Width and height with the long edge at most [MAX_LONG_EDGE]. */
        private fun fit(width: Int, height: Int): Pair<Int, Int> {
            val long = max(width, height)
            if (long <= MAX_LONG_EDGE) return width to height
            val scale = MAX_LONG_EDGE.toDouble() / long
            return max(1, (width * scale).roundToInt()) to max(1, (height * scale).roundToInt())
        }

        /** The transform that shows a picture stored with this EXIF orientation upright. */
        private fun orientationMatrix(orientation: Int): Matrix = Matrix().apply {
            when (orientation) {
                ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> setScale(-1f, 1f)
                ExifInterface.ORIENTATION_ROTATE_180 -> setRotate(180f)
                ExifInterface.ORIENTATION_FLIP_VERTICAL -> {
                    setRotate(180f)
                    postScale(-1f, 1f)
                }
                ExifInterface.ORIENTATION_TRANSPOSE -> {
                    setRotate(90f)
                    postScale(-1f, 1f)
                }
                ExifInterface.ORIENTATION_ROTATE_90 -> setRotate(90f)
                ExifInterface.ORIENTATION_TRANSVERSE -> {
                    setRotate(-90f)
                    postScale(-1f, 1f)
                }
                ExifInterface.ORIENTATION_ROTATE_270 -> setRotate(-90f)
            }
        }
    }
}
