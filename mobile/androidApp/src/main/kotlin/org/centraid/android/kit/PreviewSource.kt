package org.centraid.android.kit

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.ExifInterface
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.ProxyFileDescriptorCallback
import android.os.storage.StorageManager
import androidx.annotation.RequiresApi
import okio.ByteString
import java.io.File
import java.io.InputStream
import java.nio.ByteBuffer

/** What the viewer draws from: a file on the disk, or one kept in Locker, which is only ever in memory. */
internal sealed interface PreviewSource {
    fun stream(): InputStream

    /** `null` where this phone cannot read a PDF from there. */
    fun descriptor(): ParcelFileDescriptor?

    class OnDisk(val file: File) : PreviewSource {
        override fun stream(): InputStream = file.inputStream()
        override fun descriptor(): ParcelFileDescriptor =
            ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    class Sealed(context: Context, data: ByteString) : PreviewSource {
        private val bytes = data.asByteBuffer()
        private val storage = context.getSystemService(StorageManager::class.java)

        override fun stream(): InputStream = BufferStream(bytes.duplicate())

        override fun descriptor(): ParcelFileDescriptor? =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) lend(storage, bytes) else null

        override fun toString(): String = "Sealed"
    }
}

/** [bytes] as a descriptor that reads them from this process: nothing is written anywhere. */
@RequiresApi(Build.VERSION_CODES.O)
private fun lend(storage: StorageManager, bytes: ByteBuffer): ParcelFileDescriptor {
    val reader = HandlerThread("sealed-file").apply { start() }
    val lender = object : ProxyFileDescriptorCallback() {
        override fun onGetSize(): Long = bytes.limit().toLong()
        override fun onRead(offset: Long, size: Int, data: ByteArray): Int = bytes.readAt(offset, size, data)
        override fun onRelease() {
            reader.quitSafely()
        }
    }
    return try {
        storage.openProxyFileDescriptor(ParcelFileDescriptor.MODE_READ_ONLY, lender, Handler(reader.looper))
    } catch (failure: java.io.IOException) {
        reader.quitSafely()
        throw failure
    }
}

internal fun ByteBuffer.readAt(offset: Long, size: Int, into: ByteArray): Int {
    if (offset < 0 || offset >= limit()) return 0
    val from = duplicate().apply { position(offset.toInt()) }
    val count = minOf(size, from.remaining(), into.size)
    from.get(into, 0, count)
    return count
}

private class BufferStream(private val from: ByteBuffer) : InputStream() {
    override fun read(): Int = if (from.hasRemaining()) from.get().toInt() and 0xFF else -1

    override fun read(into: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (!from.hasRemaining()) return -1
        val count = minOf(length, from.remaining())
        from.get(into, offset, count)
        return count
    }

    override fun available(): Int = from.remaining()
}

internal fun imageBounds(source: PreviewSource): Pair<Int, Int>? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    source.stream().use { BitmapFactory.decodeStream(it, null, bounds) }
    return if (bounds.outWidth > 0 && bounds.outHeight > 0) bounds.outWidth to bounds.outHeight else null
}

/** The picture the way up it was taken. */
internal fun uprightPicture(source: PreviewSource, sample: Int): Bitmap? {
    val options = BitmapFactory.Options().apply { inSampleSize = sample }
    val drawn = source.stream().use { BitmapFactory.decodeStream(it, null, options) } ?: return null
    val turn = runCatching {
        source.stream().use {
            ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
        }
    }.getOrDefault(ExifInterface.ORIENTATION_NORMAL)
    if (turn == ExifInterface.ORIENTATION_NORMAL || turn == ExifInterface.ORIENTATION_UNDEFINED) return drawn
    return Bitmap.createBitmap(drawn, 0, 0, drawn.width, drawn.height, matrixForExifOrientation(turn), true)
}
