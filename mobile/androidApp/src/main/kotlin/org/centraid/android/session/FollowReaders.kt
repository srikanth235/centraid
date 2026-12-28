package org.centraid.android.session

import android.content.ContentUris
import android.content.Context
import android.database.Cursor
import android.content.Intent
import android.media.ExifInterface
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.provider.ContactsContract
import android.provider.CalendarContract
import org.centraid.android.kit.PhoneOrigins
import org.centraid.android.kit.effectAttempt
import org.centraid.design.KitWords
import centraid.core.v1.ShellCalendarKnown
import centraid.core.v1.ShellStoreRead
import centraid.core.v1.ShellFolderCursor
import centraid.core.v1.ShellFolderReadPhase
import centraid.core.v1.DeviceDelete
import centraid.core.v1.DeviceGet
import centraid.core.v1.DevicePut
import centraid.core.v1.DeviceRequest
import centraid.core.v1.Envelope
import centraid.core.v1.Request
import java.security.MessageDigest
import java.io.ByteArrayInputStream
import java.time.Instant
import java.time.Duration
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cbrt
import kotlin.math.hypot
import kotlin.math.pow
import org.centraid.core.CentraidCore
import java.io.File
import java.io.FileOutputStream
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import okio.ByteString.Companion.toByteString
import org.json.JSONArray
import org.json.JSONObject

internal object FollowReaders {
    private val folderWalkCache = BoundedWalkCache<String, FolderWalk>(
        maxEntries = 8,
        maxWeightBytes = 32L * 1024L * 1024L,
        weightOf = { it.estimatedBytes },
    )
    internal val contactMimeTypes: List<String> = listOf(
        ContactsContract.CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Nickname.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Phone.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Email.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.StructuredPostal.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Website.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Event.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Note.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Im.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.Relation.CONTENT_ITEM_TYPE,
        ContactsContract.CommonDataKinds.GroupMembership.CONTENT_ITEM_TYPE,
    )

    suspend fun files(
        context: Context,
        core: CentraidCore,
        read: ShellStoreRead,
        refs: List<String>,
        previousRef: String? = null,
    ): String = withContext(Dispatchers.IO) {
        require(read.folder_cursors.size <= 1) { "Core must select one current-vault folder cursor per read" }
        require(read.ask_permission || refs.isEmpty() || read.folder_cursors.isNotEmpty()) {
            "Core did not select a current-vault folder cursor"
        }
        // While asking, `refs` is the folder just picked: it is read beside the one core selected.
        val added = if (read.ask_permission) {
            refs.filterNot { picked -> read.folder_cursors.any { it.ref == picked } }
        } else emptyList()
        require(previousRef == null || added.size == 1) { "A prior folder identity requires one newly picked folder" }
        val cursors = read.folder_cursors + added.map { ShellFolderCursor(ref = it) }
        val snapshots = JSONArray()
        val trees = mutableSetOf<Uri>()
        for (cursor in cursors) {
            val ref = cursor.ref
            require(read.ask_permission || ref in refs) { "Core selected a folder outside this vault's active refs" }
            val tree = FollowFolderGrants.resolve(core, ref) ?: error("the folder grant is unavailable")
            trees += tree
            require(context.contentResolver.persistedUriPermissions.any { it.uri == tree && it.isReadPermission }) {
                "the folder is no longer shared"
            }
            snapshots.put(fileSnapshot(context, core, tree, cursor, previousRef?.takeIf { ref in added }))
        }
        // A cached walk can finish after a grant is withdrawn, without opening another file.
        if (trees.isNotEmpty()) {
            val held = context.contentResolver.persistedUriPermissions.filter { it.isReadPermission }.map { it.uri }
            require(held.containsAll(trees)) { "a folder was disconnected during the read" }
        }
        JSONObject().put("snapshots", snapshots).toString()
    }

    private suspend fun fileSnapshot(
        context: Context,
        core: CentraidCore,
        tree: Uri,
        request: ShellFolderCursor,
        previousRef: String?,
    ): JSONObject {
        val walkKey = listOf(request.ref, tree.toString(), request.walk_id.ifEmpty { "initial" }).joinToString("\u0000")
        val walk = try {
            currentCoroutineContext().ensureActive()
            folderWalkCache.getOrLoad(walkKey) { walkFolder(context, tree) }.also {
                currentCoroutineContext().ensureActive()
            }
        } catch (failure: Exception) {
            folderWalkCache.remove(walkKey)
            throw failure
        }
        val savedCursor = FileFollowPaging.resume(walk, request.cursor)
        if (!walk.complete) {
            folderWalkCache.remove(walkKey)
            return fileSnapshotEnvelope(
                request, walk, JSONArray(), request.cursor, hasMore = false, walkComplete = false, previousRef = previousRef,
            )
        }

        return when (request.phase) {
            ShellFolderReadPhase.SHELL_FOLDER_READ_PHASE_PROVE_GONE -> {
                val gone = JSONArray()
                FileFollowPaging.gonePage(request.known_external_ids, walk.externalIds, walk.complete).forEach(gone::put)
                fileSnapshotEnvelope(
                    request,
                    walk,
                    JSONArray(),
                    request.cursor,
                    hasMore = false,
                    walkComplete = true,
                    gone = gone,
                )
            }
            else -> {
                val page = importFilePage(context, core, tree, walk, savedCursor)
                if (!page.hasMore || !page.walkComplete) folderWalkCache.remove(walkKey)
                val verified = if (!page.hasMore && page.walkComplete) walkFolder(context, tree) else null
                fileSnapshotEnvelope(
                    request, walk, page.records, page.cursor, page.hasMore, page.walkComplete,
                    verified = verified, previousRef = previousRef,
                )
            }
        }
    }

    private data class FileImportPage(
        val records: JSONArray,
        val cursor: String,
        val hasMore: Boolean,
        val walkComplete: Boolean,
    )

