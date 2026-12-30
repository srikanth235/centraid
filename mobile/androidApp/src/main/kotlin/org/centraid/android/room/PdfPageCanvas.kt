package org.centraid.android.room

import android.view.accessibility.AccessibilityManager
import androidx.compose.animation.core.animate
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomField
import centraid.core.v1.RoomPdfDrawn
import centraid.core.v1.RoomPdfFound
import centraid.core.v1.RoomPdfMark
import centraid.core.v1.RoomPdfPage
import centraid.core.v1.RoomPdfPoint
import centraid.core.v1.RoomPdfStroke
import centraid.core.v1.RoomPdfTool
import centraid.core.v1.RoomTextKind
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitType
import org.centraid.android.kit.PdfFiles
import org.centraid.android.kit.PdfPageWords
import org.centraid.android.kit.PdfWords
import org.centraid.android.kit.Surface
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.bandGround
import org.centraid.android.kit.pdfBand
import org.centraid.android.kit.rememberPdfFiles
import kotlin.math.abs
import kotlin.math.roundToInt

private val UNKNOWN_PAGE = Size(595f, 842f)
private const val MOST_PIXELS = 3200

private data class PdfFocus(val id: String, val box: Rect, val size: Float? = null)

private sealed interface Grip {
    data object None : Grip
    data object Page : Grip
    data object Draw : Grip
    data object Wash : Grip
    data class Move(val mover: String, val box: Rect) : Grip
    data class Resize(val mover: String, val box: Rect) : Grip
}

private fun RoomPdfPage.stated(): Size? = if (width > 0 && height > 0) Size(width.toFloat(), height.toFloat()) else null

@Stable
private class PdfHand(private val files: PdfFiles, private val scope: CoroutineScope) : PdfTouches {
    lateinit var page: RoomPdfPage
    lateinit var onTap: (String) -> Unit
    lateinit var onCanvas: (RoomCanvasEvent) -> Unit
    lateinit var leaveField: () -> Unit
    var path: String? = null
    var rightToLeft = false
    var ownSize by mutableStateOf<Size?>(null)
    var view by mutableStateOf(PdfView(Size.Zero, 1f))
    var sight by mutableStateOf(PdfSight())
    var resting: PdfSight? = null
    /** Where the page is moving to by itself, until a finger takes it. */
    var goal: PdfSight? = null
    var stroke by mutableStateOf(emptyList<Offset>())
    var wash by mutableStateOf(PdfWords())
    var held by mutableStateOf<PdfHeld?>(null)
    var released by mutableStateOf(0)
    private var grip: Grip = Grip.None
    private var start = Offset.Zero
    private var last = Offset.Zero
    private var travelled = false
    private var wanted: Offset? = null
    private var asking = false

    val size: Size get() = page.stated() ?: ownSize ?: UNKNOWN_PAGE
    val place: PdfPlace get() = sight.place(size, view)

    fun settle() {
        stroke = emptyList()
        wash = PdfWords()
        held = null
    }

    override fun down(at: Offset) {
        settle()
        start = at
        last = at
        travelled = false
        grip = gripAt(at)
    }

    private fun gripAt(at: Offset): Grip {
        page.marks.lastOrNull { it.picked && it.move_selector_id.isNotEmpty() }?.let { mark ->
            val box = mark.box.frame()
            val shown = place.screen(box)
            if ((at - shown.bottomRight).getDistance() < 26f * view.dp) return Grip.Resize(mark.move_selector_id, box)
            if (shown.inflate(8f * view.dp).contains(at)) return Grip.Move(mark.move_selector_id, box)
        }
        return when (page.tool) {
            RoomPdfTool.ROOM_PDF_TOOL_PEN -> Grip.Draw
            RoomPdfTool.ROOM_PDF_TOOL_HIGHLIGHT -> Grip.Wash
            else -> Grip.Page
        }
    }

