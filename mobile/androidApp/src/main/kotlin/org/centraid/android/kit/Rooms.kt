package org.centraid.android.kit

import androidx.compose.ui.platform.LocalDensity
import androidx.activity.compose.BackHandler
import kotlinx.coroutines.delay
import org.centraid.design.CentraidGeometry
import centraid.core.v1.StatusKind
import androidx.compose.ui.platform.LocalContext
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.animation.fadeOut
import androidx.compose.animation.AnimatedVisibility
import android.view.accessibility.AccessibilityManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.CornerSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.SubcomposeLayout
import org.centraid.design.CentraidScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import centraid.core.v1.StatusLine as StatusLineMessage
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidDark
import org.centraid.android.theme.centraidType

/**
 * THE ROOMS (design/behaviour.md § Rooms; K5, #1029).
 *
 * A screen is one of these and supplies content and copy; the room owns the
 * header, the back or close control, search, the status host and the band
 * slot. A screen that hand-rolls any of those is a finding, not a variant.
 * `HomeRoom`, `SystemPlace` and `StageRoom` are Home's, Settings' and the
 * lightbox's and are not in this kit yet.
 */

/**
 * The header's one trailing action (≤1 by construction): an icon key from the
 * catalog, and the words a screen reader says for it.
 */
public data class RoomAction(
    val iconKey: String,
    val label: String,
    val testTag: String = "room-action",
    /** Drawn as the accent pill with the label in white (an editor's Save), not as an icon key. */
    val pill: Boolean = false,
    /** A pill that cannot be pressed yet is drawn quiet. */
    val enabled: Boolean = true,
    /** Optional popup content composed inside the action's anchor Box (for a platform menu). */
    val anchoredMenu: (@Composable () -> Unit)? = null,
    val onPress: () -> Unit,
)

/**
 * Search on an [AppPlace]: the kit `SearchField` and its events.
 *
 * SEARCH IS ALWAYS IN THE SAME PLACE (R-CHROME-2): a round key at the trailing end of the app's
 * band, the way the system Photos app has it. Closed, the band draws the key
 * ([LocalBandSearchKey], handed to [AppBand] by [AppPlace]) and a tap sends [onOpen]; open, the
 * field takes the band's place at the foot ([BandSearchField]) and its close key brings the band
 * back. Never a More row, a header glyph or a band tab; an app with no search slot gets no key.
 * An app whose search is a page of its own (Photos, Money) pushes it from [onOpen] and never sets
 * `field.open_`.
 */
public data class RoomSearch(
    val field: SearchField,
    val placeholder: String,
    val onTerm: (String) -> Unit,
    val onClose: () -> Unit,
    val label: String = KitWords.SEARCH,
    val closeLabel: String = KitWords.CLOSE_SEARCH,
    val onOpen: () -> Unit = {},
)

/**
 * THE READABLE COLUMN (ruling 27): on a wide screen (a tablet, a foldable's inner screen) the page's
 * content and the floating band stand in one column [CentraidGeometry.READABLE_WIDTH] wide, centred, with
 * the page colour either side. A phone is narrower than the cap, so this changes nothing there. It is
 * applied once, by the rooms below; [enabled] false is the opt-out (Photos' justified rows, the
 * Calendar's grids), which keeps the full width.
 */
public fun Modifier.readableColumn(enabled: Boolean = true): Modifier =
    if (!enabled) {
        this
    } else {
        this.fillMaxWidth().wrapContentWidth(Alignment.CenterHorizontally).widthIn(max = KitGeometry.READABLE_WIDTH).fillMaxWidth()
    }

/**
 * HOW FAR THE BAND REACHES UP INTO THE CONTENT: the foot's height (the band and the status lines
 * above it) while an [AppPlace] was asked to run its content under the band, and zero everywhere
 * else. A scroller that runs under the band gives its last row this much bottom padding, so the
 * row can still scroll clear of the band ([bandFootPadding]).
 */
public val LocalBandClearance: ProvidableCompositionLocal<Dp> = compositionLocalOf { 0.dp }

/**
 * A MENU'S POPUP IS ITS OWN WINDOW, so the root's `testTagsAsResourceId` (MainActivity, Q-1128-2) does
 * not reach it, any more than it reaches a sheet's: a `DropdownMenu` that tags its items passes this
 * as its `modifier`, and Maestro's `id:` selectors find them (including screen-specific IDs and `row-menu-*`).
 */
public fun Modifier.menuTestIds(): Modifier = this.semantics { testTagsAsResourceId = true }

/**
 * THE BOTTOM PADDING OF A SCROLLER UNDER THE BAND: the band's clearance and, beyond it, the same
 * breathing room the SwiftUI shell leaves (`BandPolicy.FOOT_MARGIN`).
 */
@Composable
public fun bandFootPadding(): PaddingValues =
    PaddingValues(bottom = LocalBandClearance.current + BandPolicy.FOOT_MARGIN.dp)

/**
 * THE PLACE'S BODY AND ITS FOOT: [content] and, at the bottom, [foot] (the status lines and the
 * band). With [contentUnderBand] the content is laid out the whole height and the foot floats over
 * its end, so what scrolls shows around the band's floating pills; [LocalBandClearance] then says how much
 * of it the foot covers. Without it the content ends where the foot begins, as it always did.
 */
