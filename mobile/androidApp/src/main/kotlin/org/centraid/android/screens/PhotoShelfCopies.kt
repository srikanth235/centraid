package org.centraid.android.screens

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.media.ExifInterface
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.media.MediaMuxer
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import centraid.core.v1.EffectResult
import centraid.core.v1.ExportOriginals
import centraid.core.v1.OriginalsExported
import centraid.core.v1.ShellShareItem
import org.centraid.android.backup.LibraryRefs
import org.centraid.android.kit.EffectReason
import org.centraid.android.kit.writeFailureReason
import org.centraid.android.session.Stage
import org.centraid.core.CentraidCore
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal fun mediaPermissions(): Array<String> = when {
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> arrayOf(
        Manifest.permission.READ_MEDIA_IMAGES,
        Manifest.permission.READ_MEDIA_VIDEO,
        Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED,
    )
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> arrayOf(
        Manifest.permission.READ_MEDIA_IMAGES,
        Manifest.permission.READ_MEDIA_VIDEO,
    )
    else -> arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
}

/** One original the phone library holds, streamed to the core for the archive of everything. */
internal suspend fun performExportOriginals(
    context: Context,
    core: CentraidCore,
    export: ExportOriginals,
): EffectResult {
    if (export.export_job_id.isBlank() || export.export_photo_id.isBlank() ||
        Stage.raw(export.export_content_hash).size != 32 || export.export_byte_size < 0L
    ) {
        return archiveResult(OriginalsExported.ArchiveDisposition.ARCHIVE_DISPOSITION_UNREADABLE)
    }
    val row = LibraryRefs.row(export.export_os_ref)
        ?: return archiveResult(OriginalsExported.ArchiveDisposition.ARCHIVE_DISPOSITION_UNAVAILABLE)
    val uri = libraryUri(context, row)
    val stream = try {
        withContext(Dispatchers.IO) { context.contentResolver.openInputStream(uri) }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: SecurityException) {
        null
    } catch (_: Exception) {
        return archiveResult(OriginalsExported.ArchiveDisposition.ARCHIVE_DISPOSITION_UNREADABLE)
    } ?: return archiveResult(OriginalsExported.ArchiveDisposition.ARCHIVE_DISPOSITION_UNAVAILABLE)

    val outcome = stream.use { input ->
        Stage.stage(
            core = core,
            mediaType = export.export_media_type.ifEmpty { "application/octet-stream" },
            byteSize = export.export_byte_size,
            archiveJobId = export.export_job_id,
            archivePhotoId = export.export_photo_id,
            archiveHash = export.export_content_hash,
            read = Stage.slices(input),
        )
    }
    return when (outcome) {
        is Stage.Outcome.Staged -> archiveResult(
            OriginalsExported.ArchiveDisposition.ARCHIVE_DISPOSITION_STAGED,
            stageId = outcome.handle.export_stage_id,
        )
        is Stage.Outcome.Refused ->
            archiveResult(OriginalsExported.ArchiveDisposition.ARCHIVE_DISPOSITION_UNREADABLE)
    }
}

/** Android 10 and up hand over an original without its place unless the reader asks for it as it is. */
private fun libraryUri(context: Context, row: LibraryRefs.Row): Uri {
    val base = if (row.video) {
        MediaStore.Video.Media.getContentUri(row.volume)
    } else {
        MediaStore.Images.Media.getContentUri(row.volume)
    }
    val uri = ContentUris.withAppendedId(base, row.id)
    val whole = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
        context.checkSelfPermission(Manifest.permission.ACCESS_MEDIA_LOCATION) == PackageManager.PERMISSION_GRANTED
    return if (whole) MediaStore.setRequireOriginal(uri) else uri
}

private fun archiveResult(
    disposition: OriginalsExported.ArchiveDisposition,
    stageId: String = "",
): EffectResult = EffectResult(
    originals_exported = OriginalsExported(archive_disposition = disposition, archive_stage_id = stageId),
)

/** Why a share did not get its copy: an [EffectReason], which the core words. */
internal class ShareCopyFailed(val reason: String) : Exception(reason)

/**
 * One item of a share as a file under its own name in [folder], which the caller keeps for the receiver.
 *
 * THE LOCATION IS TAKEN OUT OF THE BYTES, OR NOTHING IS SENT (#816): a photo loses its location metadata
 * and a video is written anew without its place. A file that holds none goes as it is, and one that still
 * holds it after that is refused.
 */
internal fun shareCopy(
    context: Context,
    item: ShellShareItem,
    folder: File,
    copyLibrary: (String, File) -> Boolean = { ref, target -> copyLibraryOriginal(context, ref, target) },
): File {
    val target = File(folder, File(item.name.ifBlank { File(item.path).name }).name)
    try {
        if (!folder.isDirectory && !folder.mkdirs()) throw ShareCopyFailed(EffectReason.UNWRITABLE)
        val copied = if (item.os_ref.isNotEmpty()) {
            copyLibrary(item.os_ref, target)
        } else {
            File(item.path).isFile && File(item.path).copyTo(target, overwrite = true).isFile
        }
        if (!copied) throw ShareCopyFailed(EffectReason.UNREADABLE)
    } catch (failed: IOException) {
        throw ShareCopyFailed(failed.writeFailureReason(EffectReason.UNREADABLE))
    }
    if (item.strip_location) withoutLocation(target, item.media_type)
    return target
}