    private suspend fun importFilePage(
        context: Context,
        core: CentraidCore,
        tree: Uri,
        walk: FolderWalk,
        current: FileImportCursor,
    ): FileImportPage {
        val rowsById = walk.files.associateBy(FolderEntry::externalId)
        val retryingDeferred = current.retryDeferred
        val candidates = if (retryingDeferred) {
            current.deferred.mapNotNull(rowsById::get)
        } else {
            walk.files.filter { it.externalId > current.after }
        }
        // A page can run out of bytes partway through a retry. Keep every unvisited file owed.
        val remainingDeferred = current.deferred.toMutableList()
        val records = JSONArray()
        var cursorAfter = current.after
        var spentBytes = 0L
        var stagedCount = 0
        var blockedByCursorBudget = false
        for (entry in candidates) {
            if (stagedCount >= MAX_FOLLOW_FILES_PER_PAGE) {
                break
            }
            val available = MAX_FOLLOW_FILE_PAGE_BYTES - spentBytes
            if (available <= 0L) {
                break
            }
            if (entry.size > available) {
                if (!rememberDeferred(remainingDeferred, entry.externalId)) {
                    blockedByCursorBudget = true
                    break
                }
                if (!retryingDeferred) cursorAfter = entry.externalId
                continue
            }

            val uri = DocumentsContract.buildDocumentUriUsingTree(tree, entry.documentId)
            var sniffedMediaType = entry.mediaType
            var fileCreatedAt: String? = null
            val staged = try {
                val stream = context.contentResolver.openInputStream(uri) ?: throw IllegalStateException("folder file could not be read")
                stream.use { input ->
                    val prefixLimit = minOf(4096L, available).toInt()
                    val prefix = readLeadingBytes(input, prefixLimit)
                    sniffedMediaType = sniffMimeType(prefix, entry.mediaType, entry.name)
                    fileCreatedAt = resolveFileCreatedAt(prefix, sniffedMediaType)
                    var prefixOffset = 0
                    var consumed = prefix.size.toLong()
                    Stage.stage(core, sniffedMediaType, entry.size, read = { max ->
                        if (prefixOffset < prefix.size) {
                            val end = minOf(prefixOffset + max, prefix.size)
                            prefix.copyOfRange(prefixOffset, end).also { prefixOffset = end }
                        } else {
                            if (consumed >= available) {
                                if (input.read() < 0) return@stage ByteArray(0)
                                throw FilePageBudgetExceeded()
                            }
                            val count = minOf(max.toLong(), available - consumed).toInt().coerceAtLeast(1)
                            val bytes = ByteArray(count)
                            val readCount = input.read(bytes)
                            if (readCount < 0) ByteArray(0) else bytes.copyOf(readCount).also { consumed += readCount }
                        }
                    }) to consumed
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                null
            }
            val handle = staged?.first?.let { (it as? Stage.Outcome.Staged)?.handle }
            if (handle == null) {
                if (!rememberDeferred(remainingDeferred, entry.externalId)) {
                    blockedByCursorBudget = true
                    break
                }
                if (!retryingDeferred) cursorAfter = entry.externalId
                continue
            }
            val actualBytes = handle.byte_size
            if (actualBytes > available) {
                if (!rememberDeferred(remainingDeferred, entry.externalId)) {
                    blockedByCursorBudget = true
                    break
                }
                if (!retryingDeferred) cursorAfter = entry.externalId
                continue
            }
            val fields = JSONObject()
                .put("title", entry.name)
                .put("blob", handle.content_hash)
                .put("media_type", sniffedMediaType)
                .put("stat", "${entry.size}:${entry.lastModified}")
                .put("folder_path", entry.folderPath)
            fileCreatedAt?.let { fields.put("file_created_at", it) }
            records.put(JSONObject()
                .put("external_id", entry.externalId)
                .put("size", actualBytes)
                .put("fields", fields))
            spentBytes += actualBytes
            stagedCount++
            if (retryingDeferred) remainingDeferred.remove(entry.externalId) else cursorAfter = entry.externalId
        }

        val hasUnvisited = walk.files.any { it.externalId > cursorAfter }
        val deferredComplete = remainingDeferred.isEmpty() && !blockedByCursorBudget
        val advanced = cursorAfter > current.after || remainingDeferred.size < current.deferred.size
        val hasMore = hasUnvisited && advanced
        val next = FileImportCursor(
            fingerprint = walk.fingerprint,
            after = cursorAfter,
            deferred = remainingDeferred,
            retryDeferred = !hasMore && !deferredComplete,
        )
        val encoded = FileFollowPaging.checkpoint(walk, next)
        return FileImportPage(
            records = records,
            cursor = encoded,
            hasMore = hasMore,
            walkComplete = deferredComplete,
        )
    }

    private fun rememberDeferred(deferred: MutableList<String>, id: String): Boolean {
        if (id in deferred) return true
        if (deferred.size >= FileFollowPaging.MAX_DEFERRED_IDS) return false
        deferred += id
        return true
    }

    internal fun fileSnapshotEnvelope(
        request: ShellFolderCursor,
        walk: FolderWalk,
        records: JSONArray,
        cursor: String,
        hasMore: Boolean,
        walkComplete: Boolean,
        gone: JSONArray = JSONArray(),
        verified: FolderWalk? = null,
        previousRef: String? = null,
    ): JSONObject {
        val stable = verified == null || (verified.complete && verified.fingerprint == walk.fingerprint)
        val complete = walk.complete && walkComplete && stable
        val proof = request.phase == ShellFolderReadPhase.SHELL_FOLDER_READ_PHASE_PROVE_GONE
        val origin = JSONObject().put("ref", request.ref).put("label", walk.label)
            .put("cursor", if (stable) cursor else "")
        val snapshot = JSONObject()
            .put("origin", origin)
            .put("records", records)
            .put("complete", !proof && !hasMore && complete && verified != null)
        // A newly picked folder has no Core-owned walk yet, even alongside a known folder.
        if (request.phase == ShellFolderReadPhase.SHELL_FOLDER_READ_PHASE_UNSPECIFIED) {
            if (previousRef != null) origin.put("previous_ref", previousRef)
            if (hasMore && stable && cursor.isNotEmpty() && cursor != request.cursor) snapshot.put("has_more", true)
            return snapshot
        }
        return snapshot
            .put("has_more", hasMore)
            .put("walk_complete", complete)
            .put("walk_fingerprint", verified?.fingerprint ?: walk.fingerprint)
            .put("walk_id", request.walk_id)
            .put("gone", gone)
    }

    private fun walkFolder(context: Context, tree: Uri): FolderWalk {
        val resolver = context.contentResolver
        val rootId = DocumentsContract.getTreeDocumentId(tree)
        val rootUri = DocumentsContract.buildDocumentUriUsingTree(tree, rootId)
        val label = resolver.query(rootUri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            .requireStoreRead().use { cursor -> if (cursor.moveToFirst()) cursor.getString(0).orEmpty() else KitWords.FOLDER_FALLBACK }
        val columns = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
            DocumentsContract.Document.COLUMN_SIZE,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
        )
        return FileFollowPaging.walkMetadata(label, rootId) { documentId, consume ->
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, documentId)
            resolver.query(children, columns, null, null, null).requireStoreRead().use { cursor ->
                while (cursor.moveToNext()) {
                    val child = FolderDocument(
                        documentId = cursor.getString(0) ?: error("folder child had no id"),
                        name = cursor.getString(1).orEmpty(),
                        mediaType = cursor.getString(2).orEmpty().ifBlank { "application/octet-stream" },
                        size = if (cursor.isNull(3)) 0L else cursor.getLong(3).coerceAtLeast(0L),
                        lastModified = if (cursor.isNull(4)) 0L else cursor.getLong(4).coerceAtLeast(0L),
                    )
                    if (!consume(child)) break
                }
            }
        }
    }

    private class FilePageBudgetExceeded : IllegalStateException("files page exceeded its byte budget")

    suspend fun contacts(context: Context, core: CentraidCore? = null): String {
        val prefs = context.getSharedPreferences(HeldContactPhotos.FILE, Context.MODE_PRIVATE)
        val photos = HeldContactPhotos(prefs.all.mapNotNull { (k, v) -> (v as? String)?.let { k to it } }.toMap())
        val snapshot = contacts(
            context,
            query = { uri, projection, selection, args, sort ->
                context.contentResolver.query(uri, projection, selection, args, sort)
            },
            stageAvatar = { contactId, photoUri ->
                if (core == null) null else stageContactAvatar(context, core, contactId, photoUri, photos)
            },
        )
        if (core != null) {
            val editor = prefs.edit().clear()
            photos.seen.forEach { (key, held) -> editor.putString(key, held) }
            editor.apply()
        }
        return snapshot
    }

    internal fun contacts(context: Context, query: PhoneStoreQuery): String =
        buildContactsSnapshot(context, query).snapshot.toString()

    internal suspend fun contacts(
        context: Context,
        query: PhoneStoreQuery,
        stageAvatar: suspend (contactId: Long, photoUri: String?) -> Pair<String, Long>?,
    ): String {
        val built = buildContactsSnapshot(context, query)
        for ((contactId, photoRef) in built.photoRefs) {
            val fields = built.byId[contactId]?.getJSONObject("fields") ?: continue
            val staged = stageAvatar(contactId, photoRef)
            if (staged != null) {
                fields.put("avatar", staged.first)
                built.byId.getValue(contactId).put("size", staged.second)
            } else {
                fields.remove("avatar")
            }
        }
        return built.snapshot.toString()
    }

    private data class ContactsBuild(
        val snapshot: JSONObject,
        val byId: Map<Long, JSONObject>,
        val photoRefs: List<Pair<Long, String?>>,
    )