@Composable
private fun BandStage(
    modifier: Modifier,
    contentUnderBand: Boolean,
    readable: Boolean,
    foot: @Composable () -> Unit,
    content: @Composable () -> Unit,
) {
    SubcomposeLayout(modifier) { constraints ->
        val width = constraints.maxWidth
        val height = constraints.maxHeight
        val footPlaceables = subcompose("foot", foot)
            .map { it.measure(Constraints(minWidth = width, maxWidth = width)) }
        val footHeight = minOf(footPlaceables.maxOfOrNull { it.height } ?: 0, height)
        val room = if (contentUnderBand) height else height - footHeight
        val clearance = if (contentUnderBand) footHeight.toDp() else 0.dp
        val contentPlaceables = subcompose("content") {
            CompositionLocalProvider(LocalBandClearance provides clearance) {
                Box(Modifier.readableColumn(readable).fillMaxHeight()) { content() }
            }
        }.map { it.measure(Constraints.fixed(width, room)) }
        layout(width, height) {
            contentPlaceables.forEach { it.place(0, 0) }
            footPlaceables.forEach { it.place(0, height - footHeight) }
        }
    }
}

/**
 * `AppPlace`: an app's root. `AppHeader` (mark + name + the filter menu + ≤1 trailing action),
 * [content], the status line
 * and the app's band at the foot — a render prop, so the band stays the app's. Search is the
 * band's trailing key, and the open field takes the band's place at the foot (see [RoomSearch]).
 * [statusLine] is the status host's second form, for a line that carries a
 * verb or a bar ([ProgressStatusLine]); it docks where [status] does.
 *
 * **THE BAND IS A FLOATING GLASS PILL** ([bandGround]), and with [contentUnderBand] the
 * content runs under it, as the SwiftUI shell's always does. A screen that sets it owes its
 * scrollers the bottom padding in [bandFootPadding]; one that does not keeps its content above the
 * band, which is the old layout.
 */