    override fun drag(points: List<Offset>) {
        val now = points.last()
        if (!travelled) {
            val slop = (if (grip == Grip.Draw) 2f else 6f) * view.dp
            if ((now - start).getDistance() <= slop) return
            travelled = true
            if (grip == Grip.Draw) stroke = listOf(place.page(start))
        }
        val step = now - last
        last = now
        val gone = (now - start) / place.scale
        when (val grip = grip) {
            Grip.None -> Unit
            Grip.Page -> {
                resting = null
                goal = null
                sight = sight.moved(step, size, view)
            }
            Grip.Draw -> {
                val scale = place.scale
                val added = ArrayList<Offset>()
                points.map(place::page).forEach { point ->
                    if ((point - (added.lastOrNull() ?: stroke.last())).getDistance() * scale > view.dp) added += point
                }
                if (added.isNotEmpty()) stroke = stroke + added
            }
            Grip.Wash -> ask(now)
            is Grip.Move -> held = PdfHeld(grip.mover, grip.box.translate(gone))
            is Grip.Resize -> {
                val shape = grip.box.width / grip.box.height.coerceAtLeast(0.01f)
                val wide = maxOf(grip.box.width + maxOf(gone.x, gone.y * shape), 12f * shape)
                held = PdfHeld(grip.mover, Rect(grip.box.topLeft, Size(wide, wide / shape)))
            }
        }
    }

    override fun up(at: Offset) {
        if (travelled) finish(at) else tap(at)
        grip = Grip.None
        released++
    }

    /** The core may answer a touch by changing nothing, so what the finger drew does not wait for a change. */
    suspend fun letGo() {
        delay(700)
        if (grip == Grip.None) settle()
    }

    override fun lost() {
        settle()
        grip = Grip.None
    }

    override fun pinch(from: Offset, to: Offset, by: Float) {
        resting = null
        goal = null
        sight = sight.pinched(from, to, by, size, view)
    }

    private fun finish(at: Offset) {
        when (grip) {
            Grip.None -> Unit
            Grip.Page -> turn(at - start)
            Grip.Draw -> if (stroke.size > 1) draw(stroke)
            Grip.Wash -> {
                wanted = null
                val from = place.page(start)
                val to = place.page(at)
                scope.launch {
                    val found = between(from, to)
                    wash = found
                    send(found)
                }
            }
            is Grip.Move, is Grip.Resize -> held?.let {
                onCanvas(RoomCanvasEvent(selector_id = it.mover, pdf_moved = it.box.told()))
            }
        }
    }

    private fun turn(way: Offset) {
        if (sight.zoom >= 1.05f || abs(way.x) < 60f * view.dp || abs(way.x) < abs(way.y) * 2f) return
        (if ((way.x < 0) != rightToLeft) page.next_page else page.previous_page)?.let { onTap(it.selector_id) }
    }

    private fun tap(at: Offset) {
        val point = place.page(at)
        val selector = touchedItem(at)
        when {
            selector != null -> onTap(selector)
            page.tool == RoomPdfTool.ROOM_PDF_TOOL_PEN -> {
                stroke = listOf(point, point + Offset(0.1f, 0.1f))
                draw(stroke)
            }
            page.tool == RoomPdfTool.ROOM_PDF_TOOL_HIGHLIGHT -> scope.launch {
                val found = words { it.word(point.x, point.y) } ?: PdfWords()
                if (found.washes.isEmpty()) tapPage(point) else send(found)
            }
            else -> tapPage(point)
        }
    }

    fun tapPage(point: Offset) {
        if (page.fields.none { it.entry != null } && page.marks.none { it.text?.entry != null }) leaveField()
        onCanvas(RoomCanvasEvent(selector_id = page.selector_id, pdf_tap = point.told()))
    }

    /** The mark or field under a finger, each at least a finger wide. A pen takes only what it lands on. */
    private fun touchedItem(at: Offset): String? {
        val pen = page.tool == RoomPdfTool.ROOM_PDF_TOOL_PEN
        val items = page.marks.asReversed().map { it.selector_id to it.box.frame() } +
            page.fields.filterNot { it.read_only }.map { it.selector_id to it.box.frame() }
        return items.mapNotNull { (selector, box) ->
            val shown = place.screen(box)
            val across = maxOf(shown.left - at.x, 0f, at.x - shown.right)
            val down = maxOf(shown.top - at.y, 0f, at.y - shown.bottom)
            val reach = { side: Float -> maxOf(6f * view.dp, 24f * view.dp - side / 2f) }
            val near = if (pen) across + down < view.dp else across <= reach(shown.width) && down <= reach(shown.height)
            if (near) selector to across + down else null
        }.minByOrNull { it.second }?.first
    }

    private suspend fun <T> words(use: (PdfPageWords) -> T?): T? = path?.let { files.words(it, page.page, use) }