    private fun buildContactsSnapshot(context: Context, query: PhoneStoreQuery): ContactsBuild {
        val contacts = linkedMapOf<Long, JSONObject>()
        val data = linkedMapOf<Long, MutableList<ContactData>>()
        val photoRefs = mutableListOf<Pair<Long, String?>>()
        readQuery(query,
            ContactsContract.Contacts.CONTENT_URI,
            arrayOf(
                ContactsContract.Contacts._ID,
                ContactsContract.Contacts.LOOKUP_KEY,
                ContactsContract.Contacts.DISPLAY_NAME,
                ContactsContract.Contacts.DISPLAY_NAME_ALTERNATIVE,
                ContactsContract.Contacts.PHONETIC_NAME,
                ContactsContract.Contacts.STARRED,
                ContactsContract.Contacts.PHOTO_URI,
                ContactsContract.Contacts.PHOTO_ID,
            ),
            null,
            null,
            null,
        ).use { cursor ->
            while (cursor.moveToNext()) {
                val id = cursor.getLong(0)
                val title = cursor.string(2).orEmpty()
                val starred = !cursor.isNull(5) && cursor.getInt(5) != 0
                val photoUri = cursor.string(6)?.trim()?.takeIf { it.isNotEmpty() }
                val hasPhotoId = !cursor.isNull(7) && cursor.getLong(7) > 0L
                val fields = JSONObject()
                    .put("title", title.ifBlank { cursor.string(3).orEmpty() })
                    .put("sort_name", cursor.string(3).jsonValue())
                    .put("prefix", JSONObject.NULL)
                    .put("given", JSONObject.NULL)
                    .put("middle", JSONObject.NULL)
                    .put("family", JSONObject.NULL)
                    .put("suffix", JSONObject.NULL)
                    .put("phonetic", cursor.string(4).jsonValue())
                    .put("nickname", JSONObject.NULL)
                    .put("role", JSONObject.NULL)
                    .put("department", JSONObject.NULL)
                    .put("org", JSONObject.NULL)
                    .put("notes", JSONObject.NULL)
                    .put("avatar", JSONObject.NULL)
                    .put("starred", starred)
                    .put("points", JSONArray())
                    .put("dates", JSONArray())
                    .put("orgs", JSONArray())
                    .put("lists", JSONArray())
                    .put("relationships", JSONArray())
                contacts[id] = JSONObject()
                    .put("external_id", PhoneOrigins.contactId(cursor.string(1), id))
                    .put("fields", fields)
                data[id] = mutableListOf()
                if (photoUri != null || hasPhotoId) {
                    photoRefs += id to photoUri
                }
            }
        }
        val groupTitles = linkedMapOf<Long, String>()
        if (contacts.isNotEmpty()) {
            runCatching {
                readQuery(
                    query,
                    ContactsContract.Groups.CONTENT_URI,
                    arrayOf(ContactsContract.Groups._ID, ContactsContract.Groups.TITLE),
                    "${ContactsContract.Groups.DELETED} = 0",
                    null,
                    null,
                ).use { groups ->
                    while (groups.moveToNext()) {
                        val groupId = groups.getLong(0)
                        val groupTitle = groups.string(1)?.trim().orEmpty()
                        if (groupTitle.isNotEmpty()) {
                            groupTitles[groupId] = groupTitle
                        }
                    }
                }
            }
            readQuery(query,
                ContactsContract.Data.CONTENT_URI,
                arrayOf(
                    ContactsContract.Data.CONTACT_ID,
                    ContactsContract.Data.MIMETYPE,
                    ContactsContract.Data.DATA1,
                    ContactsContract.Data.DATA2,
                    ContactsContract.Data.DATA3,
                    ContactsContract.Data.DATA4,
                    ContactsContract.Data.DATA5,
                    ContactsContract.Data.DATA6,
                    ContactsContract.Data.DATA7,
                    ContactsContract.Data.DATA8,
                    ContactsContract.Data.DATA9,
                ),
                "${ContactsContract.Data.MIMETYPE} IN (${contactMimeTypes.joinToString { "?" }})",
                contactMimeTypes.toTypedArray(),
                null,
            ).use { cursor ->
                while (cursor.moveToNext()) {
                    val id = cursor.getLong(0)
                    data[id]?.add(
                        ContactData(
                            mime = cursor.string(1).orEmpty(),
                            one = cursor.string(2),
                            two = cursor.string(3),
                            three = cursor.string(4),
                            four = cursor.string(5),
                            five = cursor.string(6),
                            six = cursor.string(7),
                            seven = cursor.string(8),
                            eight = cursor.string(9),
                            nine = cursor.string(10),
                        ),
                    )
                }
            }
        }
        for ((id, fields) in contacts) {
            val values = fields.getJSONObject("fields")
            val points = values.getJSONArray("points")
            val dates = values.getJSONArray("dates")
            val orgs = values.getJSONArray("orgs")
            val lists = values.getJSONArray("lists")
            val relationships = values.getJSONArray("relationships")
            val seenLists = linkedSetOf<String>()
            var primaryOrgSet = false
            for (row in data[id].orEmpty()) {
                when (row.mime) {
                    ContactsContract.CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE -> {
                        values.put("prefix", row.four.jsonValue())
                        values.put("given", row.two.jsonValue())
                        values.put("middle", row.five.jsonValue())
                        values.put("family", row.three.jsonValue())
                        values.put("suffix", row.six.jsonValue())
                        values.put("phonetic", listOfNotNull(row.seven, row.eight, row.nine).joinToString(" ").jsonValue())
                    }
                    ContactsContract.CommonDataKinds.Nickname.CONTENT_ITEM_TYPE -> values.put("nickname", row.one.jsonValue())
                    ContactsContract.CommonDataKinds.Note.CONTENT_ITEM_TYPE -> values.put("notes", row.one.jsonValue())
                    ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE -> {
                        val orgName = row.one?.trim()?.takeIf { it.isNotEmpty() }
                        val roleName = row.four?.trim()?.takeIf { it.isNotEmpty() }
                        val deptName = row.five?.trim()?.takeIf { it.isNotEmpty() }
                        if (!primaryOrgSet) {
                            values.put("org", orgName.jsonValue())
                            values.put("role", roleName.jsonValue())
                            values.put("department", deptName.jsonValue())
                            primaryOrgSet = true
                        }
                        if (orgName != null) {
                            val orgObj = JSONObject().put("org", orgName)
                            roleName?.let { orgObj.put("role", it) }
                            deptName?.let { orgObj.put("department", it) }
                            orgs.put(orgObj)
                        }
                    }
                    ContactsContract.CommonDataKinds.Phone.CONTENT_ITEM_TYPE -> points.put(
                        point("phone", row.one, phoneLabel(context, row.two, row.three)),
                    )
                    ContactsContract.CommonDataKinds.Email.CONTENT_ITEM_TYPE -> points.put(
                        point("email", row.one, emailLabel(context, row.two, row.three)),
                    )
                    ContactsContract.CommonDataKinds.StructuredPostal.CONTENT_ITEM_TYPE -> points.put(
                        point("address", row.one, postalLabel(context, row.two, row.three)),
                    )
                    ContactsContract.CommonDataKinds.Website.CONTENT_ITEM_TYPE -> points.put(
                        point("url", row.one, websiteLabel(row.two, row.three)),
                    )
                    ContactsContract.CommonDataKinds.Im.CONTENT_ITEM_TYPE -> {
                        val handle = row.one?.trim()?.takeIf { it.isNotEmpty() }
                        if (handle != null) {
                            val (kind, label) = imKindAndLabel(context, row.five, row.six, row.two, row.three)
                            points.put(point(kind, handle, label))
                        }
                    }
                    ContactsContract.CommonDataKinds.Event.CONTENT_ITEM_TYPE -> {
                        val eventType = row.two?.toIntOrNull()
                        val (kind, label) = when (eventType) {
                            ContactsContract.CommonDataKinds.Event.TYPE_BIRTHDAY -> "birthday" to ""
                            ContactsContract.CommonDataKinds.Event.TYPE_ANNIVERSARY -> "anniversary" to ""
                            else -> "other" to row.three.orEmpty().trim()
                        }
                        if (!row.one.isNullOrBlank()) {
                            dates.put(JSONObject().put("kind", kind).put("date", row.one).put("label", label))
                        }
                    }
                    ContactsContract.CommonDataKinds.Relation.CONTENT_ITEM_TYPE -> {
                        val relName = row.one?.trim()?.takeIf { it.isNotEmpty() }
                        if (relName != null) {
                            val relKind = relationKind(context, row.two, row.three)
                            relationships.put(JSONObject().put("name", relName).put("kind", relKind))
                        }
                    }
                    ContactsContract.CommonDataKinds.GroupMembership.CONTENT_ITEM_TYPE -> {
                        val groupId = row.one?.toLongOrNull()
                        val groupTitle = groupId?.let(groupTitles::get)
                        if (groupTitle != null && seenLists.add(groupTitle.lowercase())) {
                            lists.put(groupTitle)
                        }
                    }
                }
            }
            fun nonblank(name: String): String? {
                val value = values.opt(name) ?: return null
                if (value == JSONObject.NULL) return null
                return value.toString().takeIf(String::isNotBlank)
            }
            val given = nonblank("given")
            val family = nonblank("family")
            val organization = nonblank("org")
            val organizationForm = given == null && family == null && organization != null
            values.put("form", if (organizationForm) "org" else "person")
            if (values.optString("title").isBlank()) {
                val name = listOfNotNull(given, family).joinToString(" ")
                values.put("title", name.ifBlank { organization ?: firstReachable(points) })
            }
        }
        val records = JSONArray().also { out -> contacts.values.forEach(out::put) }
        val snapshot = JSONObject()
            .put("origin", JSONObject().put("ref", "android:contacts").put("label", KitWords.CONTACTS_LABEL))
            .put("records", records)
            .put("complete", true)
        return ContactsBuild(snapshot, contacts, photoRefs)
    }

    private fun firstReachable(points: JSONArray): String {
        val reachable = (0 until points.length()).map(points::getJSONObject)
            .filter { it.getString("value").isNotBlank() }
        val best = reachable.firstOrNull { it.getString("kind") == "phone" }
            ?: reachable.firstOrNull { it.getString("kind") == "email" }
            ?: reachable.firstOrNull()
        return best?.getString("value").orEmpty()
    }

    private suspend fun stageContactAvatar(
        context: Context,
        core: CentraidCore,
        contactId: Long,
        photoUri: String?,
        photos: HeldContactPhotos,
    ): Pair<String, Long>? {
        val stream = runCatching {
            val contactUri = ContentUris.withAppendedId(ContactsContract.Contacts.CONTENT_URI, contactId)
            ContactsContract.Contacts.openContactPhotoInputStream(context.contentResolver, contactUri, true)
                ?: photoUri?.let(Uri::parse)?.let(context.contentResolver::openInputStream)
        }.getOrNull() ?: return null
        val bytes = stream.use { input ->
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(8192)
            var total = 0
            while (total < MAX_AVATAR_BYTES) {
                val n = input.read(buf, 0, minOf(buf.size, MAX_AVATAR_BYTES - total))
                if (n <= 0) break
                out.write(buf, 0, n)
                total += n
            }
            out.toByteArray()
        }
        if (bytes.isEmpty()) return null
        val mediaType = sniffMimeType(bytes, "image/jpeg", "avatar.jpg")
        return photos.stage(bytes) { heldHash, read ->
            Stage.stage(core, mediaType, bytes.size.toLong(), heldHash = heldHash, read = read)
        }
    }

    fun calendar(context: Context, read: ShellStoreRead, zone: ZoneId): String = calendar(context, read, zone) { uri, projection, selection, args, sort ->
        context.contentResolver.query(uri, projection, selection, args, sort)
    }