@Composable
public fun AppPlace(
    app: String,
    title: String,
    modifier: Modifier = Modifier,
    meta: String = "",
    trailing: RoomAction? = null,
    search: RoomSearch? = null,
    lead: RoomAction? = null,
    barLeading: (@Composable () -> Unit)? = null,
    barActions: (@Composable () -> Unit)? = null,
    barShowsTitle: Boolean = false,
    status: String = "",
    statusLine: (@Composable () -> Unit)? = null,
    band: (@Composable () -> Unit)? = null,
    contentUnderBand: Boolean = false,
    readable: Boolean = true,
    content: @Composable () -> Unit,
) {
    CompositionLocalProvider(LocalAppAccentId provides app) {
    Column(modifier.fillMaxSize().background(Surface.page).testTag("$app-place")) {
        val showsTitle = barLeading == null || barShowsTitle
        Row(
            Modifier.readableColumn(readable).padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, top = 8.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.Top,
        ) {
            if (!showsTitle) {
                barLeading.invoke()
                Spacer(Modifier.weight(1f))
            }
            if (showsTitle) Column(Modifier.weight(1f).padding(top = 2.dp)) {
                RoomTitle(title)
                if (meta.isNotEmpty()) {
                    KitText(meta, KitType.Meta, Surface.meta)
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                barActions?.invoke()
                if (lead != null) HeaderVerb(lead)
                if (trailing != null) HeaderVerb(trailing)
            }
        }
        if (barLeading != null && showsTitle) {
            Row(
                Modifier.readableColumn(readable).padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, bottom = 4.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                barLeading.invoke()
            }
        }
        BandStage(
            modifier = Modifier.weight(1f).fillMaxWidth(),
            contentUnderBand = contentUnderBand,
            readable = readable,
            foot = {
                Column(Modifier.fillMaxWidth()) {
                    // THE LINES STAND ON THE PAGE'S COLOUR: they are text, and text over a
                    // photograph is not legible. The floating pill is the band's alone.
                    Column(Modifier.fillMaxWidth().background(Surface.page)) {
                      Column(Modifier.readableColumn()) {
                        StatusLine(status)
                        statusLine?.invoke()
                        // THE SHELL'S LINE SITS ON THE BAND, never under it.
                        LocalShellLine.current?.invoke()
                      }
                    }
                    // A SCRIM under the floating pills when the content runs under them: a day's heading or the
                    // next row's edge would otherwise show in the gaps between the pills as a stray digit or strip.
                    val scrim = if (contentUnderBand) {
                        val top = with(LocalDensity.current) { BandPolicy.BAND_TOP_GAP.dp.toPx() }
                        Modifier.background(
                            Brush.verticalGradient(
                                colors = listOf(Surface.page.copy(alpha = 0f), Surface.page),
                                startY = top,
                                endY = top + with(LocalDensity.current) { 16.dp.toPx() },
                            ),
                        )
                    } else {
                        Modifier
                    }
                    Column(Modifier.fillMaxWidth().then(scrim).bandStrip()) {
                      Column(Modifier.readableColumn()) {
                        if (search != null && search.field.open_) {
                            // OPEN SEARCH TAKES THE BAND'S PLACE, and stays there while the keyboard
                            // goes (its search key) so the foot is never a blank.
                            BandSearchField(
                                field = search.field,
                                placeholder = search.placeholder,
                                onTerm = search.onTerm,
                                onClose = search.onClose,
                                label = search.label,
                                closeLabel = search.closeLabel,
                                testTag = "$app-search",
                            )
                        } else {
                            // THE BAND'S TRAILING KEY is the app's search, when it has one.
                            CompositionLocalProvider(
                                LocalBandSearchKey provides search?.let { BandSearchKey(it.placeholder, it.onOpen) },
                            ) { band?.invoke() }
                        }
                      }
                    }
                }
            },
            content = content,
        )
    }
    }
}

/**
 * `PushedPage`: content a member pushed into. `PlaceHeader` with back to the
 * NAMED parent ([parentTitle] is what the back key says), the title, ≤1
 * trailing action; the status line at the foot. No band.
 *
 * [backSpoken] replaces "Back to [parentTitle]" for a key that is not a way
 * back to a parent — an editor's "Cancel", which TalkBack read as "Back to
 * Cancel" (#1047 walk).
 */
@Composable
public fun PushedPage(
    title: String,
    parentTitle: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    trailing: RoomAction? = null,
    more: RoomAction? = null,
    app: String = "",
    status: String = "",
    statusLine: (@Composable () -> Unit)? = null,
    backSpoken: String? = null,
    meta: String = "",
    titleColor: androidx.compose.ui.graphics.Color? = null,
    titleIcon: String = "",
    titleTag: String? = null,
    readable: Boolean = true,
    content: @Composable () -> Unit,
) {
    CompositionLocalProvider(LocalAppAccentId provides app.ifEmpty { LocalAppAccentId.current }) {
    Column(modifier.fillMaxSize().background(Surface.page).testTag("pushed-page")) {
        PageHeaderRow(
            title = title,
            backLabel = backSpoken ?: KitWords.backTo(parentTitle),
            backTag = "room-back",
            onBack = onBack,
            modifier = Modifier.readableColumn(readable),
            subtitle = meta,
            subtitleTag = "page-meta",
            titleColor = titleColor,
            titleIcon = titleIcon,
            titleTag = titleTag,
        ) {
            if (more != null) HeaderVerb(more)
            if (trailing != null) HeaderVerb(trailing)
        }
        Box(Modifier.weight(1f).readableColumn(readable)) { content() }
        Column(Modifier.readableColumn()) {
            StatusLine(status)
            statusLine?.invoke()
            LocalShellLine.current?.invoke()
        }
    }
    }
}

/**
 * `EditorRoom`: full screen, autosave, CLOSE = DONE (#1015 D3), band hidden.
 *
 * The close key and the system back gesture both call [onClose] (the shell's
 * pop). [onDeparted] runs when the room leaves composition by ANY road — close,
 * back, Home — and is where the route calls its bridge's `departed()`, so
 * unsaved words are saved on the way out. The autosave status line is hosted
 * under the header, never as a button: there is no Save.
 */
@Composable
public fun EditorRoom(
    title: String,
    status: String = "",
    onClose: () -> Unit,
    onDeparted: () -> Unit,
    modifier: Modifier = Modifier,
    closeLabel: String = KitWords.DONE,
    trailing: RoomAction? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val departed = rememberUpdatedState(onDeparted)
    DisposableEffect(Unit) { onDispose { departed.value() } }
    BackHandler(onBack = onClose)
    Column(modifier.fillMaxSize().testTag("editor-room")) {
        Row(
            Modifier.readableColumn().padding(start = 4.dp, end = 8.dp, top = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconKey("X", closeLabel, "room-close", bordered = false, onPress = onClose)
            Column(Modifier.weight(1f).padding(horizontal = 4.dp)) {
                if (title.isNotEmpty()) {
                    Text(
                        title,
                        style = centraidType("smallStrong"),
                        color = centraidColor("text"),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.semantics { heading() },
                    )
                }
                if (status.isNotEmpty()) {
                    KitText(status, KitType.Meta, Surface.meta)
                }
            }
            if (trailing != null && trailing.pill) {
                KitPillButton(trailing.label, trailing.onPress, testTag = trailing.testTag, enabled = trailing.enabled)
            } else if (trailing != null) {
                Box(contentAlignment = Alignment.TopEnd) {
                    IconKey(trailing.iconKey, trailing.label, trailing.testTag, onPress = trailing.onPress)
                    trailing.anchoredMenu?.invoke()
                }
            }
        }
        Column(Modifier.weight(1f).readableColumn(), content = content)
    }
}

/** A PLATFORM DROPDOWN anchored to a [RoomAction], with the option words supplied by the screen. */
@Composable
public fun AnchoredOptionMenu(
    expanded: Boolean,
    title: String,
    options: List<SheetOption>,
    onPick: (String) -> Unit,
    onDismiss: () -> Unit,
    testTag: String,
) {
    KitMenu(
        expanded = expanded,
        onDismissRequest = onDismiss,
        modifier = Modifier.menuTestIds().testTag(testTag).semantics { contentDescription = title },
        containerColor = Surface.card,
    ) {
        options.forEach { option ->
            KitMenuItem(
                text = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            option.label,
                            color = if (option.destructive) StateColor.Red.text else Surface.ink,
                            modifier = Modifier.weight(1f),
                        )
                        if (option.detail.isNotEmpty()) Text(option.detail, color = Surface.meta)
                    }
                },
                onClick = { onPick(option.key) },
                modifier = Modifier.testTag("$testTag-${option.key}"),
            )
        }
    }
}