    private suspend fun between(from: Offset, to: Offset): PdfWords =
        words { it.between(from.x, from.y, to.x, to.y) } ?: pdfBand(from.x, from.y, to.x, to.y)

    /** Asks for the lines under the finger, one question at a time: only the newest place matters. */
    private fun ask(at: Offset) {
        wanted = at
        if (asking) return
        asking = true
        val from = place.page(start)
        scope.launch {
            while (true) {
                val next = wanted ?: break
                wanted = null
                val found = between(from, place.page(next))
                if (grip == Grip.Wash) wash = found
            }
            asking = false
        }
    }

    private fun draw(points: List<Offset>) = onCanvas(
        RoomCanvasEvent(
            selector_id = page.selector_id,
            pdf_drawn = RoomPdfDrawn(page = page.page, stroke = RoomPdfStroke(points = points.map(Offset::told))),
        ),
    )

    fun send(found: PdfWords) {
        if (found.washes.isEmpty()) return settle()
        val washes = found.washes.map { Rect(it.left, it.top, it.right, it.bottom).told() }
        onCanvas(RoomCanvasEvent(selector_id = page.selector_id, pdf_drawn = RoomPdfDrawn(page = page.page, washes = washes, words = found.words)))
    }
}

private fun Offset.told() = RoomPdfPoint(x = x.toDouble(), y = y.toDouble())

/**
 * One page of a PDF being worked on, as large as the page is wide. The core sends the marks, form fields and
 * handles in the page's own units and is told of every touch in them.
 */
@Composable
internal fun PdfPageCanvas(
    page: RoomPdfPage,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    onCanvas: (RoomCanvasEvent) -> Unit,
    modifier: Modifier = Modifier,
) {
    val files = rememberPdfFiles()
    val scope = rememberCoroutineScope()
    val hand = remember { PdfHand(files, scope) }
    val focus = LocalFocusManager.current
    val density = LocalDensity.current
    val typing = WindowInsets.ime.getBottom(density) > 0
    hand.page = page
    hand.onTap = onTap
    hand.onCanvas = onCanvas
    hand.leaveField = { focus.clearFocus() }
    hand.rightToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    val hash = page.file_?.content_hash.orEmpty()
    val resolver = LocalRoomPhotoContentResolver.current
    var path by remember(hash) { mutableStateOf<String?>(null) }
    LaunchedEffect(hash) { path = resolver.documentFile(hash) }
    hand.path = path
    var found by remember { mutableStateOf(emptyList<List<Rect>>()) }
    LaunchedEffect(path, page.page, page.find) {
        val file = path
        if (file == null || page.find.isEmpty()) {
            found = emptyList()
            return@LaunchedEffect
        }
        val places = files.words(file, page.page) { it.find(page.find) }.orEmpty()
        found = places.map { washes -> washes.map { Rect(it.left, it.top, it.right, it.bottom) } }
        onCanvas(RoomCanvasEvent(selector_id = page.selector_id, pdf_found = RoomPdfFound(page = page.page, find = page.find, count = places.size)))
    }
    LaunchedEffect(page.marks) { hand.settle() }
    LaunchedEffect(hand.released) { if (hand.released > 0) hand.letGo() }
    LaunchedEffect(page.page) {
        hand.sight = PdfSight()
        hand.resting = null
        hand.goal = null
    }
    Follow(hand, focusOf(page, found))
    Column(modifier.fillMaxSize().padding(bottom = LocalCanvasFoot.current)) {
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Box(
                Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .clipToBounds()
                    .onSizeChanged { hand.view = PdfView(Size(it.width.toFloat(), it.height.toFloat()), density.density) },
            ) {
                if (hand.view.size.width > 0f) Stage(hand, page, files, path, found, onTap, onChange)
            }
        }
        PdfPageFoot(page, bare = typing, onTap = onTap)
    }
}

private fun focusOf(page: RoomPdfPage, found: List<List<Rect>>): PdfFocus? {
    page.fields.firstOrNull { it.entry != null }?.let { return PdfFocus(it.selector_id, it.box.frame(), it.size.toFloat()) }
    page.marks.firstOrNull { it.text?.entry != null }?.let { mark ->
        val box = mark.box.frame()
        val size = mark.text!!.size.toFloat()
        return PdfFocus(mark.selector_id, Rect(box.topLeft, Size(minOf(box.width, size * 10f), size * 1.5f)), size)
    }
    page.fields.firstOrNull { it.current }?.let { return PdfFocus(it.selector_id, it.box.frame()) }
    val match = found.getOrNull(page.find_current - 1) ?: return null
    return PdfFocus("find", match.reduce { all, one -> Rect(minOf(all.left, one.left), minOf(all.top, one.top), maxOf(all.right, one.right), maxOf(all.bottom, one.bottom)) })
}