    internal fun calendar(context: Context, read: ShellStoreRead, zone: ZoneId, query: PhoneStoreQuery): String {
        val today = LocalDate.now(zone)
        val sinceDay = today.minusDays(read.days_back.toLong())
        val throughDay = today.plusDays(read.days_on.toLong())
        val start = sinceDay.atStartOfDay(zone).toInstant().toEpochMilli()
        val end = throughDay.plusDays(1).atStartOfDay(zone).toInstant().toEpochMilli()
        val since = sinceDay.atStartOfDay().format(DateTimeFormatter.ISO_LOCAL_DATE_TIME)
        val fromIso = Instant.ofEpochMilli(start).toString()
        val toIso = Instant.ofEpochMilli(end).toString()
        val snapshots = JSONArray()
        val calendarIds = mutableMapOf<String, Long>()
        val listed = mutableSetOf<String>()
        readQuery(query,
            CalendarContract.Calendars.CONTENT_URI,
            arrayOf(
                CalendarContract.Calendars._ID,
                CalendarContract.Calendars.CALENDAR_DISPLAY_NAME,
                CalendarContract.Calendars.ACCOUNT_TYPE,
                CalendarContract.Calendars.ACCOUNT_NAME,
                CalendarContractSyncId,
                CalendarContract.Calendars.CALENDAR_COLOR,
            ),
            null,
            null,
            null,
        ).use { calendars ->
            while (calendars.moveToNext()) {
                val calendarId = calendars.getLong(0)
                val label = calendars.string(1).orEmpty()
                val accountType = calendars.string(2)
                val accountName = calendars.string(3)
                val syncId = calendars.string(4)
                if (PhoneBirthdays.isBirthdays(accountType, syncId)) continue
                val paletteColor = if (calendars.isNull(5)) null else paletteColorOfArgb(calendars.getInt(5))
                val originRef = "calendar:" + PhoneOrigins.calendarKey(accountType, accountName, null, calendarId)
                val recurring = "${CalendarContract.Events.RRULE} IS NOT NULL"
                val exceptionRow = "(${CalendarContract.Events.ORIGINAL_ID} IS NOT NULL OR ${CalendarContract.Events.ORIGINAL_SYNC_ID} IS NOT NULL)"
                val window = "${CalendarContract.Events.DTSTART} >= ? AND ${CalendarContract.Events.DTSTART} < ?"
                val origWindow = "${CalendarContract.Events.ORIGINAL_INSTANCE_TIME} >= ? AND ${CalendarContract.Events.ORIGINAL_INSTANCE_TIME} < ?"
                val selection = "${CalendarContract.Events.CALENDAR_ID} = ? AND ($window OR $recurring OR ($exceptionRow AND $origWindow)) AND ${CalendarContract.Events.DELETED} = 0"
                val args = arrayOf(calendarId.toString(), start.toString(), end.toString(), start.toString(), end.toString())
                val masters = mutableListOf<CalendarEventRow>()
                val byOriginalId = linkedMapOf<Long, MutableList<CalendarEventRow>>()
                val byOriginalSyncId = linkedMapOf<String, MutableList<CalendarEventRow>>()
                readQuery(query,
                    CalendarContract.Events.CONTENT_URI,
                    arrayOf(
                        CalendarContract.Events._ID,
                        CalendarContract.Events.TITLE,
                        CalendarContract.Events.DTSTART,
                        CalendarContract.Events.DTEND,
                        CalendarContract.Events.DURATION,
                        CalendarContract.Events.EVENT_TIMEZONE,
                        CalendarContract.Events.ALL_DAY,
                        CalendarContract.Events.DESCRIPTION,
                        CalendarContract.Events.EVENT_LOCATION,
                        CalendarContract.Events.RRULE,
                        CalendarContract.Events.AVAILABILITY,
                        CalendarContract.Events.UID_2445,
                        CalendarContract.Events.HAS_ATTENDEE_DATA,
                        CalendarContract.Events.ORGANIZER,
                        CalendarContract.Events.HAS_ALARM,
                        CalendarContract.Events.STATUS,
                        CalendarContract.Events.CUSTOM_APP_URI,
                        CalendarContract.Events.ORIGINAL_ID,
                        CalendarContract.Events.ORIGINAL_SYNC_ID,
                        CalendarContract.Events.ORIGINAL_INSTANCE_TIME,
                        CalendarContractSyncId,
                    ),
                    selection,
                    args,
                    null,
                ).use { events ->
                    while (events.moveToNext()) {
                        val row = CalendarEventRow(
                            eventId = events.getLong(0),
                            title = events.string(1).orEmpty(),
                            startsMs = events.getLong(2),
                            providerEndMs = if (events.isNull(3)) null else events.getLong(3),
                            duration = events.string(4),
                            eventZone = events.string(5),
                            allDay = events.getInt(6) != 0,
                            description = events.string(7),
                            location = events.string(8),
                            rule = events.string(9),
                            availability = events.getInt(10),
                            uid = events.string(11),
                            hasAttendeeData = events.getInt(12) != 0,
                            organizer = events.string(13),
                            hasAlarm = !events.isNull(14) && events.getInt(14) != 0,
                            status = if (events.isNull(15)) CalendarContract.Events.STATUS_CONFIRMED else events.getInt(15),
                            customAppUri = events.string(16),
                            originalId = if (events.isNull(17)) null else events.getLong(17),
                            originalSyncId = events.string(18)?.trim()?.takeIf { it.isNotEmpty() },
                            originalInstanceTime = if (events.isNull(19)) null else events.getLong(19),
                            syncId = events.string(20)?.trim()?.takeIf { it.isNotEmpty() },
                        )
                        if (row.originalId != null || row.originalSyncId != null) {
                            row.originalId?.let { byOriginalId.getOrPut(it) { mutableListOf() }.add(row) }
                            row.originalSyncId?.let { byOriginalSyncId.getOrPut(it) { mutableListOf() }.add(row) }
                        } else {
                            masters += row
                        }
                    }
                }
                val instancesByEvent = if (masters.any { !it.rule.isNullOrBlank() }) {
                    calendarInstances(query, calendarId, start, end)
                } else null
                val reminders = calendarReminders(query, masters.filter { it.hasAlarm }.map { it.eventId })
                val attendees = calendarAttendees(
                    query,
                    masters.filter { it.hasAttendeeData }.associate { it.eventId to it.organizer },
                )
                val records = JSONArray()
                for (row in masters) {
                    val endsMs = lastMoment(row)
                    val startText = eventTime(row.startsMs, row.eventZone, row.allDay, zone)
                    val endText = eventTime(endsMs, row.eventZone, row.allDay, zone)
                    val availability = when (row.availability) {
                        CalendarContract.Events.AVAILABILITY_FREE -> "free"
                        CalendarContract.Events.AVAILABILITY_TENTATIVE -> "tentative"
                        else -> "busy"
                    }
                    val status = when (row.status) {
                        CalendarContract.Events.STATUS_TENTATIVE -> "tentative"
                        CalendarContract.Events.STATUS_CANCELED -> "cancelled"
                        else -> "confirmed"
                    }
                    val conferenceUrl = conferenceUrlOf(row.customAppUri, row.location, row.description)
                    val fields = JSONObject()
                        .put("title", row.title)
                        .put("starts", startText)
                        .put("ends", endText)
                        .put("timing", if (row.allDay) "all-day" else if (row.eventZone.isNullOrBlank()) "floating" else "zoned")
                        .put("zone", if (row.allDay) JSONObject.NULL else row.eventZone.jsonValue())
                        .put("rule", row.rule.jsonValue())
                        .put("description", row.description.jsonValue())
                        .put("location", row.location.jsonValue())
                        .put("availability", availability)
                        .put("status", status)
                        .put("conference_url", conferenceUrl.jsonValue())
                    fields.put("reminders", JSONArray().apply { reminders[row.eventId]?.forEach(::put) })
                    if (row.hasAttendeeData) {
                        fields.put("attendees", attendees[row.eventId] ?: JSONArray())
                    }
                    if (!row.rule.isNullOrBlank() && instancesByEvent != null) {
                        val exceptions = buildList {
                            addAll(byOriginalId[row.eventId].orEmpty())
                            row.syncId?.let { sync ->
                                byOriginalSyncId[sync].orEmpty().forEach { candidate ->
                                    if (none { it.eventId == candidate.eventId }) add(candidate)
                                }
                            }
                        }
                        val overrides = buildOverrides(
                            row, exceptions, instancesByEvent[row.eventId].orEmpty(), fromIso, toIso, zone,
                        )
                        if (overrides != null) {
                            fields.put("overrides", overrides)
                        }
                    }
                    val externalId = PhoneOrigins.eventId(row.uid, row.eventId)
                    listed += externalId
                    records.put(JSONObject()
                        .put("external_id", externalId)
                        .put("fields", fields))
                }
                val origin = JSONObject().put("ref", originRef).put("label", label)
                paletteColor?.let { origin.put("color", it) }
                val snapshot = JSONObject()
                    .put("origin", origin)
                    .put("records", records)
                    .put("since", since)
                snapshots.put(snapshot)
                calendarIds[originRef] = calendarId
            }
        }
        val gone = deletedEvents(query, read.calendar_known, calendarIds, listed)
        for (index in 0 until snapshots.length()) {
            val snapshot = snapshots.getJSONObject(index)
            gone[snapshot.getJSONObject("origin").getString("ref")]?.let { ids ->
                snapshot.put("gone", JSONArray(ids))
            }
        }
        return JSONObject().put("snapshots", snapshots).toString()
    }

    private fun deletedEvents(
        query: PhoneStoreQuery,
        known: List<ShellCalendarKnown>,
        calendarIds: Map<String, Long>,
        listed: Set<String>,
    ): Map<String, List<String>> {
        val absent = known.filter { it.ref in calendarIds }
            .associate { it.ref to it.external_ids.filterNot(listed::contains) }
            .filterValues { it.isNotEmpty() }
        if (absent.isEmpty()) return emptyMap()
        val synced = syncedCalendars(query)
        val asked = absent.filterKeys { calendarIds[it] in synced }
        val held = heldEvents(query, asked.values.flatten())
        return asked.mapValues { (_, ids) -> ids.filterNot(held::contains) }.filterValues { it.isNotEmpty() }
    }