/** A sheet's full-width keys (the ink button and the text key under it): the boards draw them 50 tall. */
private val SHEET_KEY_HEIGHT = 50.dp

/** The one ink button a [SheetRoom] may carry. */
public data class SheetPrimary(
    val label: String,
    val destructive: Boolean = false,
    val testTag: String = "sheet-primary",
    val enabled: Boolean = true,
    val onPress: () -> Unit,
)

/**
 * AN ALTERNATIVE TO A SHEET'S PRIMARY: Cancel, Not now, or a removal. It is
 * drawn as an [OutlineButton] in the same [ChoiceStack] as the ink button,
 * under it, so the sheet's answers share one full width. [ink] is `net` when
 * it destroys.
 */
public data class SheetOutline(
    val label: String,
    val testTag: String,
    val ink: String = "text",
    /** Drawn as a centred text key in the link ink, no outline (the style sheets' Cancel). */
    val link: Boolean = false,
    val onPress: () -> Unit,
)

/**
 * `SheetRoom`: the grabber (Material's drag handle), a title carrying the
 * noun, [content], the status line, and ≤1 ink button. A destructive primary
 * is the OUTLINED `net` button, never a filled one. [outlines] are the
 * primary's alternatives, drawn under it in one [ChoiceStack].
 *
 * **[swipeable] false is a sheet nobody can walk out of**: no drag, no back
 * press, no tap outside, and the dismiss request is dropped. It is for a sheet
 * whose screen is mid-write (a vault being made, a laptop being paired), where
 * a way out would leave the machine behind the view. Read live, so a screen
 * flips it with its phase without the sheet being rebuilt.
 *
 * **[secure] true makes the sheet's own window `FLAG_SECURE`.** A sheet is a
 * dialog window, and the activity's flag does not reach one made before it was
 * set, so a sheet holding the 24 words carries the flag itself.
 *
 * **[expanded] true skips the half detent**: the sheet opens at the height of its content (a
 * list of rows, #1173) and at full height when the content is taller, which is also what a
 * screen that is a page in a sheet wants. Defaults leave a sheet as Material draws it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
public fun SheetRoom(
    title: String,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    primary: SheetPrimary? = null,
    outlines: List<SheetOutline> = emptyList(),
    status: String = "",
    swipeable: Boolean = true,
    secure: Boolean = false,
    expanded: Boolean = false,
    /** A pill in the title row (a large sheet's Done), drawn quiet while it is not enabled. */
    headerAction: SheetPrimary? = null,
    /**
     * Whether the sheet scrolls when its content is taller than the screen at the largest text
     * (#1202). A sheet whose own content is a lazy list scrolls itself and says false.
     */
    scrolls: Boolean = true,
    ground: Color = Surface.sheet,
    content: @Composable ColumnScope.() -> Unit,
) {
    val scrolled = scrolls && (expanded || rememberLargestText())
    val canLeave by rememberUpdatedState(swipeable)
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = expanded,
        confirmValueChange = { target -> target != SheetValue.Hidden || canLeave },
    )
    ModalBottomSheet(
        onDismissRequest = { if (canLeave) onDismiss() },
        sheetState = sheetState,
        sheetGesturesEnabled = swipeable,
        containerColor = ground,
        contentColor = Surface.ink,
        scrimColor = sheetScrim,
        properties = ModalBottomSheetProperties(
            securePolicy = sheetPolicy(secure),
            shouldDismissOnBackPress = swipeable,
            shouldDismissOnClickOutside = swipeable,
        ),
    ) {
        // A SHEET IS ITS OWN WINDOW, so the root's `testTagsAsResourceId` (MainActivity,
        // Q-1128-2) does not reach it: the sheet sets it again for Maestro's `id:` selectors.
        Column(
            modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 16.dp)
                .then(if (scrolled) Modifier.verticalScroll(rememberScrollState()) else Modifier)
                .semantics { testTagsAsResourceId = true }
                .testTag("sheet-room"),
        ) {
            if (headerAction != null) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    RoomTitle(title, Modifier.weight(1f), KitType.Section)
                    KitPillButton(headerAction.label, headerAction.onPress, testTag = headerAction.testTag, enabled = headerAction.enabled)
                }
            } else if (title.isNotEmpty()) {
                RoomTitle(title, Modifier.padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp), KitType.Section)
            }
            content()
            StatusLine(status)
            if (primary != null || outlines.isNotEmpty()) {
                ChoiceStack(Modifier.padding(horizontal = KitGeometry.GUTTER, vertical = 8.dp)) {
                    if (primary != null) {
                        InkButton(
                            label = primary.label,
                            destructive = primary.destructive,
                            testTag = primary.testTag,
                            enabled = primary.enabled,
                            onPress = primary.onPress,
                        )
                    }
                    outlines.forEach { outline ->
                        if (outline.link) {
                            Box(
                                Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = SHEET_KEY_HEIGHT)
                                    .clickable(onClick = outline.onPress)
                                    .testTag(outline.testTag),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    outline.label,
                                    style = kitTextStyle(KitType.Key),
                                    color = Surface.ink,
                                )
                            }
                        } else {
                            OutlineButton(outline.label, testTag = outline.testTag, ink = outline.ink, onPress = outline.onPress)
                        }
                    }
                }
            }
        }
    }
}

