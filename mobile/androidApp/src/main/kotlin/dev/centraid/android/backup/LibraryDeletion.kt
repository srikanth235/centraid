package dev.centraid.android.backup

internal object LibraryRefs {
    const val IMAGE: String = "image:"
    const val VIDEO: String = "video:"

    data class Row(val video: Boolean, val id: Long, val volume: String = "external")

    fun of(video: Boolean, id: Long, volume: String = "external"): String =
        (if (video) VIDEO else IMAGE) + if (volume == "external") "$id" else "$volume:$id"

    fun row(ref: String): Row? {
        val typed = ref.startsWith(VIDEO) || ref.startsWith(IMAGE)
        val body = ref.removePrefix(VIDEO).removePrefix(IMAGE)
        val pieces = body.split(':')
        val volume = if (pieces.size == 2) pieces[0] else "external"
        if (pieces.size !in 1..2 || !volume.all { it.isLetterOrDigit() || it == '_' || it == '-' }) return null
        val id = pieces.last().toLongOrNull()?.takeIf { it >= 0 } ?: return null
        if (!typed && pieces.size != 1) return null
        return Row(video = ref.startsWith(VIDEO), id = id, volume = volume)
    }

}

internal object LibraryDeletion {
    data class Observation(val hash: String, val size: Long)

    sealed interface VerifiedDelete<out T> {
        data class Deleted<T>(val items: List<T>) : VerifiedDelete<T>
        data object Changed : VerifiedDelete<Nothing>
        data object Cancelled : VerifiedDelete<Nothing>
        data object Failed : VerifiedDelete<Nothing>
    }

    fun target(mediaType: String, osRef: String): LibraryRefs.Row? {
        val video = mediaType.startsWith("video/")
        if (osRef.startsWith(LibraryRefs.VIDEO) && !video) return null
        if (osRef.startsWith(LibraryRefs.IMAGE) && video) return null
        val row = LibraryRefs.row(osRef) ?: return null
        return row.copy(video = video)
    }

    fun unchanged(stored: Long?, backedUp: Long): Boolean = stored == backedUp

    fun unchanged(expectedHash: String, expectedSize: Long, actualHash: String, actualSize: Long): Boolean =
        expectedHash.length == 64 && expectedHash == actualHash && expectedSize > 0 && expectedSize == actualSize

    suspend fun <T> deleteVerified(
        items: List<T>,
        expected: (T) -> Observation,
        observe: suspend (T) -> Observation?,
        confirm: suspend () -> Boolean,
        stillThere: suspend (T) -> Boolean?,
    ): VerifiedDelete<T> {
        for (item in items) {
            val expectedItem = expected(item)
            val observed = observe(item) ?: return VerifiedDelete.Failed
            if (!unchanged(expectedItem.hash, expectedItem.size, observed.hash, observed.size)) {
                return VerifiedDelete.Changed
            }
        }
        if (!confirm()) return VerifiedDelete.Cancelled
        val absent = mutableListOf<T>()
        for (item in items) {
            when (stillThere(item)) {
                true -> Unit
                false -> absent += item
                null -> return VerifiedDelete.Failed
            }
        }
        return VerifiedDelete.Deleted(absent)
    }

    fun <T> deletedHashes(asked: List<T>, hash: (T) -> String, stillThere: (T) -> Boolean): List<String> =
        asked.filter { !stillThere(it) }.map(hash)
}