    private fun syncedCalendars(query: PhoneStoreQuery): Set<Long> = buildSet {
        readQuery(
            query,
            CalendarContract.Calendars.CONTENT_URI,
            arrayOf(
                CalendarContract.Calendars._ID,
                CalendarContract.Calendars.ACCOUNT_TYPE,
                CalendarContract.Calendars.SYNC_EVENTS,
            ),
            null,
            null,
            null,
        ).use { cursor ->
            while (cursor.moveToNext()) {
                if (cursor.string(1) == CalendarContract.ACCOUNT_TYPE_LOCAL || cursor.getInt(2) != 0) add(cursor.getLong(0))
            }
        }
    }

    private fun heldEvents(query: PhoneStoreQuery, externalIds: List<String>): Set<String> {
        val uids = externalIds.filter { it.startsWith("uid:") }.map { it.removePrefix("uid:") }
        val rows = externalIds.filter { it.startsWith("local:") }.mapNotNull { it.removePrefix("local:").toLongOrNull() }
        val held = externalIds.filterNot { it.startsWith("uid:") || it.startsWith("local:") }.toMutableSet()
        val deleted = mutableMapOf<String, MutableList<String>>()
        val projection = arrayOf(
            CalendarContract.Events._ID,
            CalendarContract.Events.UID_2445,
            CalendarContract.Events.DELETED,
            CalendarContractSyncId,
        )
        for ((column, values) in listOf(
            CalendarContract.Events.UID_2445 to uids,
            CalendarContract.Events._ID to rows.map(Long::toString),
        )) {
            forEachRowIn(query, CalendarContract.Events.CONTENT_URI, projection, column, values) { event ->
                val names = listOfNotNull(
                    "local:${event.getLong(0)}",
                    event.string(1)?.trim()?.takeIf(String::isNotEmpty)?.let { "uid:$it" },
                )
                if (event.getInt(2) == 0) {
                    held += names
                } else {
                    event.string(3)?.takeIf(String::isNotBlank)?.let { deleted.getOrPut(it) { mutableListOf() } += names }
                }
            }
        }
        forEachRowIn(
            query,
            CalendarContract.Events.CONTENT_URI,
            arrayOf(CalendarContractSyncId, CalendarContract.Events.DELETED),
            CalendarContractSyncId,
            deleted.keys.toList(),
        ) { event ->
            if (event.getInt(1) == 0) held += deleted[event.string(0)].orEmpty()
        }
        return held
    }

    private fun calendarInstances(
        query: PhoneStoreQuery,
        calendarId: Long,
        startMs: Long,
        endMs: Long,
    ): Map<Long, List<Long>>? {
        val uri = CalendarContract.Instances.CONTENT_URI.buildUpon().apply {
            ContentUris.appendId(this, startMs)
            ContentUris.appendId(this, endMs)
        }.build()
        val cursor = query(
            uri,
            arrayOf(CalendarContract.Instances.EVENT_ID, CalendarContract.Instances.BEGIN),
            "${CalendarContract.Instances.CALENDAR_ID} = ?",
            arrayOf(calendarId.toString()),
            null,
        ) ?: return null
        val byEvent = linkedMapOf<Long, MutableList<Long>>()
        cursor.use {
            while (it.moveToNext()) {
                val eventId = it.getLong(0)
                val begin = it.getLong(1)
                byEvent.getOrPut(eventId) { mutableListOf() }.add(begin)
            }
        }
        return byEvent
    }

    private fun buildOverrides(
        master: CalendarEventRow,
        exceptions: List<CalendarEventRow>,
        instanceBegins: List<Long>,
        fromIso: String,
        toIso: String,
        zone: ZoneId,
    ): JSONObject? {
        if (instanceBegins.isEmpty() && exceptions.isEmpty()) return null
        val overriddenTimes = exceptions.mapNotNull { it.originalInstanceTime }.toSet()
        val shown = JSONArray()
        for (begin in instanceBegins.sorted()) {
            if (begin !in overriddenTimes) {
                shown.put(eventTime(begin, master.eventZone, master.allDay, zone))
            }
        }
        val moved = JSONArray()
        for (exception in exceptions) {
            val origMs = exception.originalInstanceTime ?: continue
            if (exception.status == CalendarContract.Events.STATUS_CANCELED) continue
            val exEndMs = lastMoment(exception)
            val exTiming = if (exception.allDay) "all-day" else if (exception.eventZone.isNullOrBlank()) "floating" else "zoned"
            val entry = JSONObject()
                .put("original_start", eventTime(origMs, master.eventZone, master.allDay, zone))
                .put("starts", eventTime(exception.startsMs, exception.eventZone, exception.allDay, zone))
                .put("ends", eventTime(exEndMs, exception.eventZone, exception.allDay, zone))
                .put("timing", exTiming)
                .put("title", exception.title)
            exception.eventZone?.takeIf { !exception.allDay && it.isNotBlank() }?.let { entry.put("zone", it) }
            exception.description?.takeIf { it.isNotBlank() }?.let { entry.put("description", it) }
            exception.location?.takeIf { it.isNotBlank() }?.let { entry.put("location", it) }
            conferenceUrlOf(exception.customAppUri, exception.location, exception.description)?.let { entry.put("url", it) }
            moved.put(entry)
        }
        return JSONObject()
            .put("from", fromIso)
            .put("to", toIso)
            .put("shown", shown)
            .put("moved", moved)
    }

    private fun calendarReminders(query: PhoneStoreQuery, eventIds: List<Long>): Map<Long, Set<Int>> {
        val minutes = mutableMapOf<Long, java.util.SortedSet<Int>>()
        forEachEventRow(
            query,
            CalendarContract.Reminders.CONTENT_URI,
            arrayOf(CalendarContract.Reminders.EVENT_ID, CalendarContract.Reminders.MINUTES),
            CalendarContract.Reminders.EVENT_ID,
            eventIds,
        ) { reminder ->
            val min = reminder.getInt(1)
            if (min in 0..MAX_REMINDER_OFFSET_MIN) {
                minutes.getOrPut(reminder.getLong(0)) { sortedSetOf() } += min
            }
        }
        return minutes
    }

    private fun calendarAttendees(query: PhoneStoreQuery, organizers: Map<Long, String?>): Map<Long, JSONArray> {
        val guests = mutableMapOf<Long, JSONArray>()
        val organizerSeen = mutableSetOf<Long>()
        forEachEventRow(
            query,
            CalendarContract.Attendees.CONTENT_URI,
            arrayOf(
                CalendarContract.Attendees.EVENT_ID,
                CalendarContract.Attendees.ATTENDEE_NAME,
                CalendarContract.Attendees.ATTENDEE_EMAIL,
                CalendarContract.Attendees.ATTENDEE_STATUS,
                CalendarContract.Attendees.ATTENDEE_RELATIONSHIP,
                CalendarContract.Attendees.ATTENDEE_TYPE,
            ),
            CalendarContract.Attendees.EVENT_ID,
            organizers.keys.toList(),
        ) { attendee ->
            val eventId = attendee.getLong(0)
            val email = attendee.string(2)?.trim().orEmpty()
            if (email.isEmpty()) return@forEachEventRow
            val role = if (attendee.isNull(5)) "required" else attendeeRole(attendee.getInt(5))
            val guest = JSONObject()
                .put("email", email)
                .put("state", attendeeState(attendee.getInt(3)))
                .put("role", role)
            attendee.string(1)?.takeIf(String::isNotBlank)?.let { guest.put("name", it) }
            val organizes = attendee.getInt(4) == CalendarContract.Attendees.RELATIONSHIP_ORGANIZER ||
                email.equals(organizers[eventId]?.trim(), ignoreCase = true)
            if (organizes && organizerSeen.add(eventId)) {
                guest.put("organizer", true)
            }
            guests.getOrPut(eventId) { JSONArray() }.put(guest)
        }
        return guests
    }

    private fun forEachEventRow(
        query: PhoneStoreQuery,
        uri: android.net.Uri,
        projection: Array<String>,
        eventColumn: String,
        eventIds: List<Long>,
        row: (Cursor) -> Unit,
    ) = forEachRowIn(query, uri, projection, eventColumn, eventIds.map(Long::toString), row)

    private fun forEachRowIn(
        query: PhoneStoreQuery,
        uri: android.net.Uri,
        projection: Array<String>,
        column: String,
        values: List<String>,
        row: (Cursor) -> Unit,
    ) {
        for (chunk in values.chunked(EVENT_IDS_PER_QUERY)) {
            readQuery(
                query,
                uri,
                projection,
                "$column IN (${chunk.joinToString { "?" }})",
                chunk.toTypedArray(),
                null,
            ).use { cursor ->
                while (cursor.moveToNext()) row(cursor)
            }
        }
    }

    private fun attendeeRole(type: Int): String = when (type) {
        CalendarContract.Attendees.TYPE_OPTIONAL -> "optional"
        CalendarContract.Attendees.TYPE_RESOURCE -> "non-participant"
        else -> "required"
    }

    private fun attendeeState(status: Int): String = when (status) {
        CalendarContract.Attendees.ATTENDEE_STATUS_ACCEPTED -> "accepted"
        CalendarContract.Attendees.ATTENDEE_STATUS_DECLINED -> "declined"
        CalendarContract.Attendees.ATTENDEE_STATUS_TENTATIVE -> "tentative"
        else -> "needs-action"
    }