private fun withoutLocation(file: File, mediaType: String) {
    val video = mediaType.startsWith("video/")
    val holds = if (video) ::videoHasLocation else ::photoHasLocation
    try {
        if (!holds(file)) return
        if (video) rewriteVideoWithoutLocation(file) else dropPhotoLocation(file)
        if (holds(file)) throw ShareCopyFailed(EffectReason.LOCATION)
    } catch (failed: ShareCopyFailed) {
        throw failed
    } catch (failed: Exception) {
        throw ShareCopyFailed(failed.writeFailureReason(EffectReason.LOCATION))
    }
}

internal fun photoHasLocation(file: File): Boolean {
    val about = ExifInterface(file.absolutePath)
    if (GPS_TAGS.any { about.getAttribute(it) != null }) return true
    return jpegHasLocationPacket(file) ?: packetHasLocation(file, about)
}

private val PLACE_TAGS = arrayOf(
    ":City", ":State", ":ProvinceState", ":Country", ":CountryCode", ":CountryName", ":WorldRegion",
    ":Sublocation", ":SubLocation", ":Location", ":LocationCreated", ":LocationShown", ":LocationId",
    ":LocationName", ":ContentLocationCode", ":ContentLocationName",
)

private val XMP_PLACE = Regex("""(?:${PLACE_TAGS.joinToString("|")})(?=[\s=/>])""")

private fun String.hasPlace() = (contains("GPS") && GPS_TAGS.any { contains(it) }) || XMP_PLACE.containsMatchIn(this)

/** ExifInterface can miss or retain separate XMP and Photoshop IPTC packets. Null for other formats. */
private fun jpegHasLocationPacket(file: File, clean: DataOutputStream? = null): Boolean? {
    DataInputStream(file.inputStream().buffered()).use { input ->
        if (input.readUnsignedShort() != 0xffd8) return null
        clean?.writeShort(0xffd8)
        var found = false
        while (true) {
            if (input.readUnsignedByte() != 0xff) throw ShareCopyFailed(EffectReason.LOCATION)
            var marker = input.readUnsignedByte()
            while (marker == 0xff) marker = input.readUnsignedByte()
            if (marker == 0xda || marker == 0xd9) {
                if (clean != null) {
                    clean.writeShort(0xff00 or marker)
                    input.copyTo(clean)
                }
                return found
            }
            val size = input.readUnsignedShort()
            if (size < 2) throw ShareCopyFailed(EffectReason.LOCATION)
            val payload = ByteArray(size - 2)
            input.readFully(payload)
            val located = when (marker) {
                0xe1 -> {
                    val packet = payload.toString(Charsets.ISO_8859_1)
                    val place = packet.hasPlace()
                    if (place && clean != null && !packet.startsWith("http://ns.adobe.com/")) {
                        throw ShareCopyFailed(EffectReason.LOCATION)
                    }
                    place
                }
                0xed -> IPTC_PLACE.containsMatchIn(payload.toString(Charsets.ISO_8859_1))
                else -> false
            }
            if (located) {
                if (clean == null) return true
                found = true
            } else if (clean != null) {
                clean.writeShort(0xff00 or marker)
                clean.writeShort(size)
                clean.write(payload)
            }
        }
    }
}

// IPTC IIM record 2 datasets 26, 27, 90, 92, 95, 100 and 101.
private val IPTC_PLACE = Regex("""\x1c\x02[\x1a\x1b\x5a\x5c\x5f\x64\x65]""")

private fun packetHasLocation(file: File, about: ExifInterface): Boolean {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        val packet = about.getAttributeBytes(ExifInterface.TAG_XMP)?.toString(Charsets.UTF_8)
        return packet?.hasPlace() == true
    }
    file.inputStream().use { input ->
        val overlap = maxOf(GPS_TAGS.maxOf { it.length }, PLACE_TAGS.maxOf { it.length })
        val bytes = ByteArray(DEFAULT_BUFFER_SIZE + overlap)
        var kept = 0
        while (true) {
            val read = input.read(bytes, kept, DEFAULT_BUFFER_SIZE)
            if (read < 0) return false
            val size = read + kept
            val text = String(bytes, 0, size, Charsets.ISO_8859_1)
            if (text.hasPlace()) return true
            kept = minOf(size, overlap)
            bytes.copyInto(bytes, 0, size - kept, size)
        }
    }
}

private fun dropPhotoLocation(file: File) {
    if (jpegHasLocationPacket(file) == true) {
        val clean = File.createTempFile("clean-", ".jpg", file.parentFile)
        try {
            val removed = DataOutputStream(clean.outputStream().buffered()).use { jpegHasLocationPacket(file, it) }
            if (removed != true || !clean.renameTo(file)) throw ShareCopyFailed(EffectReason.LOCATION)
        } finally {
            clean.delete()
        }
    }
    val about = ExifInterface(file.absolutePath)
    val packet = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && packetHasLocation(file, about)
    if (!packet && GPS_TAGS.none { about.getAttribute(it) != null }) return
    for (tag in GPS_TAGS) about.setAttribute(tag, null)
    if (packet) about.setAttribute(ExifInterface.TAG_XMP, null)
    about.saveAttributes()
}