@Composable
private fun Follow(hand: PdfHand, focus: PdfFocus?) {
    var typed by remember { mutableStateOf(false) }
    LaunchedEffect(focus, hand.view) {
        if (hand.view.size.width <= 0f) return@LaunchedEffect
        val from = hand.goal ?: hand.sight
        val rest = hand.resting
        val to = when {
            focus?.size != null -> {
                if (rest == null) hand.resting = from
                from.showing(focus.box, focus.size, hand.size, hand.view)
            }
            typed && rest != null -> {
                hand.resting = null
                rest
            }
            focus != null -> from.showing(focus.box, null, hand.size, hand.view)
            else -> from
        }
        typed = focus?.size != null
        val start = hand.sight
        if (to == start) return@LaunchedEffect
        hand.goal = to
        animate(0f, 1f) { part, _ -> if (hand.goal != null) hand.sight = PdfSight.between(start, to, part) }
        hand.goal = null
    }
}

@Composable
private fun Stage(
    hand: PdfHand,
    page: RoomPdfPage,
    files: PdfFiles,
    path: String?,
    found: List<List<Rect>>,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
) {
    val accent = appAccent().fill
    val image = rememberPicture(hand, page, files, path)
    val place = hand.place
    val density = LocalDensity.current
    val sheet = place.screen(Rect(Offset.Zero, hand.size))
    Spacer(
        Modifier
            .offset { IntOffset(sheet.left.roundToInt(), sheet.top.roundToInt()) }
            .size(with(density) { sheet.width.toDp() }, with(density) { sheet.height.toDp() })
            .shadow(6.dp, RoundedCornerShape(4.dp))
            .background(Color.White, RoundedCornerShape(4.dp)),
    )
    val acts = page.tool == RoomPdfTool.ROOM_PDF_TOOL_TEXT || page.tool == RoomPdfTool.ROOM_PDF_TOOL_PLACE
    val label = page.file_?.alt.orEmpty()
    Canvas(
        Modifier
            .fillMaxSize()
            .pointerInput(Unit) { readTouches { hand } }
            .semantics {
                contentDescription = label
                if (page.caption.isNotEmpty()) stateDescription = page.caption
                if (acts) {
                    onClick {
                        hand.tapPage(Offset(hand.size.width / 2f, hand.size.height / 2f))
                        true
                    }
                }
            }
            .testTag(page.selector_id),
    ) {
        with(PdfPagePaper(page, image, place, hand.size, hand.held, found, accent)) { paper() }
        live(page.ink, hand.stroke, hand.wash, place)
    }
    Spoken(hand, page, files, path, onTap)
    page.marks.filter { it.picked && it.remove != null }.forEach { RemoveKey(it, hand, onTap) }
    Entry(page, place, accent, onTap, onChange)
}

@Composable
private fun rememberPicture(hand: PdfHand, page: RoomPdfPage, files: PdfFiles, path: String?): ImageBitmap? {
    val hash = page.file_?.content_hash.orEmpty()
    var shown by remember(hash, page.page) { mutableStateOf<ImageBitmap?>(null) }
    val near = if (hand.sight.zoom < 1.05f) 1f else if (hand.sight.zoom < 2.1f) 2f else PdfSight.NEAREST
    val longest = (maxOf(hand.size.width, hand.size.height) * PdfSight.fit(hand.size, hand.view) * near).roundToInt().coerceAtMost(MOST_PIXELS)
    LaunchedEffect(path, page.page, longest) {
        val file = path ?: return@LaunchedEffect
        if (shown != null) delay(150)
        if (page.stated() == null) {
            hand.ownSize = files.read(file, page.page) { Size(it.width.toFloat(), it.height.toFloat()) }
        }
        files.image(file, page.page, longest)?.let { shown = it }
    }
    return shown
}

@Composable
private fun Modifier.at(box: Rect, least: Float = 0f): Modifier {
    val density = LocalDensity.current
    return offset { IntOffset(box.left.roundToInt(), box.top.roundToInt()) }
        .size(with(density) { maxOf(box.width, least).toDp() }, with(density) { maxOf(box.height, least).toDp() })
}