    private fun eventTime(milliseconds: Long, timeZone: String?, allDay: Boolean, fallback: ZoneId): String {
        val zone = if (allDay) ZoneId.of("UTC") else runCatching { ZoneId.of(timeZone) }.getOrDefault(fallback)
        val instant = Instant.ofEpochMilli(milliseconds)
        return if (allDay) {
            instant.atZone(zone).toLocalDate().toString()
        } else {
            instant.atZone(zone).toLocalDateTime().format(DateTimeFormatter.ISO_LOCAL_DATE_TIME)
        }
    }

    private fun lastMoment(row: CalendarEventRow): Long {
        val end = calendarEventEnd(row.startsMs, row.providerEndMs, row.duration)
        return if (row.allDay) maxOf(row.startsMs, end - DAY_MS) else end
    }

    internal fun calendarEventEnd(startMillis: Long, providerEndMillis: Long?, duration: String?): Long {
        if (providerEndMillis != null && providerEndMillis >= startMillis) return providerEndMillis
        val raw = duration?.trim().orEmpty()
        if (raw.isEmpty()) return startMillis
        val normalized = if (Regex("^P\\d+W$", RegexOption.IGNORE_CASE).matches(raw)) {
            "P${raw.drop(1).dropLast(1).toLongOrNull()?.times(7) ?: return startMillis}D"
        } else if (Regex("^P\\d+S$", RegexOption.IGNORE_CASE).matches(raw)) {
            "PT${raw.drop(1)}"
        } else raw
        val delta = runCatching { Duration.parse(normalized).toMillis() }.getOrNull()
            ?.takeIf { it >= 0L } ?: return startMillis
        return runCatching { Math.addExact(startMillis, delta) }.getOrDefault(startMillis)
    }

    private data class CalendarEventRow(
        val eventId: Long,
        val title: String,
        val startsMs: Long,
        val providerEndMs: Long?,
        val duration: String?,
        val eventZone: String?,
        val allDay: Boolean,
        val description: String?,
        val location: String?,
        val rule: String?,
        val availability: Int,
        val uid: String?,
        val hasAttendeeData: Boolean,
        val organizer: String?,
        val hasAlarm: Boolean,
        val status: Int,
        val customAppUri: String?,
        val originalId: Long?,
        val originalSyncId: String?,
        val originalInstanceTime: Long?,
        val syncId: String?,
    )

    private data class ContactData(
        val mime: String,
        val one: String?,
        val two: String?,
        val three: String?,
        val four: String?,
        val five: String?,
        val six: String?,
        val seven: String?,
        val eight: String?,
        val nine: String?,
    )

    private fun Cursor.string(column: Int): String? = if (isNull(column)) null else getString(column)

    private fun query(
        context: Context,
        uri: android.net.Uri,
        projection: Array<String>,
        selection: String?,
        selectionArgs: Array<String>?,
        sortOrder: String?,
    ): Cursor = context.contentResolver.query(uri, projection, selection, selectionArgs, sortOrder)
        .requireStoreRead()

    private fun readQuery(
        query: PhoneStoreQuery,
        uri: android.net.Uri,
        projection: Array<String>,
        selection: String?,
        selectionArgs: Array<String>?,
        sortOrder: String?,
    ): Cursor = query(uri, projection, selection, selectionArgs, sortOrder).requireStoreRead()

    private fun String?.jsonValue(): Any = this?.takeIf(String::isNotBlank) ?: JSONObject.NULL

    private fun point(kind: String, value: String?, label: String?) = JSONObject()
        .put("kind", kind)
        .put("value", value.orEmpty())
        .put("label", label.orEmpty())

    private fun phoneLabel(context: Context, type: String?, custom: String?): String = type?.toIntOrNull()?.let {
        ContactsContract.CommonDataKinds.Phone.getTypeLabel(context.resources, it, custom).toString()
    }.orEmpty()

    private fun emailLabel(context: Context, type: String?, custom: String?): String = type?.toIntOrNull()?.let {
        ContactsContract.CommonDataKinds.Email.getTypeLabel(context.resources, it, custom).toString()
    }.orEmpty()

    private fun postalLabel(context: Context, type: String?, custom: String?): String = type?.toIntOrNull()?.let {
        ContactsContract.CommonDataKinds.StructuredPostal.getTypeLabel(context.resources, it, custom).toString()
    }.orEmpty()

    private fun websiteLabel(type: String?, custom: String?): String = when (type?.toIntOrNull()) {
        ContactsContract.CommonDataKinds.Website.TYPE_HOMEPAGE -> "Home Page"
        ContactsContract.CommonDataKinds.Website.TYPE_BLOG -> "Blog"
        ContactsContract.CommonDataKinds.Website.TYPE_PROFILE -> "Profile"
        ContactsContract.CommonDataKinds.Website.TYPE_HOME -> "Home"
        ContactsContract.CommonDataKinds.Website.TYPE_WORK -> "Work"
        ContactsContract.CommonDataKinds.Website.TYPE_FTP -> "FTP"
        ContactsContract.CommonDataKinds.Website.TYPE_CUSTOM -> custom.orEmpty().trim()
        else -> ""
    }

    private fun imKindAndLabel(
        context: Context,
        protocol: String?,
        customProtocol: String?,
        type: String?,
        customType: String?,
    ): Pair<String, String> {
        val protoInt = protocol?.toIntOrNull()
        val customProto = customProtocol?.trim().orEmpty()
        val kind = if (protoInt == ContactsContract.CommonDataKinds.Im.PROTOCOL_CUSTOM &&
            customProto.lowercase() in SOCIAL_IM_PROTOCOLS
        ) {
            "social"
        } else {
            "im"
        }
        val label = when {
            protoInt != null -> ContactsContract.CommonDataKinds.Im
                .getProtocolLabel(context.resources, protoInt, customProto)
                .toString()
                .trim()
            customProto.isNotEmpty() -> customProto
            else -> type?.toIntOrNull()?.let {
                ContactsContract.CommonDataKinds.Im.getTypeLabel(context.resources, it, customType).toString()
            }.orEmpty()
        }
        return kind to label
    }

    private fun relationKind(context: Context, type: String?, custom: String?): String = when (type?.toIntOrNull()) {
        ContactsContract.CommonDataKinds.Relation.TYPE_SPOUSE -> "spouse"
        ContactsContract.CommonDataKinds.Relation.TYPE_PARTNER,
        ContactsContract.CommonDataKinds.Relation.TYPE_DOMESTIC_PARTNER -> "partner"
        ContactsContract.CommonDataKinds.Relation.TYPE_PARENT,
        ContactsContract.CommonDataKinds.Relation.TYPE_FATHER,
        ContactsContract.CommonDataKinds.Relation.TYPE_MOTHER -> "parent"
        ContactsContract.CommonDataKinds.Relation.TYPE_CHILD -> "child"
        ContactsContract.CommonDataKinds.Relation.TYPE_BROTHER,
        ContactsContract.CommonDataKinds.Relation.TYPE_SISTER -> "sibling"
        ContactsContract.CommonDataKinds.Relation.TYPE_FRIEND -> "friend"
        ContactsContract.CommonDataKinds.Relation.TYPE_MANAGER -> "manager"
        ContactsContract.CommonDataKinds.Relation.TYPE_ASSISTANT -> "assistant"
        ContactsContract.CommonDataKinds.Relation.TYPE_RELATIVE -> "relative"
        ContactsContract.CommonDataKinds.Relation.TYPE_CUSTOM -> custom?.trim()?.takeIf { it.isNotEmpty() }?.lowercase() ?: "other"
        else -> type?.toIntOrNull()?.let {
            ContactsContract.CommonDataKinds.Relation.getTypeLabel(context.resources, it, custom).toString().trim().lowercase()
        }?.takeIf { it.isNotEmpty() } ?: "other"
    }

    /** Maps an Android ARGB color integer to the nearest OKLCH hue key in `vocab('palette')`. */
    internal fun paletteColorOfArgb(argb: Int): String {
        fun linear(channel: Int): Double {
            val v = (channel and 0xFF) / 255.0
            return if (v <= 0.04045) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
        }
        val r = linear(argb ushr 16)
        val g = linear(argb ushr 8)
        val b = linear(argb)
        val l = cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
        val m = cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
        val s = cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
        val a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s
        val c = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
        if (hypot(a, c) < 0.03) return "graphite"
        val hue = ((Math.toDegrees(atan2(c, a)) % 360.0) + 360.0) % 360.0
        var bestKey = "graphite"
        var bestGap = Double.MAX_VALUE
        for ((key, angle) in PALETTE_ANGLES) {
            val rawGap = abs(hue - angle)
            val gap = minOf(rawGap, 360.0 - rawGap)
            if (gap < bestGap) {
                bestGap = gap
                bestKey = key
            }
        }
        return bestKey
    }

    internal fun conferenceUrlOf(customAppUri: String?, location: String?, description: String?): String? {
        val appUri = customAppUri?.trim()?.takeIf {
            it.startsWith("https://", ignoreCase = true) ||
                it.startsWith("http://", ignoreCase = true) ||
                it.startsWith("zoommtg://", ignoreCase = true) ||
                it.startsWith("msteams://", ignoreCase = true)
        }
        if (appUri != null) return appUri
        for (text in listOfNotNull(location, description)) {
            val match = URL_REGEX.findAll(text).firstOrNull { result ->
                val host = runCatching { Uri.parse(result.value).host?.lowercase() }.getOrNull().orEmpty()
                CONFERENCE_HOSTS.any { domain -> host == domain || host.endsWith(".$domain") }
            }
            if (match != null) return match.value.trimEnd('.', ',', ';', ')', '>', ']')
        }
        return null
    }