/**
 * A full-width button. Ink (`accent` fill) for the one act a sheet offers;
 * a destructive act is outlined in `net` with `net` words and no fill
 * (the hand-off's "destructive outline"). [enabled] false is still drawn, never
 * hidden: the `textDisabled` ink on the leaf (a `bgSunken` plate for ink, a
 * `textDisabled` outline for destructive), and nothing to press. [testTag]
 * overrides the default id.
 */
@Composable
public fun InkButton(
    label: String,
    modifier: Modifier = Modifier,
    destructive: Boolean = false,
    testTag: String = "kit-ink-button",
    enabled: Boolean = true,
    /** A glyph before the label (the lock wall's face or fingerprint); empty for none. */
    iconKey: String = "",
    onPress: () -> Unit,
) {
    // THE ONE FILLED ELEMENT (#1173): a full-width pill in ink under a light label in every app
    // (ruling O-1); a destructive one is the outlined state-red pill at the same width.
    val shape = RoundedCornerShape(percent = 50)
    val accent = appAccent("")
    val red = StateColor.Red.text
    val fill = Surface.fill
    val border = Surface.border
    val meta = Surface.meta
    Box(
        modifier
            .fillMaxWidth()
            .heightIn(min = SHEET_KEY_HEIGHT)
            .clip(shape)
            .then(
                when {
                    !enabled && destructive -> Modifier.border(1.5.dp, border, shape)
                    !enabled -> Modifier.background(fill)
                    destructive -> Modifier.border(1.5.dp, red, shape)
                    else -> Modifier.background(accent.fill)
                },
            )
            .clickable(enabled = enabled, onClick = onPress)
            .testTag(testTag)
            .semantics {
                role = Role.Button
                if (!enabled) disabled()
            },
        contentAlignment = Alignment.Center,
    ) {
        val ink = when {
            !enabled -> meta
            destructive -> red
            else -> accent.onFill
        }
        Row(
            Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (iconKey.isNotEmpty()) {
                Box(Modifier.clearAndSetSemantics { }) { CentraidIcon(iconKey = iconKey, tint = ink, size = 20.dp) }
            }
            Text(label, style = kitTextStyle(KitType.Key), color = ink, textAlign = TextAlign.Center)
        }
    }
}

/** A room's title: the `title` rung (a sheet's is the `section` rung), a heading to a screen reader. */
@Composable
internal fun RoomTitle(title: String, modifier: Modifier = Modifier, rung: KitType = KitType.Title) {
    KitText(
        title,
        rung,
        Surface.ink,
        modifier = modifier.semantics { heading() },
        maxLines = 2,
    )
}

/** THE STATUS HOST: one quiet line, drawn only when there is something to say. */
@Composable
public fun StatusLine(status: String, modifier: Modifier = Modifier) {
    if (status.isEmpty()) return
    Box(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .kitStatusPill(acts = false)
            .testTag("room-status"),
    ) {
        KitText(status, KitType.Row, Surface.ink)
    }
}

private val StatusSentenceInset = 10.dp
private val StatusVerbInset = 6.dp

/** A solid capsule sized to its words, or a card for a refusal, over the page and above its bar. */
@Composable
public fun Modifier.kitStatusPill(
    acts: Boolean = true,
    refused: Boolean = false,
    card: Boolean = false,
    vertical: Dp = StatusSentenceInset,
): Modifier {
    // At the largest text a fully round shape would clip the first and last letters of a wrapped sentence.
    val largest = rememberLargestText()
    val shape = when {
        refused -> RoundedCornerShape(12.dp)
        largest || card -> RoundedCornerShape(CentraidScale.cardRadius.dp)
        else -> RoundedCornerShape(50)
    }
    return padding(vertical = 8.dp)
        .heightIn(min = KitGeometry.ROW_MIN)
        .shadow(6.dp, shape)
        .background(Surface.card, shape)
        .border(CentraidGeometry.HAIRLINE.dp, Surface.border, shape)
        .padding(start = 16.dp, end = if (largest || !acts) 16.dp else StatusVerbInset, top = vertical, bottom = vertical)
}

/**
 * WHEN A DONE-LINE GOES (ruling R4): Rust says which lines are done-lines ([StatusKind]); only
 * those fade, after `CentraidGeometry.STATUS_FADE_SECONDS`, and not while a screen reader is on,
 * since TalkBack's focus on the line cannot be read from Compose. A refusal, a failure and
 * progress never fade.
 */