@Composable
private fun Spoken(hand: PdfHand, page: RoomPdfPage, files: PdfFiles, path: String?, onTap: (String) -> Unit) {
    val place = hand.place
    val least = 12f * hand.view.dp
    val context = LocalContext.current
    val reads = remember { context.getSystemService(AccessibilityManager::class.java)?.isTouchExplorationEnabled == true }
    var lines by remember(path, page.page) { mutableStateOf(emptyList<PdfWords>()) }
    val highlights = reads && page.tool == RoomPdfTool.ROOM_PDF_TOOL_HIGHLIGHT
    LaunchedEffect(path, page.page, highlights) {
        lines = if (highlights && path != null) files.words(path, page.page) { it.lines() }.orEmpty() else emptyList()
    }
    lines.forEach { line ->
        val box = line.washes.map { Rect(it.left, it.top, it.right, it.bottom) }.reduce { all, one ->
            Rect(minOf(all.left, one.left), minOf(all.top, one.top), maxOf(all.right, one.right), maxOf(all.bottom, one.bottom))
        }
        Spacer(
            Modifier.at(place.screen(box), least).semantics {
                contentDescription = line.words
                onClick {
                    hand.send(line)
                    true
                }
            },
        )
    }
    page.fields.filter { it.entry == null }.forEach { field ->
        Spacer(
            Modifier.at(place.screen(field.box.frame()), least).semantics {
                contentDescription = field.label
                if (field.value_.isNotEmpty()) stateDescription = field.value_
                selected = field.on
                if (!field.read_only) {
                    role = Role.Button
                    onClick {
                        onTap(field.selector_id)
                        true
                    }
                }
            }.testTag(field.selector_id),
        )
    }
    page.marks.forEach { mark ->
        val actions = mark.moves + listOfNotNull(mark.remove)
        Spacer(
            Modifier.at(place.screen(mark.box.frame()), least).semantics {
                contentDescription = mark.label
                role = Role.Button
                selected = mark.picked
                onClick {
                    onTap(mark.selector_id)
                    true
                }
                customActions = actions.map { action ->
                    CustomAccessibilityAction(action.label) {
                        onTap(action.selector_id)
                        true
                    }
                }
            }.testTag(mark.selector_id),
        )
    }
}

@Composable
private fun RemoveKey(mark: RoomPdfMark, hand: PdfHand, onTap: (String) -> Unit) {
    val remove = mark.remove ?: return
    val shown = hand.place.screen(boxOf(mark, hand.held))
    val dp = hand.view.dp
    // Beside a short mark, so that it covers neither the words nor the corner.
    val clear = if (shown.height < 40f * dp) 12f * dp else 0f
    Box(
        Modifier
            .offset {
                IntOffset(
                    (minOf(shown.right + clear, hand.view.size.width - 14f * dp) - 24f * dp).roundToInt(),
                    (maxOf(shown.top - clear, 14f * dp) - 24f * dp).roundToInt(),
                )
            }
            .size(48.dp)
            .clip(CircleShape)
            .clickable(role = Role.Button) { onTap(remove.selector_id) }
            .semantics { contentDescription = remove.label }
            .testTag(remove.selector_id),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(24.dp).background(Color.Black, CircleShape), contentAlignment = Alignment.Center) {
            CentraidIcon("X", tint = Color.White, size = 12.dp)
        }
    }
}

@Composable
private fun Entry(page: RoomPdfPage, place: PdfPlace, accent: Color, onTap: (String) -> Unit, onChange: (RoomChange) -> Unit) {
    page.fields.firstOrNull { it.entry != null }?.let { field ->
        val shown = place.screen(field.box.frame())
        PdfPageEntry(
            field.entry!!,
            size = field.size.toFloat() * place.scale,
            baseline = field.baseline.toFloat() * place.scale,
            ink = Color.Black,
            onTap = onTap,
            onChange = onChange,
            modifier = Modifier.at(shown).background(Color.White).border(2.dp, accent, RoundedCornerShape(3.dp)),
        )
        return
    }
    page.marks.firstOrNull { it.text?.entry != null }?.let { mark ->
        val shown = place.screen(mark.box.frame())
        val size = mark.text!!.size.toFloat() * place.scale
        val density = LocalDensity.current
        PdfPageEntry(
            mark.text!!.entry!!,
            size = size,
            baseline = size,
            ink = paperColor(mark.ink?.rgb ?: 0),
            onTap = onTap,
            onChange = onChange,
            modifier = Modifier
                .offset { IntOffset(shown.left.roundToInt(), shown.top.roundToInt()) }
                .width(with(density) { shown.width.toDp() })
                .heightIn(min = with(density) { shown.height.toDp() }),
        )
    }
}