    internal fun sniffMimeType(prefix: ByteArray, declared: String, fileName: String): String {
        val cleanDeclared = declared.trim().lowercase()
        val magic = when {
            prefix.size >= 5 && prefix[0] == 0x25.toByte() && prefix[1] == 0x50.toByte() &&
                prefix[2] == 0x44.toByte() && prefix[3] == 0x46.toByte() && prefix[4] == 0x2D.toByte() -> "application/pdf"
            prefix.size >= 8 && prefix[0] == 0x89.toByte() && prefix[1] == 0x50.toByte() &&
                prefix[2] == 0x4E.toByte() && prefix[3] == 0x47.toByte() && prefix[4] == 0x0D.toByte() &&
                prefix[5] == 0x0A.toByte() && prefix[6] == 0x1A.toByte() && prefix[7] == 0x0A.toByte() -> "image/png"
            prefix.size >= 3 && prefix[0] == 0xFF.toByte() && prefix[1] == 0xD8.toByte() &&
                prefix[2] == 0xFF.toByte() -> "image/jpeg"
            prefix.size >= 6 && (asciiMatch(prefix, 0, "GIF87a") || asciiMatch(prefix, 0, "GIF89a")) -> "image/gif"
            prefix.size >= 12 && asciiMatch(prefix, 0, "RIFF") && asciiMatch(prefix, 8, "WEBP") -> "image/webp"
            prefix.size >= 12 && asciiMatch(prefix, 0, "RIFF") && asciiMatch(prefix, 8, "WAVE") -> "audio/wav"
            prefix.size >= 12 && asciiMatch(prefix, 4, "ftyp") -> when {
                asciiMatch(prefix, 8, "heic") || asciiMatch(prefix, 8, "heix") ||
                    asciiMatch(prefix, 8, "mif1") || asciiMatch(prefix, 8, "msf1") -> "image/heic"
                asciiMatch(prefix, 8, "avif") -> "image/avif"
                asciiMatch(prefix, 8, "qt  ") -> "video/quicktime"
                else -> "video/mp4"
            }
            prefix.size >= 4 && prefix[0] == 0x50.toByte() && prefix[1] == 0x4B.toByte() &&
                prefix[2] == 0x03.toByte() && prefix[3] == 0x04.toByte() -> when (fileName.substringAfterLast('.', "").lowercase()) {
                "docx" -> "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                "xlsx" -> "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                "pptx" -> "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                "epub" -> "application/epub+zip"
                else -> "application/zip"
            }
            prefix.size >= 2 && prefix[0] == 0x1F.toByte() && prefix[1] == 0x8B.toByte() -> "application/gzip"
            prefix.size >= 4 && asciiMatch(prefix, 0, "OggS") -> "audio/ogg"
            prefix.size >= 4 && asciiMatch(prefix, 0, "fLaC") -> "audio/flac"
            prefix.size >= 3 && asciiMatch(prefix, 0, "ID3") -> "audio/mpeg"
            prefix.size >= 2 && prefix[0] == 0x42.toByte() && prefix[1] == 0x4D.toByte() -> "image/bmp"
            prefix.size >= 4 && ((prefix[0] == 0x49.toByte() && prefix[1] == 0x49.toByte() && prefix[2] == 0x2A.toByte() && prefix[3] == 0x00.toByte()) ||
                (prefix[0] == 0x4D.toByte() && prefix[1] == 0x4D.toByte() && prefix[2] == 0x00.toByte() && prefix[3] == 0x2A.toByte())) -> {
                if (fileName.lowercase().endsWith(".dng")) "image/x-adobe-dng" else "image/tiff"
            }
            else -> null
        }
        if (magic != null) return magic
        if (cleanDeclared.isNotEmpty() && cleanDeclared != "application/octet-stream") return cleanDeclared
        return when (fileName.substringAfterLast('.', "").lowercase()) {
            "md", "markdown" -> "text/markdown"
            "txt", "log" -> "text/plain"
            "csv" -> "text/csv"
            "json" -> "application/json"
            "html", "htm" -> "text/html"
            "ics" -> "text/calendar"
            "vcf" -> "text/vcard"
            else -> "application/octet-stream"
        }
    }

    internal fun resolveFileCreatedAt(prefix: ByteArray, mediaType: String): String? {
        if (prefix.isEmpty()) return null
        if (mediaType.startsWith("image/")) {
            runCatching {
                val exif = ExifInterface(ByteArrayInputStream(prefix))
                val raw = exif.getAttribute(ExifInterface.TAG_DATETIME_ORIGINAL)
                    ?: exif.getAttribute(ExifInterface.TAG_DATETIME_DIGITIZED)
                    ?: return@runCatching null
                val local = LocalDateTime.parse(raw.trim(), EXIF_DATE_TIME_FORMAT)
                val offset = exif.getAttribute(ExifInterface.TAG_OFFSET_TIME_ORIGINAL)
                    ?.let { ZoneOffset.ofTotalSeconds(LibraryRoll.offsetMinutes(it) * 60) }
                    ?: ZoneOffset.UTC
                return local.atOffset(offset).toInstant().toString()
            }
        }
        if (mediaType == "application/pdf") {
            val head = String(prefix, Charsets.ISO_8859_1)
            val match = PDF_CREATION_DATE_REGEX.find(head) ?: return null
            return runCatching {
                val year = match.groupValues[1].toInt()
                val month = match.groupValues[2].toInt()
                val day = match.groupValues[3].toInt()
                val hour = match.groupValues[4].toIntOrNull() ?: 0
                val minute = match.groupValues[5].toIntOrNull() ?: 0
                val second = match.groupValues[6].toIntOrNull() ?: 0
                val zoneRaw = match.groupValues[7].trim()
                val offset = when {
                    zoneRaw.isEmpty() || zoneRaw.equals("Z", ignoreCase = true) -> ZoneOffset.UTC
                    else -> {
                        val cleaned = zoneRaw.replace("'", "")
                        val sign = if (cleaned.startsWith('-')) -1 else 1
                        val digits = cleaned.trimStart('+', '-')
                        val oh = digits.take(2).toIntOrNull() ?: 0
                        val om = digits.drop(2).take(2).toIntOrNull() ?: 0
                        ZoneOffset.ofTotalSeconds(sign * (oh * 3600 + om * 60))
                    }
                }
                OffsetDateTime.of(year, month, day, hour, minute, second, 0, offset).toInstant().toString()
            }.getOrNull()
        }
        return null
    }

    private fun readLeadingBytes(input: java.io.InputStream, maxBytes: Int): ByteArray {
        if (maxBytes <= 0) return ByteArray(0)
        val buffer = ByteArray(maxBytes)
        var filled = 0
        while (filled < maxBytes) {
            val count = input.read(buffer, filled, maxBytes - filled)
            if (count <= 0) break
            filled += count
        }
        return if (filled == buffer.size) buffer else buffer.copyOf(filled)
    }

    private fun asciiMatch(bytes: ByteArray, offset: Int, text: String): Boolean {
        if (offset + text.length > bytes.size) return false
        for (i in text.indices) {
            if (bytes[offset + i] != text[i].code.toByte()) return false
        }
        return true
    }

    private val SOCIAL_IM_PROTOCOLS = setOf(
        "twitter", "x", "instagram", "mastodon", "bluesky", "linkedin",
        "github", "facebook", "threads", "tiktok", "youtube", "snapchat",
    )
    private val PALETTE_ANGLES = listOf(
        "raspberry" to 5.0,
        "mustard" to 70.0,
        "petrol" to 205.0,
        "blue" to 250.0,
        "indigo" to 275.0,
        "violet" to 305.0,
        "orchid" to 340.0,
    )
    private val CONFERENCE_HOSTS = setOf(
        "meet.google.com", "zoom.us", "us02web.zoom.us", "us04web.zoom.us", "us05web.zoom.us",
        "us06web.zoom.us", "teams.microsoft.com", "teams.live.com", "webex.com",
        "gotomeeting.com", "meet.goto.com", "whereby.com", "meet.jit.si", "chime.aws",
        "bluejeans.com", "facetime.apple.com", "discord.gg", "gather.town",
    )
    private val URL_REGEX = Regex("""https?://[^\s<>")\]']+""", RegexOption.IGNORE_CASE)
    private val EXIF_DATE_TIME_FORMAT = DateTimeFormatter.ofPattern("yyyy:MM:dd HH:mm:ss")
    private val PDF_CREATION_DATE_REGEX = Regex("""/CreationDate\s*\(D:(\d{4})(\d{2})(\d{2})(\d{2})?(\d{2})?(\d{2})?([^)]*)\)""")
    private const val MAX_REMINDER_OFFSET_MIN = 525_600
    private const val MAX_AVATAR_BYTES = 8 * 1024 * 1024
    private const val DAY_MS = 86_400_000L
    private const val EVENT_IDS_PER_QUERY = 500
    private const val MAX_FOLLOW_FILES_PER_PAGE = 64
    private const val MAX_FOLLOW_FILE_PAGE_BYTES = 448L * 1024L * 1024L
}

/** The one provider-owned calendar that mirrors Contacts birthdays, not a calendar to follow. */
internal object PhoneBirthdays {
    private const val GOOGLE_ACCOUNT_TYPE = "com.google"
    private const val GOOGLE_BIRTHDAYS_SYNC_ID = "addressbook#contacts@group.v.calendar.google.com"