public fun statusLineFades(kind: StatusKind, screenReaderOn: Boolean): Boolean =
    kind == StatusKind.STATUS_KIND_DONE && !screenReaderOn

/**
 * THE MESSAGE THAT WENT, by itself or by a swipe. Kept while a page covers this one, so it does not
 * come back with the page.
 */
@Composable
private fun rememberGoneMessage(message: String, kind: StatusKind): MutableState<String?> {
    val context = LocalContext.current
    val screenReaderOn = remember(context) {
        (context.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager)?.isTouchExplorationEnabled == true
    }
    val gone = rememberSaveable { mutableStateOf<String?>(null) }
    LaunchedEffect(message, kind, screenReaderOn) {
        if (gone.value == message) return@LaunchedEffect
        gone.value = null
        if (statusLineFades(kind, screenReaderOn)) {
            delay(CentraidGeometry.STATUS_FADE_SECONDS * 1000L)
            gone.value = message
        }
    }
    return gone
}

/** Any status line goes on a swipe down or sideways, and for a screen reader on a "Dismiss" action. */
@Composable
internal fun Modifier.statusDismissible(key: Any?, onDismiss: () -> Unit): Modifier {
    val density = LocalDensity.current
    return pointerInput(key) {
        var dx = 0f
        var dy = 0f
        detectDragGestures(
            onDragStart = { dx = 0f; dy = 0f },
            onDragEnd = { if (statusLineSwipeDismisses(dx / density.density, dy / density.density)) onDismiss() },
        ) { change, amount ->
            change.consume()
            dx += amount.x
            dy += amount.y
        }
    }.semantics { customActions = listOf(CustomAccessibilityAction(KitWords.DISMISS) { onDismiss(); true }) }
}

/** The swipe that dismisses a status line, in dp: down or sideways; an upward drag or a nudge does not. */
public fun statusLineSwipeDismisses(dxDp: Float, dyDp: Float): Boolean =
    dyDp >= 28f || kotlin.math.abs(dxDp) >= 56f

@Composable
public fun StatusLine(
    line: StatusLineMessage?,
    modifier: Modifier = Modifier,
    actTag: String = "room-status-act",
    onAct: (() -> Unit)? = null,
) {
    if (line == null || line.sentence.isEmpty()) return
    val message = "${line.seq} ${line.kind} ${line.sentence} ${line.action_label}"
    var gone by rememberGoneMessage(message, line.kind)
    AnimatedVisibility(visible = gone != message, modifier = modifier, exit = fadeOut()) {
    Box(Modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER), contentAlignment = Alignment.Center) {
    val below = statusVerbStandsBelow(line.action_label) && onAct != null
    val beside = line.action_label.isNotEmpty() && onAct != null && !below
    val pill = Modifier
        .kitStatusPill(acts = beside, refused = line.refused, card = below, vertical = if (beside) 0.dp else StatusSentenceInset)
        .testTag("room-status-line")
        .statusDismissible(message) { gone = message }
    if (below && onAct != null) {
        Column(pill) {
            KitText(line.sentence, KitType.Row, Surface.ink)
            UndoPill(line.action_label, onAct, actTag, below = true)
        }
        return@Box
    }
    Row(pill, verticalAlignment = Alignment.CenterVertically) {
        KitText(
            line.sentence,
            KitType.Row,
            Surface.ink,
            Modifier.weight(1f, fill = false).padding(vertical = if (beside) StatusSentenceInset else 0.dp),
        )
        if (beside && onAct != null) {
            UndoPill(line.action_label, onAct, actTag)
        }
    }
    }
    }
}

/** A key of a few words has no room beside the sentence. */
internal fun statusVerbStandsBelow(label: String): Boolean = label.length > 14

/** UNDO, a small filled ink pill at the capsule's trailing end. */
@Composable
internal fun UndoPill(label: String, onClick: () -> Unit, tag: String, below: Boolean = false) {
    Box(
        Modifier
            .heightIn(min = KitGeometry.ROW_MIN)
            .clickable(onClick = onClick)
            .padding(start = if (below) 0.dp else 12.dp, top = StatusVerbInset, bottom = StatusVerbInset)
            .testTag(tag)
            .semantics { role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .testTag("$tag-pill")
                .clip(RoundedCornerShape(if (below) CornerSize(16.dp) else CornerSize(50)))
                .background(Surface.ink)
                .heightIn(min = 32.dp)
                .padding(horizontal = 14.dp, vertical = 4.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                label,
                style = kitTextStyle(KitType.Action),
                color = centraidColor("onAccent"),
                maxLines = if (below) Int.MAX_VALUE else 1,
                softWrap = below,
            )
        }
    }
}

/**
 * THE STATUS LINE WITH A BAR: one clause, a DETERMINATE bar under it while
 * work with a known size runs ([permille], null for none — never a spinner),
 * and at most one text verb ([actionLabel]). A swipe ([onDismiss]) hides it. A refusal is `net` ink. Every word is the caller's
 * state's; drawn only when there is a sentence.
 */
