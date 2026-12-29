package org.centraid.android.kit

import android.util.Xml
import org.xmlpull.v1.XmlPullParser
import java.io.File
import java.io.FilterInputStream
import java.util.BitSet
import java.util.zip.ZipFile

internal data class OfficeText(val text: String, val cut: Boolean)

private const val MAX_CHARACTERS = 64 * 1024
private const val MAX_PAGES = 100
private const val MAX_STRINGS = 32_768

internal fun readOfficeText(file: File, type: String): OfficeText? {
    if (!type.startsWith("application/vnd.openxmlformats-officedocument.") || file.length() > 32L * 1024 * 1024) return null
    return try {
        ZipFile(file).use { zip ->
            if (zip.size() > 2048) return null
            val reader = OfficeReader(zip)
            when (type.substringAfter("officedocument.")) {
                "wordprocessingml.document" -> reader.paragraphs("word/document.xml")
                "presentationml.presentation" -> reader.pages("ppt", "presentation", "sldId") { reader.paragraphs(it) }
                "spreadsheetml.sheet" -> reader.workbook()
                else -> return null
            }
            reader.preview()
        }
    } catch (_: Exception) {
        null
    }
}

private class OfficeReader(private val zip: ZipFile) {
    private var remaining = 8 * 1024 * 1024
    private val out = StringBuilder()
    private var cut = false

    fun preview(): OfficeText? = out.toString().trim().takeIf { it.isNotEmpty() }?.let { OfficeText(it, cut) }

    private fun xml(path: String, visit: (XmlPullParser, Int) -> Unit) {
        val entry = requireNotNull(zip.getEntry(path))
        require(entry.size in 0..remaining.toLong())
        object : FilterInputStream(zip.getInputStream(entry)) {
            override fun read(): Int = super.read().also { if (it != -1) check(--remaining >= 0) }

            override fun read(bytes: ByteArray, offset: Int, length: Int): Int =
                super.read(bytes, offset, length).also { if (it > 0) { remaining -= it; check(remaining >= 0) } }
        }.use { stream ->
            val parser = Xml.newPullParser()
            parser.setFeature(XmlPullParser.FEATURE_PROCESS_DOCDECL, false)
            parser.setInput(stream, null)
            while (!cut) {
                val event = parser.nextToken()
                if (event == XmlPullParser.END_DOCUMENT) break
                require(event != XmlPullParser.DOCDECL && parser.depth <= 96)
                visit(parser, event)
                if (out.length >= MAX_CHARACTERS) {
                    out.setLength(MAX_CHARACTERS)
                    cut = true
                }
            }
        }
    }

    fun paragraphs(path: String) {
        var inText = false
        var hidden = false
        xml(path) { p, event ->
            if (event == XmlPullParser.START_TAG && p.name == "sld") {
                hidden = p.attr("show") in listOf("0", "false")
            }
            if (hidden) return@xml
            when (event) {
                XmlPullParser.START_TAG -> when (p.name) {
                    "t" -> inText = true
                    "br", "cr" -> out.append('\n')
                    "tab" -> out.append('\t')
                }
                XmlPullParser.TEXT, XmlPullParser.CDSECT, XmlPullParser.ENTITY_REF -> if (inText) out.append(p.text.orEmpty())
                XmlPullParser.END_TAG -> when (p.name) {
                    "t" -> inText = false
                    "p", "tr" -> out.append('\n')
                }
            }
        }
    }

