package dev.centraid.android.session

import android.database.MatrixCursor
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
        val putAck = dev.centraid.core.CoreOutcome.Answered(
            Envelope(response = Response(device = DeviceResponse())),
        )
        assertTrue(devicePutAcknowledged(putAck))
        assertFalse(
            devicePutAcknowledged(
                dev.centraid.core.CoreOutcome.Answered(Envelope(response = Response())),
            ),
        )
        assertFalse(devicePutAcknowledged(dev.centraid.core.CoreOutcome.Failed(dev.centraid.core.CoreFailure.Closed)))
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
            when (uri) {
                CalendarContract.Calendars.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(3L, "Work", "local", "member", "work-calendar"))
                }
                CalendarContract.Events.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(
                        arrayOf<Any?>(
                            19L, "Standup", start, null, "PT1H", "UTC", 0,
                            "", "", "FREQ=WEEKLY", CalendarContract.Events.AVAILABILITY_BUSY, "event-19", 0, null,
                        ),
                    )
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
                    addRow(arrayOf<Any?>(3L, "Work", "local", "member", "work-calendar"))
                }
                CalendarContract.Events.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(
                        arrayOf<Any?>(
                            7L, "Review", start, start + 3_600_000L, null, "UTC", 0,
                            "", "", null, CalendarContract.Events.AVAILABILITY_BUSY, "event-7", 1, "alex@example.com",
                        ),
                    )
                }
                CalendarContract.Attendees.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>("Alex", "alex@example.com", CalendarContract.Attendees.ATTENDEE_STATUS_ACCEPTED, CalendarContract.Attendees.RELATIONSHIP_NONE))
                    addRow(arrayOf<Any?>("Me", "me@example.com", CalendarContract.Attendees.ATTENDEE_STATUS_INVITED, CalendarContract.Attendees.RELATIONSHIP_ATTENDEE))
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
        val guests = snapshot.getJSONArray("records").getJSONObject(0)
            .getJSONObject("fields").getJSONArray("attendees")

        assertEquals(2, guests.length())
        assertEquals("accepted", guests.getJSONObject(0).getString("state"))
        assertEquals(true, guests.getJSONObject(0).optBoolean("organizer"))
        assertEquals("needs-action", guests.getJSONObject(1).getString("state"))
        assertEquals(false, guests.getJSONObject(1).has("organizer"))
    }

    @Test
    fun onlyTheExactGoogleContactsBirthdaysCalendarIsExcluded() {
        val query: PhoneStoreQuery = { uri, projection, _, _, _ ->
            when (uri) {
                CalendarContract.Calendars.CONTENT_URI -> MatrixCursor(projection).apply {
                    addRow(arrayOf<Any?>(1L, "Birthdays", "com.google", "member@gmail.com", "addressbook#contacts@group.v.calendar.google.com"))
                    addRow(arrayOf<Any?>(2L, "Holidays", "com.google", "member@gmail.com", "en.uk#holiday@group.v.calendar.google.com"))
                    addRow(arrayOf<Any?>(3L, "Team", "com.google", "team@example.com", "team-calendar"))
                    addRow(arrayOf<Any?>(4L, "Local", "LOCAL", "member", "addressbook#contacts@group.v.calendar.google.com"))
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
        for (field in listOf("sort_name", "given", "family", "phonetic", "nickname", "org", "role")) {
            assertTrue("initial contact should contain $field", graceBefore.has(field))
            assertTrue("cleared contact must send JSON null for $field", graceAfter.has(field))
            assertTrue("cleared contact must not retain $field", graceAfter.isNull(field))
        }
        assertEquals("person", graceAfter.getString("form"))
        assertEquals("Grace Hopper", graceAfter.getString("title"))
        assertEquals("org", organization.getString("form"))
        assertEquals("US Navy", organization.getString("title"))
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
                addRow(arrayOf<Any?>(9L, "grace", "Grace Hopper", if (includeGraceDetails) "Hopper, Grace" else null, null))
                addRow(arrayOf<Any?>(10L, "navy", "", "", null))
            }
            ContactsContract.Data.CONTENT_URI -> {
                assertEquals(8, args?.size)
                assertEquals(8, selection?.count { it == '?' })
                assertTrue(args.orEmpty().contains(ContactsContract.CommonDataKinds.Nickname.CONTENT_ITEM_TYPE))
                MatrixCursor(projection).apply {
                if (includeGraceDetails) {
                    addRow(arrayOf<Any?>(
                        9L, ContactsContract.CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE,
                        null, "Grace", "Hopper", null, null, null, "G", "H", "P",
                    ))
                    addRow(arrayOf<Any?>(
                        9L, ContactsContract.CommonDataKinds.Nickname.CONTENT_ITEM_TYPE,
                        "Amazing Grace", null, null, null, null, null, null, null, null,
                    ))
                    addRow(arrayOf<Any?>(
                        9L, ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE,
                        "US Navy", null, null, "Commander", null, null, null, null, null,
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