@Composable
public fun ProgressStatusLine(
    sentence: String,
    modifier: Modifier = Modifier,
    permille: Int? = null,
    refused: Boolean = false,
    actionLabel: String = "",
    onAct: () -> Unit = {},
    onDismiss: () -> Unit = {},
    testTag: String = "room-progress-line",
    leadingIcon: String = "",
) {
    if (sentence.isEmpty()) return
    Column(modifier.fillMaxWidth().padding(horizontal = KitGeometry.GUTTER).kitStatusPill().statusDismissible(sentence, onDismiss).testTag(testTag)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            // A mark before the sentence (FirstImports draws a green check once the work is done).
            if (leadingIcon.isNotEmpty()) {
                CentraidIcon(iconKey = leadingIcon, tint = StateColor.Green.text, size = 18.dp)
                Spacer(Modifier.width(10.dp))
            }
            KitText(
                sentence,
                KitType.Row,
                if (refused) StateColor.Red.text else Surface.ink,
                maxLines = 2,
                modifier = Modifier.weight(1f),
            )
            if (actionLabel.isNotEmpty()) {
                Text(
                    actionLabel,
                    style = kitTextStyle(KitType.Key),
                    color = Surface.ink,
                    modifier = Modifier
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .clickable(onClick = onAct)
                        .padding(horizontal = 12.dp, vertical = 10.dp)
                        .testTag("$testTag-act")
                        .semantics { role = Role.Button },
                )
            }
        }
        if (permille != null) {
            KitProgressBar(
                label = sentence,
                fraction = permille.coerceIn(0, 1000) / 1000f,
                ink = "textSoft",
                modifier = Modifier.padding(top = 4.dp),
            )
        }
    }
}

/**
 * AN ICON-ONLY KEY: a 44dp target, a 36dp plate, one catalog mark, and the
 * label as its whole description (the mark itself says nothing).
 */
@Composable
public fun IconKey(
    iconKey: String,
    label: String,
    testTag: String,
    modifier: Modifier = Modifier,
    bordered: Boolean = true,
    enabled: Boolean = true,
    tint: Color? = null,
    /** The key grows with the text, as iOS's does: Home's vault gear. */
    grows: Boolean = false,
    solid: Boolean = false,
    onPress: () -> Unit,
) {
    val factor = if (grows) textGrowth() else 1f
    // A KEY IS A TONAL CIRCLE (#1173): Material 3 Expressive draws elevation as tone, so the key
    // is the card colour on a hairline, never a shadow.
    val card = Surface.card
    val border = Surface.border
    val ink = if (enabled) tint ?: Surface.ink else Surface.meta
    Box(
        modifier
            .size(KitGeometry.ROW_MIN * factor)
            .clip(CircleShape)
            .clickable(enabled = enabled, onClick = onPress)
            .testTag(testTag)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
                if (!enabled) disabled()
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .size(38.dp * factor)
                .then(
                    if (bordered) {
                        Modifier.clip(CircleShape).background(card).border(KitGeometry.HAIRLINE, border, CircleShape)
                    } else {
                        Modifier
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            CentraidIcon(iconKey = iconKey, tint = ink, size = 18.dp * factor, solid = solid)
        }
    }
}

/**
 * THE HEADER'S VERB (#1173): the app's create verb ("Plus") is a filled key in ink in every app,
 * the page's words on its fill, the one filled element in the header; any other verb (Photos'
 * Select) is the plain tonal key.
 */
@Composable
internal fun HeaderVerb(action: RoomAction) {
    if (action.iconKey == "Plus") {
        HeaderAddKey(action.iconKey, action.label, action.testTag, onPress = action.onPress)
    } else {
        HeaderKey(action.iconKey, action.label, action.testTag, onPress = action.onPress)
    }
}

/**
 * A HEADER KEY, as the Android boards draw it: a 48dp circle in the glass-key white with a soft
 * shadow and no hairline. [active] is a funnel with a filter on, filled in ink.
 */
@Composable
public fun HeaderKey(
    iconKey: String,
    label: String,
    testTag: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    active: Boolean = false,
    tint: Color? = null,
    /** What a screen reader hears after the label while the key is lit ("PDFs"): colour alone never says it. */
    state: String = "",
    onPress: () -> Unit,
) {
    val dark = centraidDark()
    val plate = when {
        active -> Surface.ink
        LocalBandOpaqueFallback.current -> Surface.card
        else -> Surface.card.copy(alpha = KEY_GLASS_ALPHA)
    }
    val ink = when {
        !enabled -> Surface.meta
        active -> Surface.page
        else -> tint ?: Surface.ink
    }
    Box(
        modifier
            .size(KitGeometry.HEADER_KEY)
            .shadow(
                elevation = 2.dp,
                shape = CircleShape,
                clip = false,
                ambientColor = Color.Black.copy(alpha = if (dark) 0.12f else 0.045f),
                spotColor = Color.Black.copy(alpha = if (dark) 0.16f else 0.065f),
            )
            .clip(CircleShape)
            .background(plate)
            .clickable(enabled = enabled, onClick = onPress)
            .testTag(testTag)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
                if (state.isNotEmpty()) stateDescription = state
                if (!enabled) disabled()
            },
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(iconKey = iconKey, tint = ink, size = 20.dp)
    }
}