    fun pages(root: String, book: String, element: String, read: (String) -> Unit) {
        val parts = mutableMapOf<String, String>()
        xml("$root/_rels/$book.xml.rels") { p, event ->
            if (event == XmlPullParser.START_TAG && p.name == "Relationship" && p.attr("TargetMode") != "External") {
                val target = p.attr("Target")
                val path = if (target.startsWith('/')) target.drop(1) else "$root/$target"
                if (path.startsWith("$root/") && ".." !in path && path.endsWith(".xml")) {
                    require(parts.size < 2048)
                    parts[p.attr("Id")] = path
                }
            }
        }
        val pages = mutableListOf<Pair<String, String>>()
        xml("$root/$book.xml") { p, event ->
            if (event == XmlPullParser.START_TAG && p.name == element && p.attr("state") in listOf("", "visible") && pages.size <= MAX_PAGES) {
                val id = (0 until p.attributeCount).firstOrNull {
                    p.getAttributeName(it) == "id" && p.getAttributeNamespace(it).endsWith("/relationships")
                } ?: return@xml
                val path = parts[p.getAttributeValue(id)] ?: return@xml
                pages.add(path to p.attr("name"))
            }
        }
        for ((path, title) in pages.take(MAX_PAGES)) {
            if (cut) break
            val before = out.length
            if (out.isNotEmpty()) out.append('\n')
            val start = out.length
            if (title.isNotEmpty()) out.appendLine(title)
            read(path)
            if (out.length == start) out.setLength(before)
        }
        if (pages.size > MAX_PAGES) cut = true
    }

    fun workbook() {
        val shared = mutableListOf<String>()
        val value = StringBuilder()
        var text = false
        if (zip.getEntry("xl/sharedStrings.xml") != null) {
            xml("xl/sharedStrings.xml") { p, event ->
                when (event) {
                    XmlPullParser.START_TAG -> text = p.name == "t"
                    XmlPullParser.TEXT, XmlPullParser.ENTITY_REF, XmlPullParser.CDSECT -> if (text) value.append(p.text.orEmpty())
                    XmlPullParser.END_TAG -> {
                        text = false
                        if (p.name == "si") {
                            require(shared.size < MAX_STRINGS)
                            shared.add(value.toString())
                            value.clear()
                        }
                    }
                }
            }
        }
        pages("xl", "workbook", "sheet") { path ->
            val hiddenColumns = BitSet()
            var hiddenRow = false
            var visible = false
            var type = ""
            var column = 0
            var lastVisible = 0
            xml(path) { p, event ->
                when (event) {
                    XmlPullParser.START_TAG -> when (p.name) {
                        "col" -> if (p.hidden()) {
                            val first = p.attr("min").toInt()
                            val last = p.attr("max").toInt()
                            require(first in 1..16_384 && last in first..16_384)
                            hiddenColumns.set(first, last + 1)
                        }
                        "row" -> {
                            column = 0
                            lastVisible = 0
                            hiddenRow = p.hidden()
                        }
                        "c" -> {
                            val address = p.attr("r").takeWhile { it in 'A'..'Z' }
                            require(address.length <= 3)
                            column = address.fold(0) { n, c -> n * 26 + (c - 'A' + 1) }.coerceAtLeast(column + 1)
                            visible = !hiddenRow && !hiddenColumns[column]
                            if (!visible) return@xml
                            val start = lastVisible.coerceAtLeast(1)
                            val omitted = if (hiddenColumns.isEmpty) 0 else hiddenColumns.get(start, column).cardinality()
                            repeat((column - start - omitted).coerceAtMost(32)) { out.append('\t') }
                            lastVisible = column
                            type = p.attr("t")
                            value.clear()
                        }
                        "v", "t" -> text = visible
                    }
                    XmlPullParser.TEXT, XmlPullParser.CDSECT, XmlPullParser.ENTITY_REF -> if (text) value.append(p.text.orEmpty())
                    XmlPullParser.END_TAG -> when (p.name) {
                        "v", "t" -> text = false
                        "c" -> if (visible) out.append(if (type == "s") shared[value.toString().toInt()] else value)
                        "row" -> if (!hiddenRow) out.append('\n')
                    }
                }
            }
        }
    }

    private fun XmlPullParser.hidden(): Boolean = when (attr("hidden")) {
        "1", "true" -> true
        else -> false
    }

    private fun XmlPullParser.attr(name: String): String = getAttributeValue(null, name).orEmpty()
}
