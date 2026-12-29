package org.centraid.android.kit

import android.graphics.Point
import android.graphics.RectF
import android.graphics.pdf.PdfRendererPreV
import android.graphics.pdf.content.PdfPageTextContent
import android.graphics.pdf.models.selection.SelectionBoundary
import android.os.Build
import android.os.ParcelFileDescriptor
import android.os.ext.SdkExtensions
import androidx.annotation.ChecksSdkIntAtLeast
import androidx.annotation.RequiresExtension
import java.io.File
import java.text.Normalizer
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private const val WORDS_VERSION = 13

/** Whether this phone can say where words stand on a PDF's page: from Android 12 with its PDF module up to date. */
@ChecksSdkIntAtLeast(extension = Build.VERSION_CODES.S, api = WORDS_VERSION)
internal fun searchesPdfPages(): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
        SdkExtensions.getExtensionVersion(Build.VERSION_CODES.S) >= WORDS_VERSION

/** What a finger or a search touched on a page, in the page's own units from its top-left corner. */
internal data class PdfWords(val washes: List<RectF> = emptyList(), val words: String = "")

/** How tall a band is where the page has no words of its own, as on a scan. */
private const val BAND = 14f

/** How far a finger may be from the words it means. */
private const val NEAR = 10f
private const val MOST_FOUND = 500

internal fun pdfBand(fromX: Float, fromY: Float, toX: Float, toY: Float): PdfWords {
    val tall = max(BAND, abs(toY - fromY))
    val top = (fromY + toY - tall) / 2f
    return PdfWords(listOf(RectF(min(fromX, toX), top, max(fromX, toX), top + tall)))
}

/** [text] with letter case, accents and line ends aside, and where each of its letters stands in it. */
internal fun foldedWords(text: String): Pair<String, IntArray> {
    val letters = StringBuilder()
    val places = ArrayList<Int>()
    text.forEachIndexed { at, letter ->
        if (letter.isWhitespace()) {
            if (letters.isNotEmpty() && letters.last() != ' ') {
                letters.append(' ')
                places += at
            }
        } else {
            for (plain in Normalizer.normalize(letter.toString(), Normalizer.Form.NFKD)) {
                if (Character.getType(plain) == Character.NON_SPACING_MARK.toInt()) continue
                letters.append(plain.lowercaseChar())
                places += at
            }
        }
    }
    if (letters.isNotEmpty() && letters.last() == ' ') {
        letters.setLength(letters.length - 1)
        places.removeAt(places.lastIndex)
    }
    return letters.toString() to places.toIntArray()
}

/** The words of the PDFs a page is drawing from, each opened once. Called on one thread at a time. */
@RequiresExtension(extension = Build.VERSION_CODES.S, version = WORDS_VERSION)
internal class PdfWordFiles {
    private val open = HashMap<String, PdfRendererPreV>()

    fun <T> read(path: String, page: Int, use: (PdfPageWords) -> T?): T? {
        val pdf = open.getOrPut(path) {
            PdfRendererPreV(ParcelFileDescriptor.open(File(path), ParcelFileDescriptor.MODE_READ_ONLY))
        }
        return if (page in 1..pdf.pageCount) pdf.openPage(page - 1).use { use(PdfPageWords(it)) } else null
    }

    fun close() {
        open.values.forEach { runCatching { it.close() } }
        open.clear()
    }
}

/** Where words stand on one page. */
@RequiresExtension(extension = Build.VERSION_CODES.S, version = WORDS_VERSION)
internal class PdfPageWords(private val page: PdfRendererPreV.Page) {
    private val text by lazy { page.textContents.joinToString("") { it.text } }

    private fun words(found: List<PdfPageTextContent>?): PdfWords = PdfWords(
        found.orEmpty().flatMap { it.bounds }.filter { it.width() > 0.5f && it.height() > 0.5f },
        found.orEmpty().joinToString(" ") { it.text },
    )

    private fun boundary(x: Float, y: Float) = SelectionBoundary(Point(x.roundToInt(), y.roundToInt()))

    private fun words(from: Int, to: Int): PdfWords =
        words(page.selectContent(SelectionBoundary(from), SelectionBoundary(to))?.selectedTextContents)

    /** The lines of words between two points, or a plain band where there are none. */
    fun between(fromX: Float, fromY: Float, toX: Float, toY: Float): PdfWords {
        if (text.isBlank()) return pdfBand(fromX, fromY, toX, toY)
        val found = words(page.selectContent(boundary(fromX, fromY), boundary(toX, toY))?.selectedTextContents)
        val way = RectF(min(fromX, toX) - NEAR, min(fromY, toY) - NEAR, max(fromX, toX) + NEAR, max(fromY, toY) + NEAR)
        return if (found.washes.any { RectF.intersects(it, way) }) found else PdfWords()
    }

    fun word(x: Float, y: Float): PdfWords {
        val at = boundary(x, y)
        val found = words(page.selectContent(at, at)?.selectedTextContents)
        return if (found.washes.any { RectF(it).apply { inset(-NEAR, -NEAR) }.contains(x, y) }) found else PdfWords()
    }

    /** Every line of the page, for a screen reader to highlight one at a time. */
    fun lines(): List<PdfWords> {
        var at = 0
        return text.split('\n').take(MOST_FOUND).mapNotNull { line ->
            val from = at
            at += line.length + 1
            if (line.isBlank()) null else words(from, from + line.trimEnd().length).takeIf { it.washes.isNotEmpty() }
        }
    }

    /** Each place the words stand, letter case, accents and line ends aside. */
    fun find(asked: String): List<List<RectF>> {
        val whole = page.searchText(asked).map { it.bounds }.filter { it.isNotEmpty() }
        if (whole.isNotEmpty()) return whole
        val (letters, places) = foldedWords(text)
        val term = foldedWords(asked).first
        if (term.isEmpty()) return emptyList()
        val found = ArrayList<List<RectF>>()
        var at = letters.indexOf(term)
        while (at >= 0 && found.size < MOST_FOUND) {
            val washes = words(places[at], places[at + term.length - 1] + 1).washes
            if (washes.isNotEmpty()) found += washes
            at = letters.indexOf(term, at + term.length)
        }
        return found
    }
}