    fun isBirthdays(accountType: String?, syncId: String?): Boolean =
        accountType == GOOGLE_ACCOUNT_TYPE && syncId == GOOGLE_BIRTHDAYS_SYNC_ID
}

private const val CalendarContractSyncId: String = "_sync_id"

internal class PendingFolderGrant {
    private var rollback: (suspend () -> Unit)? = null
    val active: Boolean get() = rollback != null

    fun track(ref: String, connected: List<String>, release: suspend (String) -> Unit) {
        if (ref !in connected) rollback = { release(ref) }
    }

    fun accept() {
        rollback = null
    }

    suspend fun discard() {
        val release = rollback ?: return
        rollback = null
        release()
    }
}

internal object FollowFolderGrants {
    data class Selection(val ref: String, val previousRef: String? = null)

    private fun key(ref: String) = "grant.$ref"
    private const val URI_OWNERS_FILE = "grant.android.uri-owners.v1"
    private val ownershipLock = Mutex()

    private fun ownershipIndex(context: Context) = UriGrantOwnershipIndex(File(context.filesDir, URI_OWNERS_FILE))

    // A disconnect drops the URI and its permission. Only this vault can look up
    // its former opaque source ID when the user explicitly picks that tree again.
    internal fun historyKey(tree: Uri): String {
        val hash = MessageDigest.getInstance("SHA-256").digest(tree.toString().toByteArray()).toByteString().hex()
        return "grant.android.previous.$hash"
    }

    internal fun selection(active: Set<String>, owners: Set<String>, previous: String?): Selection {
        owners.firstOrNull { it in active }?.let { return Selection(it) }
        val prior = previous?.takeIf { it.startsWith("folder-") && '/' !in it && it !in active }
        // A delayed release must never be able to revoke the new grant.
        return Selection("folder-${java.util.UUID.randomUUID()}", prior)
    }

    suspend fun create(
        context: Context,
        core: CentraidCore,
        uri: Uri,
        activeRefs: List<String>,
        current: suspend () -> Boolean,
    ): Selection? {
        return ownershipLock.withLock {
            // The picker or a previous grant change may have suspended this request.
            if (!current()) return@withLock null
            val uriKey = uri.toString()
            val index = ownershipIndex(context)
            val existing = index.load()
            val previous = stored(core, historyKey(uri))
            val picked = selection(activeRefs.toSet(), existing[uriKey].orEmpty(), previous)
            val ref = picked.ref
            if (!current()) return@withLock null
            val connected = ref in activeRefs
            if (connected && resolve(core, ref) != uri) return@withLock null
            val owners = index.addOwner(existing, uriKey, ref)
            try {
                context.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            } catch (_: SecurityException) {
                return@withLock null
            }
            if (connected) return@withLock picked
            try {
                index.save(owners)
            } catch (_: Exception) {
                if (existing[uriKey].isNullOrEmpty()) {
                    runCatching { context.contentResolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
                }
                return@withLock null
            }

            val put = DevicePut(key = key(ref), value_ = uri.toString())
            val stored = try {
                devicePutAcknowledged(core.call(Envelope(request = Request(device = DeviceRequest(put = put)))))
            } catch (_: Exception) {
                false
            }
            if (!stored) {
                val rollback = index.withoutOwner(owners, uriKey, ref)
                val rolledBack = runCatching { index.save(rollback.owners) }.isSuccess
                if (rolledBack && rollback.revokeUri) {
                    runCatching { context.contentResolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
                }
                return@withLock null
            }
            picked
        }
    }

    private suspend fun stored(core: CentraidCore, key: String): String? {
        val result = core.call(Envelope(request = Request(device = DeviceRequest(get_ = DeviceGet(key)))))
        val device = (result as? org.centraid.core.CoreOutcome.Answered)?.value?.response?.device ?: return null
        return device.value_.takeIf { device.found && it.isNotBlank() }
    }

    suspend fun resolve(core: CentraidCore, ref: String): Uri? {
        if (!ref.startsWith("folder-") || ref.contains('/')) return null
        val value = stored(core, key(ref)) ?: return null
        return runCatching { Uri.parse(value) }.getOrNull()
    }

    suspend fun release(context: Context, core: CentraidCore, ref: String, remember: Boolean = true): Boolean {
        if (!ref.startsWith("folder-") || ref.contains('/')) return false
        return ownershipLock.withLock {
            val index = ownershipIndex(context)
            val owners = index.load()
            val ownedUri = owners.entries.firstOrNull { ref in it.value }?.key
            val local = if (remember) resolve(core, ref) else null
            val uri = local ?: ownedUri?.let(Uri::parse)
            if (uri == null) return@withLock true // A completed release can safely be replayed.

            // Never derive the history of this vault from the app-wide owner index.
            // A failed hint must not prevent the actual release.
            if (local != null) {
                val history = DevicePut(key = historyKey(local), value_ = ref)
                core.call(Envelope(request = Request(device = DeviceRequest(put = history))))
            }
            val deleted = effectAttempt {
                core.call(Envelope(request = Request(device = DeviceRequest(delete = DeviceDelete(key(ref))))))
            }.getOrNull() is org.centraid.core.CoreOutcome.Answered
            // A rejected pick has no live origin. Release its OS access even if
            // the original vault has already closed and cannot erase the URI.
            if (!deleted && remember) return@withLock false

            val uriKey = uri.toString()
            val released = index.withoutOwner(owners, uriKey, ref)
            if (ownedUri != null && runCatching { index.save(released.owners) }.isFailure) return@withLock false
            if (!released.revokeUri) return@withLock deleted
            try {
                context.contentResolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                deleted
            } catch (_: Exception) {
                false
            }
        }
    }

}

internal fun devicePutAcknowledged(result: org.centraid.core.CoreOutcome<Envelope>): Boolean =
    result is org.centraid.core.CoreOutcome.Answered && result.value.response?.device != null

/** App-wide bookkeeping only; folder traversal still uses the current vault's refs from the core. */
internal class UriGrantOwnershipIndex(private val file: File) {
    fun load(): Map<String, Set<String>> {
        if (!file.exists()) return emptyMap()
        val root = JSONObject(file.readText(Charsets.UTF_8))
        require(root.optInt("version", -1) == 1) { "unsupported folder grant index version" }
        val encoded = root.optJSONObject("owners") ?: throw IllegalStateException("invalid folder grant index")
        return buildMap {
            val keys = encoded.keys()
            while (keys.hasNext()) {
                val uri = keys.next()
                val refs = encoded.optJSONArray(uri) ?: throw IllegalStateException("invalid folder grant owners")
                put(uri, buildSet { for (index in 0 until refs.length()) add(refs.getString(index)) })
            }
        }
    }

    fun addOwner(owners: Map<String, Set<String>>, uri: String, ref: String): Map<String, Set<String>> =
        owners + (uri to (owners[uri].orEmpty() + ref))

    fun withoutOwner(owners: Map<String, Set<String>>, uri: String, ref: String): FolderGrantRelease {
        val remaining = owners[uri].orEmpty() - ref
        val updated = if (remaining.isEmpty()) owners - uri else owners + (uri to remaining)
        return FolderGrantRelease(updated, revokeUri = remaining.isEmpty())
    }

    fun save(owners: Map<String, Set<String>>) {
        val directory = file.parentFile ?: throw IllegalStateException("folder grant index has no parent")
        if (!directory.exists() && !directory.mkdirs()) throw IllegalStateException("cannot create folder grant index directory")
        val encoded = JSONObject().put("version", 1).put("owners", JSONObject().apply {
            owners.toSortedMap().forEach { (uri, refs) ->
                put(uri, JSONArray().also { values -> refs.sorted().forEach(values::put) })
            }
        }).toString().toByteArray(Charsets.UTF_8)
        val temporary = File(directory, "${file.name}.tmp")
        try {
            FileOutputStream(temporary).use { stream ->
                stream.write(encoded)
                stream.fd.sync()
            }
            if (!temporary.renameTo(file)) throw IllegalStateException("cannot publish folder grant index")
        } finally {
            temporary.delete()
        }
    }
}

internal data class FolderGrantRelease(val owners: Map<String, Set<String>>, val revokeUri: Boolean)


internal typealias PhoneStoreQuery = (
    android.net.Uri,
    Array<String>,
    String?,
    Array<String>?,
    String?,
) -> Cursor?

internal fun <T : Any> T?.requireStoreRead(): T =
    this ?: throw IllegalStateException("phone store query failed")

/**
 * The vault's name for each contact photo, under the SHA-256 of the same bytes. Android has no
 * BLAKE3, so only the core can say it, once; a wrong or lost entry only costs one staging.
 */
internal class HeldContactPhotos(private val known: Map<String, String>) {
    val seen = linkedMapOf<String, String>()

    suspend fun stage(
        bytes: ByteArray,
        door: suspend (heldHash: String, read: suspend (max: Int) -> ByteArray) -> Stage.Outcome,
    ): Pair<String, Long>? {
        val key = MessageDigest.getInstance("SHA-256").digest(bytes).toByteString().hex()
        var offset = 0
        val staged = door(seen[key] ?: known[key].orEmpty()) { max ->
            val end = minOf(offset + max, bytes.size)
            bytes.copyOfRange(offset, end).also { offset = end }
        }
        return when (staged) {
            is Stage.Outcome.Staged -> {
                seen[key] = staged.handle.content_hash
                staged.handle.content_hash to staged.handle.byte_size
            }
            is Stage.Outcome.Refused -> null
        }
    }

    companion object {
        const val FILE = "follow-contact-photos"
    }
}
