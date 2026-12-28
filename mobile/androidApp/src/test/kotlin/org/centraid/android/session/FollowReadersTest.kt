package org.centraid.android.session

import okio.ByteString
import org.centraid.core.CoreOutcome
import centraid.core.v1.StageResponse
import centraid.core.v1.StageRequest
import centraid.core.v1.StageHandle
import centraid.core.v1.StageBegun
import android.database.ContentObserver
import android.database.MatrixCursor
import android.net.Uri
import android.provider.ContactsContract
import android.provider.CalendarContract
import centraid.core.v1.DeviceResponse
import centraid.core.v1.Envelope
import centraid.core.v1.Response
import centraid.core.v1.ShellStoreRead
import java.io.File
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.rules.TemporaryFolder
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FollowReadersTest {
    @get:Rule val temporary = TemporaryFolder()

    @Test
    fun failedWatchAndSessionCloseReleaseRegistrationsAndIgnoreLateCallbacks() {
        val first = Uri.parse("content://example/first")
        val denied = Uri.parse("content://example/denied")
        val registered = mutableSetOf<ContentObserver>()
        val watches = PhoneWatches(
            register = { uri, observer ->
                if (uri == denied) throw SecurityException()
                registered.add(observer)
            },
            unregister = { registered.remove(it) },
        )
        var changes = 0
        assertThrows(SecurityException::class.java) {
            watches.start("files", listOf(first, denied)) { changes++ }
        }
        assertTrue(registered.isEmpty())
        assertTrue(watches.start("files", listOf(first)) { changes++ })
        val observer = registered.single()
        observer.onChange(false)
        watches.close()
        observer.onChange(false)
        assertEquals(1, changes)
        assertFalse(watches.start("files", listOf(first)) { changes++ })
        assertTrue(registered.isEmpty())
    }

    @Test
    fun independentFolderWatchesKeepHealthyPeersAndReleaseThemOnStop() {
        val first = Uri.parse("content://example/first")
        val second = Uri.parse("content://example/second")
        val denied = Uri.parse("content://example/denied")
        val registered = mutableMapOf<Uri, ContentObserver>()
        val watches = PhoneWatches(
            register = { uri, observer ->
                if (uri == denied) throw SecurityException()
                registered[uri] = observer
            },
            unregister = { observer -> registered.entries.removeAll { it.value === observer } },
        )
        var changes = 0
        for (index in 0..2) {
            val roots = mutableListOf(first, second).apply { add(index, denied) }
            assertTrue(watches.start("files", roots, independent = true) { changes++ })
            assertEquals(setOf(first, second), registered.keys)
            val observer = registered.getValue(first)
            observer.onChange(false)
            watches.remove("files")
            assertTrue(registered.isEmpty())
            observer.onChange(false)
        }
        assertEquals(3, changes)
        assertFalse(watches.start("files", listOf(denied), independent = true) { changes++ })
        assertTrue(registered.isEmpty())
    }

    @Test
    fun failedStoreQueryCannotBecomeAnEmptyCompleteSnapshot() {
        assertThrows(IllegalStateException::class.java) {
            (null as List<String>?).requireStoreRead()
        }
    }

    @Test
    fun aSuccessfulEmptyReadRemainsAnEmptyRead() {
        assertEquals(emptyList<String>(), emptyList<String>().requireStoreRead())
    }

    @Test
    fun emptyDevicePutResponseAcknowledgesTheWriteWithoutAGetFoundFlag() {
        val putAck = org.centraid.core.CoreOutcome.Answered(
            Envelope(response = Response(device = DeviceResponse())),
        )
        assertTrue(devicePutAcknowledged(putAck))
        assertFalse(
            devicePutAcknowledged(
                org.centraid.core.CoreOutcome.Answered(Envelope(response = Response())),
            ),
        )
        assertFalse(devicePutAcknowledged(org.centraid.core.CoreOutcome.Failed(org.centraid.core.CoreFailure.Closed)))
    }

    @Test
    fun recurringCalendarRowsWithNullEndUseProviderDuration() {
        val start = 1_793_520_000_000L
        assertEquals(start + 3_600_000L, FollowReaders.calendarEventEnd(start, null, "PT1H"))
        assertEquals(start + 7L * 24 * 60 * 60 * 1000, FollowReaders.calendarEventEnd(start, null, "P1W"))
        assertEquals(start, FollowReaders.calendarEventEnd(start, null, null))
        assertEquals(start, FollowReaders.calendarEventEnd(start, start - 1, "broken"))
    }

    @Test
    fun recurringProviderRowUsesDurationWhenDtendIsNull() {
        val start = System.currentTimeMillis()
        val query: PhoneStoreQuery = { uri, projection, _, _, _ ->
            when {
                uri == CalendarContract.Calendars.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(3L, "Work", "local", "member", "work-calendar", null))
                }
                uri == CalendarContract.Events.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(
                        arrayOf<Any?>(
                            19L, "Standup", start, null, "PT1H", "UTC", 0,
                            "", "", "FREQ=WEEKLY", CalendarContract.Events.AVAILABILITY_BUSY, "event-19", 0, null,
                            0, CalendarContract.Events.STATUS_CONFIRMED, null, null, null, null, "sync-19",
                        ),
                    )
                }
                uri.toString().startsWith(CalendarContract.Instances.CONTENT_URI.toString()) -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(19L, start))
                }
                else -> error("Unexpected Calendar provider URI: $uri")
            }
        }
        val snapshot = JSONObject(
            FollowReaders.calendar(
                RuntimeEnvironment.getApplication(),
                ShellStoreRead(days_back = 30, days_on = 60),
                ZoneId.of("UTC"),
                query,
            ),
        ).getJSONArray("snapshots").getJSONObject(0)
        val fields = snapshot.getJSONArray("records").getJSONObject(0).getJSONObject("fields")
        val expectedEnd = Instant.ofEpochMilli(start + 3_600_000L)
            .atZone(ZoneId.of("UTC")).toLocalDateTime().format(DateTimeFormatter.ISO_LOCAL_DATE_TIME)

        assertEquals(expectedEnd, fields.getString("ends"))
        assertEquals("FREQ=WEEKLY", fields.getString("rule"))
        assertEquals(1, fields.getJSONObject("overrides").getJSONArray("shown").length())
    }

    @Test
    fun aUidResolvesToItsCalendarRowOrToNothing() {
        val found: PhoneStoreQuery = { _, projection, _, args, _ ->
            MatrixCursor(projection).apply { if (args?.firstOrNull() == "event-7") addRow(arrayOf<Any?>(7L)) }
        }
        assertEquals(7L, calendarRowOf(found, "event-7"))
        assertEquals(null, calendarRowOf(found, "gone"))
        assertEquals(null, calendarRowOf({ _, _, _, _, _ -> throw SecurityException("no READ_CALENDAR") }, "event-7"))
    }

    @Test
    fun anInvitedEventStatesItsGuestsAndMarksTheOrganizer() {
        val start = System.currentTimeMillis()
        val query: PhoneStoreQuery = { uri, projection, _, _, _ ->
            when (uri) {
                CalendarContract.Calendars.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(3L, "Work", "local", "member", "work-calendar", 0xFF266FC4.toInt()))
                }
                CalendarContract.Events.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(
                        arrayOf<Any?>(
                            7L, "Review", start, start + 3_600_000L, null, "UTC", 0,
                            "Join at https://meet.google.com/abc-defg-hij", "", null,
                            CalendarContract.Events.AVAILABILITY_TENTATIVE, "event-7", 1, "alex@example.com",
                            1, CalendarContract.Events.STATUS_TENTATIVE, null, null, null, null, null,
                        ),
                    )
                }
                CalendarContract.Reminders.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(7L, 15))
                    addRow(arrayOf<Any?>(7L, 60))
                }
                CalendarContract.Attendees.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(7L, "Alex", "alex@example.com", CalendarContract.Attendees.ATTENDEE_STATUS_ACCEPTED, CalendarContract.Attendees.RELATIONSHIP_NONE, CalendarContract.Attendees.TYPE_REQUIRED))
                    addRow(arrayOf<Any?>(7L, "Me", "me@example.com", CalendarContract.Attendees.ATTENDEE_STATUS_INVITED, CalendarContract.Attendees.RELATIONSHIP_ATTENDEE, CalendarContract.Attendees.TYPE_OPTIONAL))
                }
                else -> error("Unexpected Calendar provider URI: $uri")
            }
        }
        val snapshot = JSONObject(
            FollowReaders.calendar(
                RuntimeEnvironment.getApplication(),
                ShellStoreRead(days_back = 30, days_on = 60),
                ZoneId.of("UTC"),
                query,
            ),
        ).getJSONArray("snapshots").getJSONObject(0)
        assertTrue(snapshot.getJSONObject("origin").has("color"))
        val fields = snapshot.getJSONArray("records").getJSONObject(0).getJSONObject("fields")
        assertEquals("tentative", fields.getString("availability"))
        assertEquals("tentative", fields.getString("status"))
        assertEquals("https://meet.google.com/abc-defg-hij", fields.getString("conference_url"))
        assertEquals(listOf(15, 60), (0 until fields.getJSONArray("reminders").length()).map { fields.getJSONArray("reminders").getInt(it) })
        val guests = fields.getJSONArray("attendees")

        assertEquals(2, guests.length())
        assertEquals("accepted", guests.getJSONObject(0).getString("state"))
        assertEquals("required", guests.getJSONObject(0).getString("role"))
        assertEquals(true, guests.getJSONObject(0).optBoolean("organizer"))
        assertEquals("needs-action", guests.getJSONObject(1).getString("state"))
        assertEquals("optional", guests.getJSONObject(1).getString("role"))
        assertEquals(false, guests.getJSONObject(1).has("organizer"))
    }

    @Test
    fun aCalendarReadsRemindersAndGuestsOnceHoweverManyEventsHaveThem() {
        val start = System.currentTimeMillis()
        val asked = mutableListOf<android.net.Uri>()
        val query: PhoneStoreQuery = { uri, projection, _, _, _ ->
            asked += uri
            MatrixCursor(projection).apply {
                when (uri) {
                    CalendarContract.Calendars.CONTENT_URI ->
                        addRow(arrayOf<Any?>(3L, "Work", "local", "member", "work-calendar", null))
                    CalendarContract.Events.CONTENT_URI -> (1L..3L).forEach {
                        addRow(
                            arrayOf<Any?>(
                                it, "Event $it", start, start + 3_600_000L, null, "UTC", 0, "", "", null,
                                CalendarContract.Events.AVAILABILITY_BUSY, "event-$it", 1, "alex@example.com",
                                1, CalendarContract.Events.STATUS_CONFIRMED, null, null, null, null, null,
                            ),
                        )
                    }
                    CalendarContract.Reminders.CONTENT_URI -> {
                        addRow(arrayOf<Any?>(2L, 30))
                        addRow(arrayOf<Any?>(1L, 15))
                        addRow(arrayOf<Any?>(2L, 5))
                    }
                    CalendarContract.Attendees.CONTENT_URI -> (1L..3L).forEach {
                        addRow(arrayOf<Any?>(it, "Alex", "alex@example.com", 1, 0, 1))
                    }
                    else -> error("Unexpected Calendar provider URI: $uri")
                }
            }
        }

        val records = JSONObject(
            FollowReaders.calendar(
                RuntimeEnvironment.getApplication(),
                ShellStoreRead(days_back = 30, days_on = 60),
                ZoneId.of("UTC"),
                query,
            ),
        ).getJSONArray("snapshots").getJSONObject(0).getJSONArray("records")

        assertEquals(1, asked.count { it == CalendarContract.Reminders.CONTENT_URI })
        assertEquals(1, asked.count { it == CalendarContract.Attendees.CONTENT_URI })
        val fields = (0..2).map { records.getJSONObject(it).getJSONObject("fields") }
        assertEquals(listOf("[15]", "[5,30]", "[]"), fields.map { it.getJSONArray("reminders").toString() })
        assertTrue(fields.all { it.getJSONArray("attendees").getJSONObject(0).getBoolean("organizer") })
    }

    @Test
    fun onlyTheExactGoogleContactsBirthdaysCalendarIsExcluded() {
        val query: PhoneStoreQuery = { uri, projection, _, _, _ ->
            when (uri) {
                CalendarContract.Calendars.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(1L, "Birthdays", "com.google", "member@gmail.com", "addressbook#contacts@group.v.calendar.google.com", null))
                    addRow(arrayOf<Any?>(2L, "Holidays", "com.google", "member@gmail.com", "en.uk#holiday@group.v.calendar.google.com", null))
                    addRow(arrayOf<Any?>(3L, "Team", "com.google", "team@example.com", "team-calendar", null))
                    addRow(arrayOf<Any?>(4L, "Local", "LOCAL", "member", "addressbook#contacts@group.v.calendar.google.com", null))
                }
                CalendarContract.Events.CONTENT_URI -> MatrixCursor(projection)
                else -> error("Unexpected Calendar provider URI: $uri")
            }
        }

        val snapshots = JSONObject(
            FollowReaders.calendar(
                RuntimeEnvironment.getApplication(),
                ShellStoreRead(days_back = 30, days_on = 60),
                ZoneId.of("UTC"),
                query,
            ),
        ).getJSONArray("snapshots")

        assertEquals(3, snapshots.length())
        assertEquals("Holidays", snapshots.getJSONObject(0).getJSONObject("origin").getString("label"))
        assertEquals("Team", snapshots.getJSONObject(1).getJSONObject("origin").getString("label"))
        assertEquals("Local", snapshots.getJSONObject(2).getJSONObject("origin").getString("label"))
    }

    @Test
    fun calendarOverridesSeparateMovedAndCancelledOccurrences() {
        val start = System.currentTimeMillis()
        val secondOccurrence = start + 86_400_000L
        val thirdOccurrence = start + 172_800_000L
        val query: PhoneStoreQuery = { uri, projection, _, _, _ ->
            when {
                uri == CalendarContract.Calendars.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(5L, "Calendar", "local", "member", "cal-5", 0xFFBB365C.toInt()))
                }
                uri == CalendarContract.Events.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(
                        100L, "Sync", start, start + 1_800_000L, null, "UTC", 0,
                        "", "", "FREQ=DAILY", CalendarContract.Events.AVAILABILITY_BUSY, "uid-100", 0, null,
                        0, CalendarContract.Events.STATUS_CONFIRMED, null, null, null, null, "sync-100",
                    ))
                    addRow(arrayOf<Any?>(
                        101L, "Sync Moved", secondOccurrence + 3_600_000L, secondOccurrence + 5_400_000L, null, "UTC", 0,
                        "", "Room 2", null, CalendarContract.Events.AVAILABILITY_BUSY, null, 0, null,
                        0, CalendarContract.Events.STATUS_CONFIRMED, "https://zoom.us/j/123", 100L, "sync-100", secondOccurrence, null,
                    ))
                    addRow(arrayOf<Any?>(
                        102L, "Sync", thirdOccurrence, thirdOccurrence + 1_800_000L, null, "UTC", 0,
                        "", "", null, CalendarContract.Events.AVAILABILITY_BUSY, null, 0, null,
                        0, CalendarContract.Events.STATUS_CANCELED, null, 100L, "sync-100", thirdOccurrence, null,
                    ))
                }
                uri.toString().startsWith(CalendarContract.Instances.CONTENT_URI.toString()) -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(100L, start))
                    addRow(arrayOf<Any?>(100L, secondOccurrence))
                    addRow(arrayOf<Any?>(100L, thirdOccurrence))
                }
                else -> error("Unexpected Calendar provider URI: $uri")
            }
        }
        val fields = JSONObject(
            FollowReaders.calendar(
                RuntimeEnvironment.getApplication(),
                ShellStoreRead(days_back = 30, days_on = 60),
                ZoneId.of("UTC"),
                query,
            ),
        ).getJSONArray("snapshots").getJSONObject(0).getJSONArray("records").getJSONObject(0).getJSONObject("fields")
        val overrides = fields.getJSONObject("overrides")
        assertEquals(1, overrides.getJSONArray("shown").length())
        assertEquals(1, overrides.getJSONArray("moved").length())
        assertEquals("Sync Moved", overrides.getJSONArray("moved").getJSONObject(0).getString("title"))
        assertEquals("https://zoom.us/j/123", overrides.getJSONArray("moved").getJSONObject(0).getString("url"))
    }

    @Test
    fun clearedAndroidContactScalarsAreExplicitNullAndNamesKeepAValidFormAndTitle() {
        val before = JSONObject(FollowReaders.contacts(RuntimeEnvironment.getApplication(), contactsQuery(includeGraceDetails = true)))
        val after = JSONObject(FollowReaders.contacts(RuntimeEnvironment.getApplication(), contactsQuery(includeGraceDetails = false)))
        val beforeRecords = before.getJSONArray("records")
        val afterRecords = after.getJSONArray("records")
        val graceBefore = beforeRecords.getJSONObject(0).getJSONObject("fields")
        val graceAfter = afterRecords.getJSONObject(0).getJSONObject("fields")
        val organization = afterRecords.getJSONObject(1).getJSONObject("fields")

        assertEquals("person", graceBefore.getString("form"))
        assertEquals("Grace Hopper", graceBefore.getString("title"))
        for (field in listOf("sort_name", "prefix", "given", "middle", "family", "suffix", "phonetic", "nickname", "org", "role", "department", "notes")) {
            assertTrue("initial contact should contain $field", graceBefore.has(field))
            assertTrue("cleared contact must send JSON null for $field", graceAfter.has(field))
            assertTrue("cleared contact must not retain $field", graceAfter.isNull(field))
        }
        assertEquals("Rear Admiral", graceBefore.getString("prefix"))
        assertEquals("Brewster", graceBefore.getString("middle"))
        assertEquals("PhD", graceBefore.getString("suffix"))
        assertEquals("US Navy", graceBefore.getString("org"))
        assertEquals("Commander", graceBefore.getString("role"))
        assertEquals("Systems", graceBefore.getString("department"))
        assertEquals("COBOL pioneer", graceBefore.getString("notes"))
        assertEquals(true, graceBefore.getBoolean("starred"))
        assertEquals(false, graceAfter.getBoolean("starred"))
        assertEquals(1, graceBefore.getJSONArray("orgs").length())
        assertEquals("Systems", graceBefore.getJSONArray("orgs").getJSONObject(0).getString("department"))
        assertEquals("Engineering", graceBefore.getJSONArray("lists").getString(0))
        assertEquals(1, graceBefore.getJSONArray("relationships").length())
        assertEquals("friend", graceBefore.getJSONArray("relationships").getJSONObject(0).getString("kind"))

        val points = graceBefore.getJSONArray("points")
        assertEquals("url", points.getJSONObject(0).getString("kind"))
        assertEquals("https://navy.example", points.getJSONObject(0).getString("value"))
        assertEquals("im", points.getJSONObject(1).getString("kind"))

        val dates = graceBefore.getJSONArray("dates")
        assertEquals("other", dates.getJSONObject(0).getString("kind"))
        assertEquals("Commissioning", dates.getJSONObject(0).getString("label"))

        assertEquals("person", graceAfter.getString("form"))
        assertEquals("Grace Hopper", graceAfter.getString("title"))
        assertEquals("org", organization.getString("form"))
        assertEquals("US Navy", organization.getString("title"))
    }

    @Test
    fun aContactWithNoNameIsTitledByWhatReachesItAndNeverFailsTheRead() {
        val context = RuntimeEnvironment.getApplication()

        val records = JSONObject(FollowReaders.contacts(context, namelessContactsQuery()))
            .getJSONArray("records")

        assertEquals(
            listOf("Ada", "+1 555 0100", "grace@example.test", ""),
            (0 until records.length()).map { records.getJSONObject(it).getJSONObject("fields").getString("title") },
        )
    }

    @Test
    fun aPhotoThatCannotBeStagedIsLeftOutAndNoPhotoIsSaidAsNull() = runBlocking {
        val context = RuntimeEnvironment.getApplication()

        val records = JSONObject(FollowReaders.contacts(context, namelessContactsQuery()) { _, _ -> null })
            .getJSONArray("records")

        assertFalse(records.getJSONObject(0).getJSONObject("fields").has("avatar"))
        assertTrue(records.getJSONObject(1).getJSONObject("fields").isNull("avatar"))
        assertTrue(records.getJSONObject(1).getJSONObject("fields").has("avatar"))
    }

    @Test
    fun anUnchangedContactPhotoIsOneCoreCallAndItsSizeIsSaidOnTheRecord() = runBlocking {
        val context = RuntimeEnvironment.getApplication()
        val door = HeldPhotoDoor()
        var photos = HeldContactPhotos(emptyMap())
        suspend fun pass(bytes: ByteArray): JSONObject {
            photos = HeldContactPhotos(photos.seen)
            val snapshot = FollowReaders.contacts(context, namelessContactsQuery()) { _, _ ->
                photos.stage(bytes) { heldHash, read ->
                    Stage.stage(door::send, "image/jpeg", bytes.size.toLong(), heldHash = heldHash, read = read)
                }
            }
            return JSONObject(snapshot).getJSONArray("records").getJSONObject(0)
        }

        val first = pass(byteArrayOf(1, 2, 3))
        assertEquals(listOf("begin", "chunk", "end"), door.taken())
        assertEquals(3L, first.getLong("size"))
        assertFalse(first.getJSONObject("fields").has("avatar_size"))

        val again = pass(byteArrayOf(1, 2, 3))
        assertEquals(listOf("begin"), door.taken())
        assertEquals(first.toString(), again.toString())

        pass(byteArrayOf(4, 5, 6))
        assertEquals(listOf("begin", "chunk", "end"), door.taken())

        door.held.clear()
        pass(byteArrayOf(4, 5, 6))
        assertEquals(listOf("begin", "chunk", "end"), door.taken())
    }

    private class HeldPhotoDoor {
        val held = mutableSetOf<ByteString>()
        private val calls = mutableListOf<String>()
        private var payload = ByteArray(0)
        private var minted = 0

        fun taken(): List<String> = calls.toList().also { calls.clear() }

        @Suppress("RedundantSuspendModifier")
        suspend fun send(request: StageRequest): CoreOutcome<Envelope> {
            val answer = when {
                request.begin != null -> {
                    calls += "begin"
                    val asked = request.begin!!.held_hash
                    if (asked in held) {
                        StageResponse(handle = StageHandle(content_hash = asked.hex(), byte_size = request.begin!!.byte_size))
                    } else {
                        payload = ByteArray(0)
                        StageResponse(begun = StageBegun(staging_id = "s", chunk_bytes = 64))
                    }
                }
                request.chunk != null -> {
                    calls += "chunk"
                    payload += request.chunk!!.payload.toByteArray()
                    StageResponse()
                }
                else -> {
                    calls += "end"
                    val named = ByteString.of(*ByteArray(32) { (++minted).toByte() })
                    held += named
                    StageResponse(handle = StageHandle(content_hash = named.hex(), byte_size = payload.size.toLong()))
                }
            }
            return CoreOutcome.Answered(Envelope(response = Response(stage = answer)))
        }
    }

    private fun namelessContactsQuery(): PhoneStoreQuery = { uri, projection, _, _, _ ->
        when (uri) {
            ContactsContract.Contacts.CONTENT_URI -> MatrixCursor(projection).apply {
                addRow(arrayOf<Any?>(1L, "ada", "Ada", null, null, 0, null, 5L))
                (2L..4L).forEach { addRow(arrayOf<Any?>(it, "key-$it", null, null, null, 0, null, 0L)) }
            }
            ContactsContract.Groups.CONTENT_URI -> MatrixCursor(projection)
            ContactsContract.Data.CONTENT_URI -> MatrixCursor(projection).apply {
                fun point(id: Long, mime: String, value: String) =
                    addRow(arrayOf<Any?>(id, mime, value, null, null, null, null, null, null, null, null))
                point(2L, ContactsContract.CommonDataKinds.Email.CONTENT_ITEM_TYPE, "ada@example.test")
                point(2L, ContactsContract.CommonDataKinds.Phone.CONTENT_ITEM_TYPE, "+1 555 0100")
                point(3L, ContactsContract.CommonDataKinds.Email.CONTENT_ITEM_TYPE, "grace@example.test")
            }
            else -> error("Unexpected Contacts provider URI: $uri")
        }
    }

    @Test
    fun sniffMimeTypeDetectsMagicBytesAndPaletteMapsArgbColors() {
        assertEquals("application/pdf", FollowReaders.sniffMimeType("%PDF-1.7\n".toByteArray(), "application/octet-stream", "blob.bin"))
        assertEquals("image/png", FollowReaders.sniffMimeType(byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A), "", "pic.dat"))
        assertEquals("image/jpeg", FollowReaders.sniffMimeType(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte()), "application/octet-stream", "raw.bin"))
        assertEquals("graphite", FollowReaders.paletteColorOfArgb(0xFF808080.toInt()))
    }

    @Test
    fun releasingOneOfTwoVaultRefsKeepsTheSharedOsGrantUntilTheLastRef() {
        val uri = "content://provider/tree/shared"
        val indexFile = File(temporary.root, "grant.android.uri-owners.v1")
        val vaultAIndex = UriGrantOwnershipIndex(indexFile)
        val vaultBIndex = UriGrantOwnershipIndex(indexFile)
        val vaultA = mapOf("grant.folder-vault-a" to uri)
        val vaultB = mapOf("grant.folder-vault-b" to uri)
        vaultAIndex.save(vaultAIndex.addOwner(emptyMap(), uri, "folder-vault-a"))
        vaultBIndex.save(vaultBIndex.addOwner(vaultBIndex.load(), uri, "folder-vault-b"))

        val first = vaultAIndex.withoutOwner(vaultAIndex.load(), uri, "folder-vault-a")
        assertFalse(first.revokeUri)
        assertEquals(setOf("folder-vault-b"), first.owners[uri])
        assertEquals(uri, vaultB["grant.folder-vault-b"])
        vaultAIndex.save(first.owners)

        val last = vaultBIndex.withoutOwner(vaultBIndex.load(), uri, "folder-vault-b")
        assertTrue(last.revokeUri)
        assertFalse(last.owners.containsKey(uri))
    }

    private fun contactsQuery(includeGraceDetails: Boolean): PhoneStoreQuery = { uri, projection, selection, args, _ ->
        when (uri) {
            ContactsContract.Contacts.CONTENT_URI -> MatrixCursor(projection).apply {
                addRow(arrayOf<Any?>(
                    9L, "grace", "Grace Hopper",
                    if (includeGraceDetails) "Hopper, Grace" else null,
                    null, if (includeGraceDetails) 1 else 0, null, 0L,
                ))
                addRow(arrayOf<Any?>(10L, "navy", "", "", null, 0, null, 0L))
            }
            ContactsContract.Groups.CONTENT_URI -> MatrixCursor(projection).apply {
                addRow(arrayOf<Any?>(77L, "Engineering"))
            }
            ContactsContract.Data.CONTENT_URI -> {
                assertEquals(12, args?.size)
                assertEquals(12, selection?.count { it == '?' })
                assertTrue(args.orEmpty().contains(ContactsContract.CommonDataKinds.Nickname.CONTENT_ITEM_TYPE))
                assertTrue(args.orEmpty().contains(ContactsContract.CommonDataKinds.Relation.CONTENT_ITEM_TYPE))
                MatrixCursor(projection).apply {
                    if (includeGraceDetails) {
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE,
                            null, "Grace", "Hopper", "Rear Admiral", "Brewster", "PhD", "G", "H", "P",
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.Nickname.CONTENT_ITEM_TYPE,
                            "Amazing Grace", null, null, null, null, null, null, null, null,
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.Note.CONTENT_ITEM_TYPE,
                            "COBOL pioneer", null, null, null, null, null, null, null, null,
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE,
                            "US Navy", null, null, "Commander", "Systems", null, null, null, null,
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.Website.CONTENT_ITEM_TYPE,
                            "https://navy.example", ContactsContract.CommonDataKinds.Website.TYPE_WORK.toString(),
                            null, null, null, null, null, null, null,
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.Im.CONTENT_ITEM_TYPE,
                            "@grace", ContactsContract.CommonDataKinds.Im.TYPE_WORK.toString(), null, null,
                            ContactsContract.CommonDataKinds.Im.PROTOCOL_JABBER.toString(), null, null, null, null,
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.Event.CONTENT_ITEM_TYPE,
                            "1944-05-01", ContactsContract.CommonDataKinds.Event.TYPE_CUSTOM.toString(),
                            "Commissioning", null, null, null, null, null, null,
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.Relation.CONTENT_ITEM_TYPE,
                            "Jean Sammet", ContactsContract.CommonDataKinds.Relation.TYPE_FRIEND.toString(),
                            null, null, null, null, null, null, null,
                        ))
                        addRow(arrayOf<Any?>(
                            9L, ContactsContract.CommonDataKinds.GroupMembership.CONTENT_ITEM_TYPE,
                            "77", null, null, null, null, null, null, null, null,
                        ))
                    }
                    addRow(arrayOf<Any?>(
                        10L, ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE,
                        "US Navy", null, null, null, null, null, null, null, null,
                    ))
                }
            }
            else -> error("Unexpected Contacts provider URI: $uri")
        }
    }
}
