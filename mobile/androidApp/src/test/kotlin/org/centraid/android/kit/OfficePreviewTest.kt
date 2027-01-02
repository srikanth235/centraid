package org.centraid.android.kit

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ContextWrapper
import android.content.Intent
import centraid.core.v1.ShellPreviewFile
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.runBlocking
import org.centraid.android.session.ShareCopyCache
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class OfficePreviewTest {
    @get:Rule val folder = TemporaryFolder()
    private val prefix = "application/vnd.openxmlformats-officedocument."
    private val word = prefix + "wordprocessingml.document"
    private val rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"

    private fun office(vararg parts: Pair<String, String>): File {
        val file = folder.newFile()
        ZipOutputStream(file.outputStream()).use { zip ->
            for ((name, body) in parts) {
                zip.putNextEntry(ZipEntry(name))
                zip.write(body.toByteArray())
                zip.closeEntry()
            }
        }
        return file
    }

    @Test
    fun wordRunsJoinAndLongPreviewsAreBounded() {
        val doc = office("word/document.xml" to """<w:body xmlns:w="word"><w:p><w:r><w:t>Park &amp; </w:t></w:r><w:r><w:t>Ride</w:t></w:r></w:p><w:p><w:t>Lisbon</w:t></w:p></w:body>""")
        assertEquals(OfficeText("Park & Ride\nLisbon", false), readOfficeText(doc, word))
        val large = office("word/document.xml" to "<p><t>${"a".repeat(70_000)}</t></p>")
        assertEquals(OfficeText("a".repeat(65536), true), readOfficeText(large, word))
    }

    @Test
    fun sheetsResolveSharedStringsAndInlineCellsWithoutReadingHiddenSheets() {
        val book = office(
            "xl/workbook.xml" to """<book xmlns:r="$rel"><sheet name="Trip" r:id="a"/><sheet name="Private" r:id="b" state="hidden"/></book>""",
            "xl/_rels/workbook.xml.rels" to """<Relationships><Relationship Id="a" Target="/xl/worksheets/sheet1.xml"/><Relationship Id="b" Target="worksheets/sheet2.xml"/></Relationships>""",
            "xl/sharedStrings.xml" to "<sst><si><t>Train</t></si></sst>",
            "xl/worksheets/sheet1.xml" to """<sheet><row><c r="A1" t="s"><v>0</v></c><c r="B1"><v>23.50</v></c></row><row><c t="inlineStr"><is><t>Airport</t></is></c></row></sheet>""",
            "xl/worksheets/sheet2.xml" to "<sheet><row><c><v>Hidden</v></c></row></sheet>",
        )
        assertEquals("Trip\nTrain\t23.50\nAirport", readOfficeText(book, prefix + "spreadsheetml.sheet")?.text)
    }

    @Test
    fun followsPresentationOrderAndIgnoresExternalRelationships() {
        val slides = office(
            "ppt/presentation.xml" to """<show xmlns:r="$rel"><sldId id="1" r:id="b"/><sldId id="2" r:id="a"/><sldId r:id="x"/></show>""",
            "ppt/_rels/presentation.xml.rels" to """<Relationships><Relationship Id="a" Target="slides/slide1.xml"/><Relationship Id="b" Target="slides/slide2.xml"/><Relationship Id="x" TargetMode="External" Target="http://example.invalid/slides.xml"/></Relationships>""",
            "ppt/slides/slide1.xml" to "<p><t>Second</t></p>",
            "ppt/slides/slide2.xml" to "<p><t>First</t></p>",
        )
        assertEquals("First\n\nSecond", readOfficeText(slides, prefix + "presentationml.presentation")?.text)
    }

    @Test
    fun skipsHiddenRowsAndColumnsWithoutShiftingVisibleCells() {
        val book = office(
            "xl/workbook.xml" to """<book xmlns:r="$rel"><sheet name="Trip" r:id="a"/></book>""",
            "xl/_rels/workbook.xml.rels" to """<Relationships><Relationship Id="a" Target="worksheets/sheet1.xml"/></Relationships>""",
            "xl/worksheets/sheet1.xml" to """
                <worksheet><cols><col min="2" max="3" hidden="1"/></cols><sheetData>
                <row><c r="A1"><v>Train</v></c><c t="s"><v>999</v></c><c><v>Private</v></c><c r="D1"><v>23.50</v></c></row>
                <row hidden="true"><c><v>Hidden</v></c></row>
                <row hidden="1"><c><v>Private</v></c></row>
                <row><c r="A4"><v>Airport</v></c><c r="E4"><v>Stop</v></c></row>
                </sheetData></worksheet>
            """.trimIndent(),
        )
        assertEquals("Trip\nTrain\t23.50\nAirport\t\tStop", readOfficeText(book, prefix + "spreadsheetml.sheet")?.text)
    }

    @Test
    fun skipsHiddenSlidesWithoutExtraPageBreaks() {
        val slides = office(
            "ppt/presentation.xml" to """<show xmlns:r="$rel"><sldId r:id="a"/><sldId r:id="b"/><sldId r:id="c"/><sldId r:id="d"/></show>""",
            "ppt/_rels/presentation.xml.rels" to """
                <Relationships>
                  <Relationship Id="a" Target="slides/a.xml"/><Relationship Id="b" Target="slides/b.xml"/>
                  <Relationship Id="c" Target="slides/c.xml"/><Relationship Id="d" Target="slides/d.xml"/>
                </Relationships>
            """.trimIndent(),
            "ppt/slides/a.xml" to "<sld><p><t>First</t></p></sld>",
            "ppt/slides/b.xml" to """<sld show="false"><p><t>Private</t></p></sld>""",
            "ppt/slides/c.xml" to """<sld show="0"><p><t>Hidden</t></p></sld>""",
            "ppt/slides/d.xml" to """<sld show="1"><p><t>Last</t></p></sld>""",
        )
        assertEquals("First\n\nLast", readOfficeText(slides, prefix + "presentationml.presentation")?.text)
    }

    @Test
    fun legacyBrokenOversizedOrEntityDocumentsOfferOnlyOpenWith() {
        val doc = office("word/document.xml" to "<p><t>Word</t></p>")
        assertNull(readOfficeText(doc, "application/msword"))
        assertNull(readOfficeText(folder.newFile(), word))
        assertNull(readOfficeText(office("word/document.xml" to "A".repeat(8 * 1024 * 1024 + 1)), word))
        val external = office("word/document.xml" to """<!DOCTYPE t [<!ENTITY sample "Secret">]><t>&sample;</t>""")
        assertNull(readOfficeText(external, word))
    }

    @Test
    fun backgroundSweepKeepsAnOpeningCopyButStaleOrCancelledRequestsNeverLaunch() = runBlocking {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val context = object : ContextWrapper(activity) {
            override fun startActivity(intent: Intent) { throw AssertionError("A stale request launched a viewer") }
        }
        val source = folder.newFile().apply { writeText("Original") }
        val request = ShellPreviewFile(path = source.path, media_type = word, name = "Work.docx")
        val cache = File(context.cacheDir, "shared-copies")
        val stale = openOfficeCopy(context, request) {
            ShareCopyCache.sweep(context)
            assertTrue(cache.walkTopDown().any { it.isFile && it.readText() == "Original" })
            false
        }
        assertEquals(KitWords.OFFICE_FAILED, stale)
        assertTrue(cache.listFiles().isNullOrEmpty())
        val missing = openOfficeCopy(context, request) {
            ShareCopyCache.sweep(context, clearRetained = true)
            true
        }
        assertEquals(KitWords.OFFICE_FAILED, missing)
        try {
            openOfficeCopy(context, request) { throw CancellationException() }
            throw AssertionError("Opening swallowed cancellation")
        } catch (_: CancellationException) {
            assertTrue(cache.listFiles().isNullOrEmpty())
        }
        assertEquals("Original", source.readText())
    }

    @Test
    fun viewerGetsAnIsolatedReadOnlyCopyAndMissingViewersLeaveNoCopy() = runBlocking {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val file = folder.newFile().apply { writeText("Original") }
        val request = ShellPreviewFile(path = file.path, media_type = word, name = "Work.docx")
        val cache = File(activity.cacheDir, "shared-copies")
        val context = object : ContextWrapper(activity) {
            var sent: Intent? = null
            override fun startActivity(intent: Intent) {
                if (sent != null) throw ActivityNotFoundException()
                sent = intent
            }
        }
        assertNull(openOfficeCopy(context, request))
        val sent = requireNotNull(context.sent)
        assertEquals(Intent.ACTION_VIEW, sent.action)
        assertEquals(word, sent.type)
        assertEquals("content", sent.data?.scheme)
        assertTrue(sent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION != 0)
        assertFalse(sent.flags and Intent.FLAG_GRANT_WRITE_URI_PERMISSION != 0)
        val copy = cache.walkTopDown().single { it.isFile }
        assertEquals("Work.docx", copy.name)
        assertEquals("Original", copy.readText())
        ShareCopyCache.sweep(context, clearRetained = true)
        assertEquals(KitWords.OFFICE_MISSING, openOfficeCopy(context, request))
        assertTrue(cache.listFiles().isNullOrEmpty())
        assertEquals("Original", file.readText())
    }
}