/** The app's create key: a 48dp circle filled in the app's ink. */
@Composable
public fun HeaderAddKey(
    iconKey: String,
    label: String,
    testTag: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onPress: () -> Unit,
) {
    val ink = appAccent("")
    Box(
        modifier
            .size(KitGeometry.HEADER_KEY)
            .alpha(if (enabled) 1f else DISABLED_KEY_ALPHA)
            .clip(CircleShape)
            .background(ink.fill)
            .clickable(enabled = enabled, onClick = onPress)
            .testTag(testTag)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
                if (!enabled) disabled()
            },
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(iconKey = iconKey.ifEmpty { "Plus" }, tint = ink.onFill, size = 22.dp)
    }
}

/**
 * A PAGE'S BACK KEY: a 48dp target holding the chevron alone, no fill and no border. The parent's
 * name is what TalkBack says ([label]).
 */
@Composable
public fun BackKey(label: String, testTag: String, modifier: Modifier = Modifier, onPress: () -> Unit) {
    Box(
        modifier
            .size(KitGeometry.HEADER_KEY)
            .clip(CircleShape)
            .clickable(onClick = onPress)
            .testTag(testTag)
            .clearAndSetSemantics {
                contentDescription = label
                role = Role.Button
            },
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(iconKey = "ChevronLeft", tint = Surface.ink, size = 22.dp)
    }
}

/**
 * THE BACK KEY BESIDE A TITLE: centred on the row while the title and its line are one line each, and
 * level with the title's first line once either wraps (large text), so the chevron does not float
 * down the block. [rung] is the title's, whose line height and the column's 8dp top padding place it.
 */
@Composable
internal fun RowScope.TitleBackKey(label: String, testTag: String, wrapped: Boolean, rung: KitType, onPress: () -> Unit) {
    if (!wrapped) {
        BackKey(label, testTag, onPress = onPress)
        return
    }
    val firstLine = with(LocalDensity.current) { kitTextStyle(rung).lineHeight.toDp() }
    BackKey(
        label,
        testTag,
        Modifier.align(Alignment.Top).padding(top = (TITLE_TOP_PAD + firstLine / 2 - KitGeometry.HEADER_KEY / 2).coerceAtLeast(0.dp)),
        onPress,
    )
}

internal val TITLE_TOP_PAD = 8.dp

/**
 * A PUSHED PAGE'S HEADER ROW: the back key, the title and under it one line, the page's keys at the
 * end, all on one row 72dp tall at least. A long title wraps and the row grows with it.
 * [below] sits between the title and the line (a folder's crumbs).
 */
@Composable
public fun PageHeaderRow(
    title: String,
    backLabel: String,
    backTag: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    subtitle: String = "",
    subtitleTag: String? = null,
    titleColor: Color? = null,
    titleIcon: String = "",
    titleTag: String? = null,
    below: (@Composable () -> Unit)? = null,
    keys: @Composable () -> Unit = {},
) {
    var titleWraps by remember(title) { mutableStateOf(false) }
    var subtitleWraps by remember(subtitle) { mutableStateOf(false) }
    val titleLines = if (rememberLargestText()) Int.MAX_VALUE else TITLE_MAX_LINES
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = KitGeometry.HEADER_ROW_MIN)
            .padding(start = 4.dp, end = KitGeometry.GUTTER),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        TitleBackKey(backLabel, backTag, titleWraps || subtitleWraps, KitType.AppTitle, onBack)
        Column(Modifier.weight(1f).padding(vertical = TITLE_TOP_PAD)) {
            if (title.isNotEmpty()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (titleIcon.isNotEmpty() && titleColor != null) {
                        CentraidIcon(titleIcon, tint = titleColor, size = 24.dp, modifier = Modifier.padding(end = 8.dp))
                    }
                    KitText(
                        title,
                        KitType.AppTitle,
                        titleColor ?: Surface.ink,
                        modifier = Modifier.semantics { heading() }.let { if (titleTag != null) it.testTag(titleTag) else it },
                        maxLines = titleLines,
                        onTextLayout = { titleWraps = it.lineCount > 1 },
                    )
                }
            }
            below?.invoke()
            if (subtitle.isNotEmpty()) {
                KitText(
                    subtitle,
                    KitType.Subtitle,
                    Surface.body,
                    if (subtitleTag != null) Modifier.testTag(subtitleTag) else Modifier,
                    onTextLayout = { subtitleWraps = it.lineCount > 1 },
                )
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) { keys() }
    }
}

/** A long title stops at three lines unless the text is at its largest. */
internal const val TITLE_MAX_LINES = 3

private const val KEY_GLASS_ALPHA = 0.8f

/** A disabled create key fades as iOS's does (`KitAccentKey`). */
internal const val DISABLED_KEY_ALPHA = 0.4f

/** How much a glyph grows beside its text: with the font scale, to at most 1.75 times. */
@Composable
internal fun textGrowth(): Float = LocalDensity.current.fontScale.coerceIn(1f, 1.75f)