@Composable
private fun PdfPageEntry(
    field: RoomField,
    size: Float,
    baseline: Float,
    ink: Color,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier,
) {
    val density = LocalDensity.current
    val style = with(density) {
        TextStyle(color = ink, fontFamily = FontFamily.SansSerif, fontSize = size.toSp(), lineHeight = (size * LEADING).toSp())
    }
    InPlaceEntry(
        field, style, hint = Color(0xFF6F6B64), onTap = onTap, onChange = onChange,
        modifier = modifier.padding(
            start = with(density) { maxOf(size * 0.08f, 1f).toDp() },
            top = with(density) { (baseline - size * 0.93f).coerceAtLeast(0f).toDp() },
        ),
    )
}

/** Words typed where they are drawn. */
@Composable
internal fun InPlaceEntry(
    field: RoomField,
    style: TextStyle,
    hint: Color,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier,
) {
    val text = field.text ?: return
    val state = rememberRoomText(field.selector_id, text.value_, text.accepted_seq, onChange)
    var input by remember(field.selector_id) { mutableStateOf(TextFieldValue(state.value, TextRange(state.value.length))) }
    if (input.text != state.value) input = TextFieldValue(state.value, TextRange(state.value.length))
    val focus = remember(field.selector_id) { FocusRequester() }
    LaunchedEffect(field.selector_id) { if (field.focused) runCatching { focus.requestFocus() } }
    val lines = text.kind == RoomTextKind.ROOM_TEXT_KIND_PARAGRAPH
    val goes by rememberUpdatedState(text.submit_selector_id)
    Box(modifier) {
        if (state.value.isEmpty() && field.hint.isNotEmpty()) Text(field.hint, Modifier.fillMaxWidth(), style = style.copy(color = hint), maxLines = 1)
        BasicTextField(
            value = input,
            onValueChange = { next ->
                input = next
                state.onEdit(next.text)?.let { (words, seq) ->
                    onChange(RoomChange(selector_id = field.selector_id, seq = seq, text = words))
                }
            },
            singleLine = !lines,
            textStyle = style,
            cursorBrush = SolidColor(appAccent().fill),
            keyboardOptions = KeyboardOptions(
                capitalization = if (lines) KeyboardCapitalization.Sentences else KeyboardCapitalization.None,
                autoCorrectEnabled = lines,
                imeAction = if (lines) ImeAction.Default else ImeAction.Next,
            ),
            keyboardActions = KeyboardActions(onNext = { if (goes.isNotEmpty()) onTap(goes) }),
            modifier = Modifier
                .fillMaxWidth()
                .focusRequester(focus)
                .semantics { contentDescription = field.label }
                .testTag(field.selector_id),
        )
    }
}

@Composable
private fun PdfPageFoot(page: RoomPdfPage, bare: Boolean, onTap: (String) -> Unit) {
    val keys = !bare && (page.previous_page != null || page.next_page != null)
    if (!keys && page.caption.isEmpty()) return
    Row(
        Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (keys) FootKey(page.previous_page, onTap)
        KitText(
            page.caption,
            KitType.Meta,
            Surface.body,
            Modifier.weight(1f).padding(horizontal = 12.dp).testTag("pdf-page-caption"),
            textAlign = TextAlign.Center,
        )
        if (keys) FootKey(page.next_page, onTap)
    }
}

@Composable
private fun FootKey(action: RoomAction?, onTap: (String) -> Unit) {
    if (action == null) {
        Spacer(Modifier.size(48.dp))
        return
    }
    Box(
        Modifier
            .size(48.dp)
            .bandGround(CircleShape)
            .clip(CircleShape)
            .clickable(role = Role.Button) { onTap(action.selector_id) }
            .semantics { contentDescription = action.label }
            .testTag(action.selector_id),
        contentAlignment = Alignment.Center,
    ) { CentraidIcon(action.icon, tint = Surface.ink, size = 18.dp) }
}