internal fun videoHasLocation(file: File): Boolean {
    val about = MediaMetadataRetriever()
    return try {
        about.setDataSource(file.absolutePath)
        about.extractMetadata(MediaMetadataRetriever.METADATA_KEY_LOCATION) != null
    } finally {
        about.release()
    }
}

/** Every sound and picture sample as it is, in a new file that is told nothing but the turn of the picture. */
private fun rewriteVideoWithoutLocation(file: File) {
    val clean = File(file.parentFile, "clean-${file.name}")
    val source = MediaExtractor()
    try {
        source.setDataSource(file.absolutePath)
        val writer = MediaMuxer(clean.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        try {
            val tracks = HashMap<Int, Int>()
            var largest = VIDEO_SAMPLE_BYTES
            for (index in 0 until source.trackCount) {
                val format = source.getTrackFormat(index)
                val mime = format.getString(MediaFormat.KEY_MIME).orEmpty()
                if (!mime.startsWith("video/") && !mime.startsWith("audio/")) continue
                if (format.containsKey(MediaFormat.KEY_ROTATION)) {
                    writer.setOrientationHint(format.getInteger(MediaFormat.KEY_ROTATION))
                }
                if (format.containsKey(MediaFormat.KEY_MAX_INPUT_SIZE)) {
                    largest = maxOf(largest, format.getInteger(MediaFormat.KEY_MAX_INPUT_SIZE))
                }
                tracks[index] = writer.addTrack(format)
                source.selectTrack(index)
            }
            writer.start()
            val sample = ByteBuffer.allocate(largest)
            val about = MediaCodec.BufferInfo()
            while (true) {
                val size = source.readSampleData(sample, 0)
                if (size < 0) break
                val key = source.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0
                about.set(0, size, source.sampleTime, if (key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
                writer.writeSampleData(tracks.getValue(source.sampleTrackIndex), sample, about)
                source.advance()
            }
            writer.stop()
        } finally {
            writer.release()
        }
        if (!clean.renameTo(file)) throw IOException("the clean copy could not take the file's place")
    } finally {
        source.release()
        clean.delete()
    }
}

private fun copyLibraryOriginal(context: Context, ref: String, target: File): Boolean {
    val row = LibraryRefs.row(ref) ?: return false
    return try {
        context.contentResolver.openInputStream(libraryUri(context, row))?.use { input ->
            target.outputStream().use { output -> input.copyTo(output, 64 * 1024) }
        } != null
    } catch (_: SecurityException) {
        false
    }
}

private const val VIDEO_SAMPLE_BYTES = 4 * 1024 * 1024

private val GPS_TAGS = arrayOf(
    ExifInterface.TAG_GPS_ALTITUDE,
    ExifInterface.TAG_GPS_ALTITUDE_REF,
    ExifInterface.TAG_GPS_AREA_INFORMATION,
    ExifInterface.TAG_GPS_DATESTAMP,
    ExifInterface.TAG_GPS_DEST_BEARING,
    ExifInterface.TAG_GPS_DEST_BEARING_REF,
    ExifInterface.TAG_GPS_DEST_DISTANCE,
    ExifInterface.TAG_GPS_DEST_DISTANCE_REF,
    ExifInterface.TAG_GPS_DEST_LATITUDE,
    ExifInterface.TAG_GPS_DEST_LATITUDE_REF,
    ExifInterface.TAG_GPS_DEST_LONGITUDE,
    ExifInterface.TAG_GPS_DEST_LONGITUDE_REF,
    ExifInterface.TAG_GPS_DIFFERENTIAL,
    ExifInterface.TAG_GPS_DOP,
    ExifInterface.TAG_GPS_IMG_DIRECTION,
    ExifInterface.TAG_GPS_IMG_DIRECTION_REF,
    ExifInterface.TAG_GPS_LATITUDE,
    ExifInterface.TAG_GPS_LATITUDE_REF,
    ExifInterface.TAG_GPS_LONGITUDE,
    ExifInterface.TAG_GPS_LONGITUDE_REF,
    ExifInterface.TAG_GPS_MAP_DATUM,
    ExifInterface.TAG_GPS_MEASURE_MODE,
    ExifInterface.TAG_GPS_PROCESSING_METHOD,
    ExifInterface.TAG_GPS_SATELLITES,
    ExifInterface.TAG_GPS_SPEED,
    ExifInterface.TAG_GPS_SPEED_REF,
    ExifInterface.TAG_GPS_STATUS,
    ExifInterface.TAG_GPS_TIMESTAMP,
    ExifInterface.TAG_GPS_TRACK,
    ExifInterface.TAG_GPS_TRACK_REF,
    ExifInterface.TAG_GPS_VERSION_ID,
)
