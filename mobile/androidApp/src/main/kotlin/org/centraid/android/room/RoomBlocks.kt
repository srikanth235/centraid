package org.centraid.android.room

import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.wrapContentWidth
import centraid.core.v1.RoomProseTapped
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.drawscope.Stroke
import org.centraid.android.glance.widgetPaint
import org.centraid.android.kit.KitMenu
import org.centraid.android.kit.KitChoiceMenu
import org.centraid.android.kit.MetaLine
import org.centraid.android.kit.KitMenuItem
import org.centraid.android.kit.KitMenuCheck
import org.centraid.android.kit.KitMenuAction
import org.centraid.android.kit.KitMenuDivider
import org.centraid.android.kit.KIT_MENU_LEAD
import org.centraid.android.kit.KIT_MENU_WORDS
import org.centraid.android.kit.OutlineButton
import androidx.compose.ui.graphics.compositeOver
import org.centraid.android.kit.RowLift
import org.centraid.android.kit.LocalRowGround
import org.centraid.android.kit.filledClickable
import org.centraid.android.kit.LocalAppAccentId
import org.centraid.android.kit.SheetRoom
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.layout
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomCanvasEvent
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomCheck
import centraid.core.v1.RoomCheckState
import centraid.core.v1.RoomChip
import centraid.core.v1.MemberWidgetTone
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomConfirm
import centraid.core.v1.RoomEmpty
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFactKind
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomFigure
import centraid.core.v1.RoomHero
import centraid.core.v1.RoomMark
import centraid.core.v1.RoomMedia
import centraid.core.v1.RoomMediaKind
import centraid.core.v1.RoomMenu
import centraid.core.v1.RoomMenuItem
import centraid.core.v1.RoomProgress
import centraid.core.v1.RoomProse
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import centraid.core.v1.RoomSectionStyle
import centraid.core.v1.RoomTiles
import centraid.core.v1.RoomTone
import centraid.core.v1.RoomTrash
import centraid.core.v1.RoomWall
import org.centraid.android.kit.CentraidIcon
import org.centraid.android.kit.CentraidRow
import org.centraid.android.kit.ConfirmSheet
import org.centraid.android.kit.ContentImage
import org.centraid.android.kit.TILE_IMAGE_MAX_DIMENSION
import org.centraid.android.kit.PosterImage
import org.centraid.android.kit.rememberStoredPoster
import org.centraid.android.kit.CourtyardLoader
import org.centraid.android.kit.CourtyardMarkView
import org.centraid.android.kit.DISABLED_KEY_ALPHA
import org.centraid.android.kit.IconKey
import org.centraid.android.kit.InkButton
import org.centraid.android.kit.HoldGridText
import org.centraid.android.kit.KitChip
import org.centraid.android.kit.KitGeometry
import org.centraid.android.kit.KitLink
import org.centraid.android.kit.hueColor
import org.centraid.android.kit.centraidResource
import org.centraid.android.R
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import centraid.core.v1.RoomShare
import centraid.core.v1.RoomAction
import centraid.core.v1.RoomActions
import org.centraid.android.kit.KitPillButton
import org.centraid.android.kit.KitProgressBar
import org.centraid.android.kit.KitRowAction
import org.centraid.android.kit.KitSegment
import org.centraid.android.kit.KitSegmented
import org.centraid.android.kit.grown
import org.centraid.android.kit.rememberLargestText
import org.centraid.android.kit.KitSwipeRow
import org.centraid.android.kit.KitText
import org.centraid.android.kit.KitTile
import org.centraid.android.kit.KitType
import org.centraid.android.kit.KitWords
import org.centraid.android.kit.SheetRow
import org.centraid.android.kit.StateColor
import org.centraid.android.kit.Surface
import org.centraid.android.kit.rememberInsetPress
import org.centraid.android.kit.appAccent
import org.centraid.android.kit.kitCard
import org.centraid.android.kit.navigationChevron
import org.centraid.android.kit.KitSwitch
import org.centraid.android.kit.kitTextStyle
import org.centraid.android.kit.menuOrdered
import org.centraid.android.kit.menuTestIds
import org.centraid.android.kit.KitMenuOption
import org.centraid.android.kit.KitEmptyCard
import org.centraid.android.theme.centraidColor
import org.centraid.android.theme.centraidDark
import org.centraid.android.theme.centraidType
import org.centraid.design.CentraidScale
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.TextUnit

@Composable
internal fun RoomBlockView(
    block: RoomBlock,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    onCanvas: (RoomCanvasEvent) -> Unit = {},
    bringIntoViewBottomInset: Dp = 0.dp,
) {
    when {
        block.hero != null -> RoomHeroBlock(block.hero!!, onTap, modifier, onChange)
        block.section != null -> RoomSectionBlock(
            block.section!!,
            onTap,
            onChange,
            modifier,
            onCanvas,
            bringIntoViewBottomInset,
        )
        block.row != null -> RoomRowBlock(block.row!!, onTap, modifier = modifier)
        block.facts != null -> RoomFactsBlock(block.facts!!, onTap, modifier, onChange)
        block.form != null -> RoomFormBlock(block.form!!, onTap, onChange, modifier, bringIntoViewBottomInset)
        block.choice != null -> CompositionLocalProvider(
            LocalFlatFields provides (LocalFlatFields.current || LocalBlockInCard.current),
        ) {
            RoomChoiceBlock(
                block.choice!!,
                onChange,
                modifier.padding(
                    horizontal = when {
                        LocalBlockInCard.current -> KitGeometry.CARD_INSET
                        LocalBlockInSection.current -> 0.dp
                        else -> KitGeometry.GUTTER
                    },
                ),
            )
        }
        block.figure != null -> RoomFigureBlock(block.figure!!, onTap, modifier)
        block.prose != null -> RoomProseBlock(block.prose!!, onTap, modifier, onCanvas = onCanvas)
        block.media != null -> RoomMediaBlock(block.media!!, onTap, modifier)
        block.progress != null -> RoomProgressBlock(block.progress!!, onTap, modifier)
        block.empty != null -> RoomEmptyBlock(block.empty!!, onTap, modifier)
        block.wall != null -> RoomWallBlock(block.wall!!, onTap, modifier)
        block.tiles != null -> RoomTilesBlock(block.tiles!!, onTap, modifier)
        block.widgets != null -> RoomWidgetsBlock(block.widgets!!, onTap, modifier)
        block.category_grid != null -> RoomCategoryGridBlock(block.category_grid!!, onTap, modifier)
        block.intro != null -> RoomIntroBlock(block.intro!!, onTap, modifier)
        block.setup != null -> RoomSetupBlock(block.setup!!, onTap, modifier)
        block.widget_preview != null -> org.centraid.android.glance.MemberPreview(block.widget_preview!!, modifier)
        block.widget_gallery != null -> org.centraid.android.glance.MemberGallery(block.widget_gallery!!, onTap, modifier)
        block.photo_shelves != null -> RoomPhotoShelvesBlock(block.photo_shelves!!, onTap, modifier)
        block.health_metrics != null -> RoomHealthMetricsBlock(block.health_metrics!!, onTap, modifier)
        block.month != null -> RoomMonthBlock(block.month!!, onTap, modifier)
        block.sets != null -> RoomSetsBlock(block.sets!!, onTap, onChange, modifier, bringIntoViewBottomInset)
        block.trash != null -> RoomTrashBlock(block.trash!!, onTap, modifier)
        block.confirm != null -> RoomConfirmBlock(block.confirm!!, onTap, modifier)
        block.menu != null -> RoomMenuBlock(block.menu!!, onTap, modifier)
        block.attachments != null -> RoomAttachmentsBlock(block.attachments!!, onTap, modifier)
        block.says != null -> RoomSaysBlock(block.says!!, onTap, modifier)
        block.earlier_versions != null -> RoomEarlierVersionsBlock(block.earlier_versions!!, onTap, modifier)
        block.origin != null -> RoomOriginBlock(block.origin!!, onTap, modifier)
        block.calendar_grid != null -> CalendarGridCanvas(block.calendar_grid!!, onTap, onCanvas, modifier)
        block.photo_grid != null -> PhotoGridCanvas(block.photo_grid!!, onTap, onChange, onCanvas, modifier, bringIntoViewBottomInset)
        block.note_editor != null -> NoteEditorCanvas(block.note_editor!!, onTap, onChange, onCanvas, modifier)
        block.chart != null -> ChartCanvas(block.chart!!, onCanvas, modifier)
        block.made != null -> RoomMadeBlock(block.made!!, onTap, modifier)
        block.locker_code != null -> RoomLockerCodeBlock(block.locker_code!!, onTap, modifier)
        block.actions != null -> RoomActionsBlock(block.actions!!, onTap, modifier)
        block.tags != null -> RoomTagsBlock(block.tags!!, onTap, onChange, modifier)
        block.notice != null -> RoomNoticeBlock(block.notice!!, modifier)
        block.banner != null -> RoomBannerBlock(block.banner!!, modifier, onTap)
        block.doc_cards != null -> RoomDocCardsBlock(block.doc_cards!!, onTap, modifier)
        block.photo_circle != null -> PhotoCircleCanvas(block.photo_circle!!, onCanvas, modifier)
        block.photo_crop != null -> PhotoEditBlock(block.photo_crop!!, onTap, onChange, onCanvas, modifier)
        block.pdf_pages != null -> RoomPdfPagesBlock(block.pdf_pages!!, onTap, onChange, modifier)
        block.pdf_page != null -> PdfPageCanvas(block.pdf_page!!, onTap, onChange, onCanvas, modifier)
        block.signature != null -> RoomSignatureBlock(block.signature!!, onTap, onCanvas, modifier)
    }
}

@Composable
internal fun RoomHairline(startIndent: Dp = 0.dp) {
    Spacer(
        Modifier
            .padding(start = startIndent)
            .fillMaxWidth()
            .height(KitGeometry.HAIRLINE)
            .background(Surface.line),
    )
}

@Composable
internal fun roomToneColor(tone: RoomTone): Color = when (tone) {
    RoomTone.ROOM_TONE_SEAM, RoomTone.ROOM_TONE_WARNING -> StateColor.Amber.text
    RoomTone.ROOM_TONE_NET -> StateColor.Green.text
    RoomTone.ROOM_TONE_ACCENT -> appAccent().text
    RoomTone.ROOM_TONE_ALERT -> StateColor.Red.text
    else -> Surface.ink
}

// RoomTone and RoomChip are passed directly to kit/Rows.kt.

/** Room glyphs, category tiles and square initials share the same corner proportion. */
internal fun roomMarkShape(side: Dp): RoundedCornerShape = RoundedCornerShape(side * 0.28f)

@Composable
internal fun RoomMarkView(
    mark: RoomMark,
    onTap: (String) -> Unit,
    size: Dp = 36.dp,
    modifier: Modifier = Modifier,
    description: String = "",
) {
    val side = size.grown()
    when {
        mark.glyph?.mark != null -> {
            CourtyardMarkView(mark.glyph!!.mark, modifier, size = side, description = "")
        }
        mark.glyph != null -> {
            val glyph = mark.glyph!!
            val accent = appAccent()
            val hue = glyph.hue_key.takeIf { it.isNotEmpty() }?.let { hueColor(it) }
            val solid = !glyph.tinted
            KitTile(
                iconKey = glyph.icon.ifEmpty { "CheckCircle" },
                modifier = modifier,
                size = side,
                fill = if (solid) hue else hue?.copy(alpha = 0.14f) ?: accent.wash(centraidDark()),
                tint = if (solid) null else hue ?: accent.text,
                shape = roomMarkShape(side),
                iconSize = side * 0.52f,
            )
        }
        mark.thumb != null -> {
            val thumb = mark.thumb!!
            val edge = Surface.border
            Box(
                modifier
                    .size(side)
                    .clip(RoundedCornerShape(8.dp))
                    .background(Surface.fill)
                    .drawWithContent {
                        drawContent()
                        drawRoundRect(edge, style = Stroke(KitGeometry.HAIRLINE.toPx()), cornerRadius = CornerRadius(8.dp.toPx()))
                    }
                    .semantics { if (thumb.alt.isNotEmpty()) contentDescription = thumb.alt },
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(iconKey = "Image", tint = Surface.meta, size = (side.value * 0.5f).dp)
                val docPreview = rememberDocPreview(thumb)
                if (docPreview is DocPreview.Picture) {
                    ContentImage(docPreview.path, maxDimension = with(LocalDensity.current) { side.roundToPx() })
                }
                LocalSearchPhotoPaths.current[thumb.ref]?.let { path ->
                    ContentImage(path, maxDimension = with(LocalDensity.current) { side.roundToPx() })
                }
            }
        }
        mark.initials != null -> {
            val initials = mark.initials!!
            val state = StateColor.entries.firstOrNull { initials.hue_key == "state.${it.name.lowercase()}" }
            val solid = state != null
            val hue = if (initials.hue_key.isEmpty() || solid) null else hueColor(initials.hue_key, initials = true)
            val ground = if (state != null) state.fill else hue?.copy(alpha = 0.16f) ?: Surface.fill
            val appInk = if (initials.hue_key.removePrefix("app.") in APP_IDS) org.centraid.android.kit.appAccent(initials.hue_key.removePrefix("app.")).text else null
            val letter = if (solid) Color.White else appInk ?: hue ?: Surface.body
            val shape = if (initials.round) CircleShape else roomMarkShape(side)
            Box(
                modifier
                    .size(side)
                    .clip(shape)
                    .background(ground)
                    .clearAndSetSemantics { },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    initials.text,
                    color = letter,
                    fontSize = with(LocalDensity.current) { (side * 0.42f).toSp() },
                    lineHeight = with(LocalDensity.current) { (side * 0.5f).toSp() },
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                )
                LocalSearchPhotoPaths.current[initials.photo]?.let { path ->
                    ContentImage(path, maxDimension = TILE_IMAGE_MAX_DIMENSION)
                }
            }
        }
        mark.dot != null -> Box(modifier.size(side).testTag("room-dot"), contentAlignment = Alignment.Center) {
            Box(Modifier.size(12.dp).background(hueColor(mark.dot!!.hue_key), CircleShape))
        }
        mark.check != null -> RoomCheckView(mark.check!!, onTap, modifier, description)
    }
}

@Composable
internal fun RoomCheckView(
    check: RoomCheck,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    description: String = "",
) {
    val ink = appAccent()
    val accent = if (check.hue_key.isEmpty()) ink.fill else hueColor(check.hue_key)
    val shape = if (check.square) RoundedCornerShape(6.dp.grown()) else CircleShape
    val press = rememberInsetPress()
    val face = Modifier.size(22.dp.grown()).then(press.face(shape, filled = check.state == RoomCheckState.ROOM_CHECK_STATE_ON))
    Box(
        modifier
            .size(maxOf(KitGeometry.ROW_MIN, 22.dp.grown()))
            .then(press.button(check.selector_id.isNotEmpty(), Role.Checkbox) { onTap(check.selector_id) })
            .testTag(check.selector_id.ifEmpty { "room-check" })
            .semantics {
                role = Role.Checkbox
                if (description.isNotEmpty()) contentDescription = description
                val state = when (check.state) {
                    RoomCheckState.ROOM_CHECK_STATE_ON -> ToggleableState.On
                    RoomCheckState.ROOM_CHECK_STATE_MIXED, RoomCheckState.ROOM_CHECK_STATE_PARTIAL -> ToggleableState.Indeterminate
                    else -> ToggleableState.Off
                }
                toggleableState = state
                if (!check.square) {
                    stateDescription = when (state) {
                        ToggleableState.On -> "Completed"
                        ToggleableState.Indeterminate -> "Partially completed"
                        ToggleableState.Off -> "Not completed"
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        when (check.state) {
            RoomCheckState.ROOM_CHECK_STATE_ON -> Box(
                face.background(accent),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon("Check", tint = ink.onFill, size = 14.dp.grown())
            }
            RoomCheckState.ROOM_CHECK_STATE_MIXED -> Box(
                face.background(Surface.fill).border(1.5.dp, Surface.border, shape),
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.width(10.dp.grown()).height(2.dp.grown()).background(Surface.meta))
            }
            RoomCheckState.ROOM_CHECK_STATE_PARTIAL -> Box(
                face.border(1.5.dp, accent, shape),
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(10.dp.grown()).clip(shape).background(accent))
            }
            else -> Box(face.border(1.5.dp, if (check.hue_key.isEmpty()) Surface.meta else accent, shape))
        }
    }
}

/** A person's round mark with a camera on its edge; a tap on either offers its menu. */
@Composable
private fun RoomPhotoFace(hero: RoomHero, onTap: (String) -> Unit) {
    val menu = hero.mark_menu ?: return
    var open by remember { mutableStateOf(false) }
    Box(
        Modifier
            .clip(RoundedCornerShape(16.dp))
            .clickable(role = Role.Button) { open = true }
            .semantics { contentDescription = hero.mark_menu_label }
            .testTag(menu.selector_id),
    ) {
        Box(Modifier.padding(4.dp)) { hero.mark?.let { RoomMarkView(it, onTap, size = 96.dp) } }
        Box(
            Modifier.align(Alignment.BottomEnd).size(32.dp).background(appAccent().fill, CircleShape),
            contentAlignment = Alignment.Center,
        ) { CentraidIcon("Camera", tint = appAccent().onFill, size = 17.dp) }
        RoomDropdownMenu(menu = menu, expanded = open, onDismiss = { open = false }, onTap = { id -> open = false; onTap(id) })
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RoomHeroBlock(
    hero: RoomHero,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    onChange: (RoomChange) -> Unit,
) {
    val round = hero.mark?.initials?.round == true
    val checkMarked = hero.mark?.check != null
    val editableCheck = checkMarked && hero.title_edit != null
    val beside = hero.mark != null && (checkMarked || (hero.carded && !hero.leading))
    val centred = !hero.leading && !hero.carded
    val lineUp = if (centred) TextAlign.Center else TextAlign.Start
    Row(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 12.dp)
            .testTag("block-hero"),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        if (editableCheck) {
            Box(Modifier.heightIn(min = 48.dp), contentAlignment = Alignment.Center) {
                RoomMarkView(hero.mark!!, onTap, size = 28.dp, description = hero.title)
            }
        } else if (checkMarked) {
            val firstLine = with(LocalDensity.current) { kitTextStyle(KitType.Hero).lineHeight.toDp() }
            RoomMarkView(hero.mark!!, onTap, size = 28.dp, modifier = Modifier.offset(y = (firstLine - maxOf(KitGeometry.ROW_MIN, 22.dp.grown())) / 2), description = hero.title)
        } else if (beside) {
            RoomMarkView(hero.mark!!, onTap, size = 48.dp, description = hero.title)
        }
        Column(
            Modifier.weight(1f),
            horizontalAlignment = if (centred) Alignment.CenterHorizontally else Alignment.Start,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            val joined = hero.joined_mark
            if (joined != null) {
                Row(
                    Modifier.clearAndSetSemantics {},
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    hero.mark?.let { RoomMarkView(it, onTap, size = 64.dp) }
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        CentraidIcon("Transfer", tint = Surface.ink, size = 22.dp)
                        KitText(hero.joined_label, KitType.Meta, Surface.meta)
                    }
                    RoomMarkView(joined, onTap, size = 64.dp)
                }
            } else if (hero.mark_menu != null) {
                RoomPhotoFace(hero, onTap)
            } else if (!beside) {
                hero.mark?.let { RoomMarkView(it, onTap, size = if (round) 96.dp else 72.dp) }
            }
            if (hero.carded && hero.noun.isNotEmpty()) KitText(hero.noun, KitType.Badge, appAccent().text)
            if (hero.leading && hero.chips.isNotEmpty()) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    hero.chips.forEach { chip -> org.centraid.android.kit.StatusChipView(chip) }
                }
            }
            val titleRung = when {
                joined != null -> KitType.Row
                beside && !checkMarked -> KitType.Key
                else -> KitType.Hero
            }
            @Composable
            fun Title(modifier: Modifier = Modifier) {
                val edit = hero.title_edit
                if (edit == null) {
                    KitText(hero.title, titleRung, Surface.ink, modifier.semantics { heading() }, textAlign = lineUp)
                } else {
                    RoomInlineEditor(edit, hero.title, titleRung, onTap, onChange, modifier, lineUp, isTitle = true)
                }
            }
            if (hero.starred.isEmpty()) {
                Title()
            } else {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp, if (centred) Alignment.CenterHorizontally else Alignment.Start),
                    verticalAlignment = if (editableCheck) Alignment.Top else Alignment.CenterVertically,
                ) {
                    Title(Modifier.weight(1f, fill = editableCheck))
                    CentraidIcon(
                        "Star",
                        tint = appAccent().text,
                        size = 18.dp,
                        solid = true,
                        modifier = Modifier
                            .then(if (editableCheck) Modifier.padding(top = (48.dp - 18.dp) / 2) else Modifier)
                            .semantics { contentDescription = hero.starred },
                    )
                }
            }
            hero.body_edit?.let { edit ->
                RoomInlineEditor(edit, edit.field_?.text?.value_.orEmpty(), KitType.Row, onTap, onChange, align = lineUp)
            }
            val heroLines = when {
                hero.noun.isEmpty() || hero.carded -> hero.lines
                hero.lines.isEmpty() -> listOf(hero.noun)
                else -> listOf("${hero.noun} · ${hero.lines.first()}") + hero.lines.drop(1)
            }
            heroLines.forEach { line ->
                KitText(line, KitType.Meta, Surface.body, textAlign = lineUp)
            }
            if (!hero.leading && hero.chips.isNotEmpty()) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    hero.chips.forEach { chip ->
                        org.centraid.android.kit.StatusChipView(chip)
                    }
                }
            }
            hero.primary?.let { primary ->
                KitPillButton(
                    label = primary.label,
                    enabled = primary.enabled,
                    testTag = primary.selector_id.ifEmpty { "hero-primary" },
                    onPress = { onTap(primary.selector_id) },
                    modifier = Modifier.padding(top = 8.dp),
                )
            }
        }
    }
}

@Composable
private fun RoomSection.headingInk(ordinary: Color): Color =
    when (tone) {
        RoomTone.ROOM_TONE_ALERT -> StateColor.Red.text
        RoomTone.ROOM_TONE_ACCENT -> appAccent().text
        else -> ordinary
    }

/** A section drew the card: a figure inside it keeps off its own card and margins. */
internal val LocalBlockInCard = compositionLocalOf { false }

/** A sheet of mutually exclusive options, including the unchecked rows. */
internal val LocalChoiceSheet = compositionLocalOf { false }

/** A block inside a section already stands at the section's gutter. */
internal val LocalBlockInSection = compositionLocalOf { false }

@Composable
internal fun blockMargin(): Dp = if (LocalBlockInSection.current) 0.dp else KitGeometry.GUTTER

@Composable
private fun RoomCardSectionBlock(
    section: RoomSection,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    onCanvas: (RoomCanvasEvent) -> Unit = {},
    bringIntoViewBottomInset: Dp = 0.dp,
) {
    val headed = section.heading.isNotEmpty() || section.count_label.isNotEmpty()
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER, vertical = 6.dp)
            .kitCard()
            .padding(top = if (headed) 0.dp else 8.dp, bottom = if (headed && section.blocks.lastOrNull()?.prose == null) 0.dp else 8.dp)
            .testTag(section.selector_id.ifEmpty { "block-section" }),
    ) {
        if (headed) Row(
            Modifier.fillMaxWidth().padding(start = KitGeometry.CARD_INSET, end = KitGeometry.CARD_INSET, top = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                section.heading,
                style = kitTextStyle(KitType.Key),
                color = section.headingInk(Surface.ink),
                modifier = Modifier.weight(1f).semantics { heading() },
            )
            KitText(section.count_label, KitType.Meta, Surface.meta, Modifier.padding(start = 8.dp))
            section.trailing?.let { trailing ->
                KitLink(
                    label = trailing.label,
                    onClick = { onTap(trailing.selector_id) },
                    dense = true,
                    enabled = trailing.enabled,
                    modifier = Modifier.offset(x = 8.dp).testTag(trailing.selector_id.ifEmpty { "section-trailing" }),
                )
            }
        }
        val rows = section.blocks.mapNotNull { it.row }
        val moves = rows.size == section.blocks.size && rows.any { it.move_selector_id.isNotEmpty() }
        CompositionLocalProvider(LocalBlockInCard provides true) {
            if (moves) {
                ReorderRows(rows, onChange, rowSpacing = 0.dp) { index, lift ->
                    RoomRowBlock(row = rows[index], onTap = onTap, hairline = index < rows.lastIndex, lift = lift)
                }
            } else section.blocks.forEachIndexed { index, child ->
                val last = index == section.blocks.lastIndex
                if (child.row != null) {
                    RoomRowBlock(row = child.row!!, onTap = onTap, hairline = !last)
                } else {
                    RoomBlockView(
                        child,
                        onTap = onTap,
                        onChange = onChange,
                        onCanvas = onCanvas,
                        bringIntoViewBottomInset = bringIntoViewBottomInset,
                    )
                }
                val menu = child.choice?.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU
                if ((child.figure != null || menu) && !last) RoomHairline(startIndent = KitGeometry.CARD_INSET)
            }
        }
    }
}

private val noteListSections = setOf("section/starred", "section/notes", "section/starters")

@Composable
internal fun RoomSection.verticalInset(): Dp {
    val noteList = LocalAppAccentId.current.removePrefix("app.") == "notes" &&
        selector_id in noteListSections
    return if (noteList || hue_key.isNotEmpty()) 0.dp else 6.dp
}

@Composable
internal fun RoomSectionBlock(
    section: RoomSection,
    onTap: (String) -> Unit,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    onCanvas: (RoomCanvasEvent) -> Unit = {},
    bringIntoViewBottomInset: Dp = 0.dp,
    headingOnly: Boolean = false,
) {
    if (section.style == RoomSectionStyle.ROOM_SECTION_STYLE_CARD) {
        RoomCardSectionBlock(section, onTap, onChange, modifier, onCanvas, bringIntoViewBottomInset)
        return
    }
    val inset = section.verticalInset()
    Column(
        modifier
            .fillMaxWidth()
            .padding(
                start = KitGeometry.GUTTER,
                end = KitGeometry.GUTTER,
                top = inset,
                bottom = if (headingOnly) 0.dp else inset,
            )
            .then(
                if (section.style == RoomSectionStyle.ROOM_SECTION_STYLE_TITLE && section.heading.isNotEmpty())
                    Modifier.padding(top = 12.dp) else Modifier,
            )
            .testTag(section.selector_id.ifEmpty { "block-section" }),
    ) {
        if (section.heading.isNotEmpty() || section.trailing != null) {
            val stacked = rememberLargestText()
            val headline: @Composable (Modifier) -> Unit = { headModifier ->
                if (section.heading.isNotEmpty()) {
                    if (section.icon.isNotEmpty()) {
                        CentraidIcon(section.icon, tint = if (section.icon_hue_key.isEmpty()) section.headingInk(Surface.ink) else appAccent(section.icon_hue_key).text, size = 16.dp, modifier = Modifier.padding(end = 6.dp))
                    }
                    when (section.style) {
                        RoomSectionStyle.ROOM_SECTION_STYLE_TITLE -> Text(
                            text = section.heading,
                            style = kitTextStyle(KitType.Section),
                            color = section.headingInk(Surface.ink),
                            modifier = headModifier.semantics { heading() },
                        )
                        RoomSectionStyle.ROOM_SECTION_STYLE_DAY -> Text(
                            section.heading,
                            style = kitTextStyle(KitType.Key),
                            color = section.headingInk(Surface.ink),
                            modifier = headModifier.semantics { heading() },
                        )
                        RoomSectionStyle.ROOM_SECTION_STYLE_EYEBROW -> RoomGroupHeading(
                            section.heading,
                            headModifier.semantics { heading() },
                            ink = section.headingInk(Surface.ink),
                        )
                        else -> Text(
                            text = section.heading,
                            style = kitTextStyle(KitType.Key),
                            color = section.headingInk(if (section.hue_key.isEmpty()) Surface.ink else appAccent(section.hue_key).text),
                            modifier = headModifier.semantics { heading() },
                        )
                    }
                }
            }
            val tail: @Composable (Modifier) -> Unit = { tailModifier ->
                if (section.count_label.isNotEmpty()) {
                    val rung = if (section.style == RoomSectionStyle.ROOM_SECTION_STYLE_DAY) KitType.Row else KitType.Meta
                    KitText(section.count_label, rung, Surface.meta, tailModifier.padding(start = if (stacked) 0.dp else 8.dp))
                }
                section.trailing?.let { trailing ->
                    if (section.hue_key.isNotEmpty()) {
                        KitText(
                            trailing.label,
                            KitType.Meta,
                            Surface.meta,
                            Modifier
                                .heightIn(min = KitGeometry.ROW_MIN)
                                .clickable(enabled = trailing.enabled, role = Role.Button) { onTap(trailing.selector_id) }
                                .wrapContentHeight(Alignment.CenterVertically)
                                .testTag(trailing.selector_id.ifEmpty { "section-trailing" }),
                        )
                    } else {
                        KitLink(
                            label = trailing.label,
                            onClick = { onTap(trailing.selector_id) },
                            dense = true,
                            enabled = trailing.enabled,
                            modifier = Modifier.offset(x = 8.dp).testTag(trailing.selector_id.ifEmpty { "section-trailing" }),
                        )
                    }
                }
                section.menu?.let { menu ->
                    var open by remember { mutableStateOf(false) }
                    Box {
                        QuietRowKey("MoreHoriz", 18.dp, "${KitWords.BAND_MORE}, ${section.heading}", menu.selector_id) { open = true }
                        RoomDropdownMenu(menu = menu, expanded = open, onDismiss = { open = false }, onTap = { id -> open = false; onTap(id) })
                    }
                }
            }
            if (stacked) {
                Column(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 6.dp)) {
                    if (section.heading.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically) { headline(Modifier) }
                    if (section.count_label.isNotEmpty() || section.trailing != null || section.menu != null) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { tail(Modifier) }
                    }
                }
            } else {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .then(
                            if (section.hue_key.isNotEmpty()) Modifier.heightIn(min = KitGeometry.ROW_MIN)
                            else Modifier.padding(top = 8.dp, bottom = 6.dp),
                        ),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (section.heading.isNotEmpty()) headline(Modifier.weight(1f)) else Spacer(Modifier.weight(1f))
                    tail(Modifier)
                }
            }
        }
        if (headingOnly) return@Column
        // THE INLINE ADD ROW is the list's last row, drawn in the list's own card.
        val addRow = section.blocks.lastOrNull()?.form?.takeIf { it.fields.firstOrNull()?.info_selector_id == "capture/info" }
        val listed = if (addRow != null) section.blocks.dropLast(1) else section.blocks
        val tagsTail = listed.lastOrNull()?.tags
        val rowBlocks = if (tagsTail != null && listed.size > 1) listed.dropLast(1) else listed
        val tailTags = if (rowBlocks !== listed) tagsTail else null
        val allRows = section.blocks.isNotEmpty() && rowBlocks.all { it.row != null }
        if (allRows) {
            val rows = rowBlocks.mapNotNull { it.row }
            val flatRows = section.hue_key.isNotEmpty() && !section.grouped
            val closed = addRow == null && tailTags == null
            CompositionLocalProvider(LocalBoxGutter provides 0.dp) {
            Column(Modifier.fillMaxWidth()) {
                ReorderRows(rows, onChange, rowSpacing = if (flatRows) 0.dp else GROUP_GAP) { index, lift ->
                    if (rows[index].box_hue.isNotEmpty()) {
                        RoomRowBlock(row = rows[index], onTap = onTap, hairline = false, lift = lift)
                    } else if (flatRows) {
                        CompositionLocalProvider(LocalMarkInset provides KitGeometry.GUTTER) {
                            RoomRowBlock(
                                row = rows[index],
                                onTap = onTap,
                                modifier = Modifier.bleedPageMargin(),
                                hairline = index < rows.lastIndex || addRow != null,
                                lift = lift,
                            )
                        }
                    } else GroupedRow(first = index == 0, last = index == rows.lastIndex && closed) {
                        RoomRowBlock(row = rows[index], onTap = onTap, hairline = false, lift = lift)
                    }
                }
                if (tailTags != null) {
                    Spacer(Modifier.height(GROUP_GAP))
                    GroupedRow(first = false, last = addRow == null) {
                        RoomTagsBlock(tailTags, onTap, onChange, Modifier.padding(horizontal = KitGeometry.CARD_INSET, vertical = 6.dp), inset = false)
                    }
                }
                if (addRow != null) {
                    val form = @Composable {
                        RoomFormBlock(form = addRow, onTap = onTap, onChange = onChange, bringIntoViewBottomInset = bringIntoViewBottomInset)
                    }
                    if (rows.isNotEmpty()) Spacer(Modifier.height(GROUP_GAP))
                    GroupedRow(first = rows.isEmpty(), last = true) { form() }
                }
            }
            }
        } else if (section.grouped) {
            CompositionLocalProvider(LocalBoxGutter provides 0.dp) {
                Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(GROUP_GAP)) {
                    section.blocks.forEachIndexed { index, child ->
                        GroupedRow(first = index == 0, last = index == section.blocks.lastIndex) {
                            val row = child.row
                            if (row != null) {
                                RoomRowBlock(row, onTap, hairline = false)
                            } else {
                                RoomBlockView(child, onTap = onTap, onChange = onChange, modifier = Modifier.padding(vertical = 8.dp), onCanvas = onCanvas)
                            }
                        }
                    }
                }
            }
        } else {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                sectionCards(section).forEach { blocks ->
                    if (blocks.first().standsInCard()) {
                        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(GROUP_GAP)) {
                            blocks.forEachIndexed { index, child ->
                                GroupedRow(first = index == 0, last = index == blocks.lastIndex) {
                                    CompositionLocalProvider(LocalBlockInCard provides true) {
                                        child.row?.let { RoomRowBlock(it, onTap, hairline = false) }
                                        child.figure?.let { RoomFigureBlock(it, onTap) }
                                    }
                                }
                            }
                        }
                    } else {
                        CompositionLocalProvider(LocalBlockInSection provides true) {
                            RoomBlockView(
                                blocks.single(),
                                onTap = onTap,
                                onChange = onChange,
                                onCanvas = onCanvas,
                                bringIntoViewBottomInset = bringIntoViewBottomInset,
                            )
                        }
                    }
                }
            }
        }
        NextPageFoot(section.next_page_selector_id, section.next_page_failed, onTap)
    }
}

internal val GROUP_GAP = 2.dp

private fun RoomBlock.standsInCard(): Boolean =
    row?.box_hue?.isEmpty() == true || figure?.bare == false

internal fun sectionCards(section: RoomSection): List<List<RoomBlock>> =
    section.blocks.fold(mutableListOf<MutableList<RoomBlock>>()) { cards, block ->
        val open = cards.lastOrNull()?.takeIf { section.hue_key.isEmpty() && block.standsInCard() && it.last().standsInCard() }
        open?.add(block) ?: cards.add(mutableListOf(block))
        cards
    }

/** The side margin of a boxed row: none inside a section, which already stands at the gutter. */
private val LocalBoxGutter = compositionLocalOf { KitGeometry.GUTTER }

private val LocalMarkInset = compositionLocalOf { 12.dp }

private fun Modifier.bleedPageMargin(): Modifier = layout { measurable, constraints ->
    val margin = KitGeometry.GUTTER.roundToPx()
    val placeable = measurable.measure(constraints.copy(maxWidth = constraints.maxWidth + margin, minWidth = constraints.maxWidth + margin))
    layout(constraints.maxWidth, placeable.height) { placeable.place(-margin, 0) }
}

@Composable
internal fun RoomGroupedItems(items: List<RoomRow>, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(GROUP_GAP)) {
        items.forEachIndexed { index, row ->
            GroupedRow(first = index == 0, last = index == items.lastIndex) {
                RoomRowBlock(row = row, onTap = onTap, hairline = false)
            }
        }
    }
}

/** THE ONE GROUP HEADING (Eyebrow sections and the footer blocks): a bold sentence in ink, never in capitals, as iOS draws it. */
@Composable
internal fun RoomGroupHeading(text: String, modifier: Modifier = Modifier, ink: Color = Surface.ink) {
    KitText(text, KitType.Key, ink, modifier)
}

/** One row of Android's grouped list, rounded at the group's ends (the Android boards), white on the page. */
@Composable
internal fun GroupedRow(first: Boolean, last: Boolean, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val top = if (first) CentraidScale.cardRadius.dp else 4.dp
    val bottom = if (last) CentraidScale.cardRadius.dp else 4.dp
    val ground = Surface.card
    Box(modifier.fillMaxWidth().clip(RoundedCornerShape(top, top, bottom, bottom)).background(ground)) {
        CompositionLocalProvider(LocalRowGround provides ground) { content() }
    }
}

private fun tinted(text: String, run: String, ink: Color) = buildAnnotatedString {
    append(text)
    val start = text.indexOf(run)
    if (start >= 0) addStyle(SpanStyle(color = ink), start, start + run.length)
}

internal fun searchHighlighted(
    text: String,
    spans: List<centraid.core.v1.RoomHighlight>,
    ink: Color = Color.Unspecified,
) = buildAnnotatedString {
    append(text)
    spans.forEach { span ->
        val start = span.start.toInt()
        val end = start.toLong() + span.length.toLong()
        if (start >= 0 && end <= text.length && end >= start) {
            addStyle(SpanStyle(fontWeight = FontWeight.SemiBold, color = ink), start, end.toInt())
        }
    }
}

@Composable
private fun RowGrip() {
    Box(Modifier.size(width = ROW_GRIP, height = KitGeometry.ROW_MIN), contentAlignment = Alignment.Center) {
        CentraidIcon("Grip", tint = Surface.meta, size = 20.dp)
    }
}

@Composable
internal fun RoomRowBlock(
    row: RoomRow,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    hairline: Boolean = true,
    chevron: Boolean = false,
    lift: RowLift? = null,
) {
    var submenu by remember(row.menu) { mutableStateOf<RoomMenuItem?>(null) }
    val swipeActions = buildList {
        row.swipe_before.forEachIndexed { index, swipe ->
            add(
                KitRowAction(
                    id = swipe.selector_id,
                    label = swipe.label,
                    icon = swipe.icon,
                    tone = if (index == 0) KitRowAction.Tone.Neutral else KitRowAction.Tone.Amber,
                    onPress = { onTap(swipe.selector_id) },
                ),
            )
        }
        row.swipe?.let { swipe ->
            add(
                KitRowAction(
                    id = swipe.selector_id.ifEmpty { "trash" },
                    label = swipe.label.ifEmpty { KitWords.DELETE },
                    icon = swipe.icon,
                    tone = KitRowAction.Tone.Red,
                    fullSwipe = swipe.selector_id.isNotEmpty(),
                    onPress = { onTap(swipe.selector_id) },
                ),
            )
        }
        row.menu?.sections?.forEach { section ->
            section.items.filterNot { item -> any { it.label == item.label } }.forEach { item ->
                add(
                    KitRowAction(
                        id = item.selector_id.ifEmpty { item.label },
                        label = item.label,
                        icon = item.icon,
                        tone = if (item.destructive) KitRowAction.Tone.Red else KitRowAction.Tone.Neutral,
                        menuOnly = true,
                        enabled = item.enabled,
                        opensSubmenu = item.submenu.isNotEmpty(),
                        onPress = {
                            if (item.submenu.isNotEmpty()) submenu = item else onTap(item.selector_id)
                        },
                    ),
                )
            }
        }
    }
    val tap = if (!row.informational && row.selector_id.isNotEmpty()) ({ onTap(row.selector_id) }) else null
    val rowTap = tap.takeIf { swipeActions.isEmpty() }
    val content: @Composable () -> Unit = {
        Row(
            Modifier
                .fillMaxWidth()
                .background(if (row.picking && row.selected) Surface.fill else Color.Transparent)
                .then(
                    when {
                        rowTap == null -> Modifier
                        LocalChoiceSheet.current -> Modifier
                            .heightIn(min = 48.dp)
                            .selectable(selected = row.selected, role = Role.RadioButton, onClick = rowTap)
                            .testTag(row.selector_id)
                        else -> Modifier
                            .clickable(role = Role.Button, onClick = rowTap)
                            .testTag(row.selector_id)
                    },
                )
                .padding(start = if (row.indent) 28.dp else 0.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (row.picking) {
                RoomPickBox(row.selected, Modifier.padding(start = 12.dp))
            }
            if (row.move_grip) RowGrip()
            row.mark?.let { mark ->
                Box(
                    Modifier
                        .padding(start = LocalMarkInset.current)
                        .padding(vertical = 6.dp)
                        .then(if (mark.check != null) Modifier.width(32.dp.grown()).wrapContentWidth(unbounded = true) else Modifier),
                ) {
                    RoomMarkView(mark, onTap, size = 32.dp, description = row.title)
                }
            }
            CentraidRow(
                title = row.title,
                titleMono = row.title_mono,
                titleStrong = row.title_strong,
                titleRuns = when {
                    row.title_highlights.isNotEmpty() -> searchHighlighted(row.title, row.title_highlights)
                    row.title_alert_chars > 0 -> tinted(row.title, row.title.take(row.title_alert_chars), StateColor.Red.text)
                    else -> null
                },
                metaRuns = when {
                    row.meta_highlights.isNotEmpty() -> searchHighlighted(row.meta, row.meta_highlights, Surface.ink)
                    else -> row.meta_person.takeIf(String::isNotEmpty)?.let { tinted(row.meta, it, appAccent("people").text) }
                },
                snippetRuns = if (row.snippet_highlights.isEmpty()) null else searchHighlighted(row.snippet, row.snippet_highlights),
                meta = if (row.meta_accent.isEmpty()) row.meta else "",
                metaParts = if (row.meta_accent.isEmpty()) emptyList() else listOf(row.meta),
                metaAccented = if (row.meta_accent.isEmpty()) emptyList() else listOf(row.meta_accent),
                snippet = row.snippet,
                metaTone = row.meta_tone,
                starred = row.starred,
                trailing = row.trailing,
                onTrailing = row.trailing_selector_id.takeIf(String::isNotEmpty)?.let { { onTap(it) } },
                metaGlyph = if (row.repeats) "Repeat" else "",
                trailingFigure = row.trailing_figure,
                trailingRest = row.trailing_rest,
                barBp = row.bar_bp,
                trailingTone = row.trailing_tone,
                chips = row.chips,
                chipsInline = row.chips_inline,
                dimmed = row.dimmed,
                destructive = row.destructive,
                adds = row.add,
                pending = row.pending,
                a11y = row.a11y_label,
                testTag = row.selector_id.ifEmpty { "block-row" },
                parentHandlesTap = rowTap != null,
                hairline = hairline && row.box_hue.isEmpty(),
                picked = if (row.picking) row.selected else null,
                modifier = Modifier.weight(1f),
                accessory = row.toggle?.let { toggle ->
                    {
                        KitSwitch(
                            checked = toggle.on,
                            onCheckedChange = { onTap(row.toggle_selector_id.ifEmpty { row.selector_id }) },
                            modifier = Modifier.testTag("${row.selector_id}-toggle"),
                            label = row.title,
                        )
                    }
                },
            )
            if ((row.selected && !row.picking) || row.current) {
                CentraidIcon("Check", tint = appAccent().text, size = 18.dp, modifier = Modifier.padding(end = 12.dp))
            }
            if ((chevron || row.chevron) && tap != null && !row.selected && row.mark?.check == null) {
                CentraidIcon(
                    LocalLayoutDirection.current.navigationChevron(back = false),
                    tint = Surface.meta,
                    size = 14.dp,
                    modifier = Modifier.padding(end = 12.dp),
                )
            }
            if (row.menu_key) row.menu?.let { menu ->
                var open by remember { mutableStateOf(false) }
                Box {
                    IconKey("MoreHoriz", KitWords.BAND_MORE, menu.selector_id) { open = true }
                    RoomDropdownMenu(menu = menu, expanded = open, onDismiss = { open = false }, onTap = { id -> open = false; onTap(id) })
                }
                Spacer(Modifier.width(8.dp))
            }
            if (row.info_selector_id.isNotEmpty()) {
                Box(
                    Modifier
                        .size(KitGeometry.ROW_MIN)
                        .clickable(role = Role.Button) { onTap(row.info_selector_id) }
                        .semantics { contentDescription = row.info_label }
                        .testTag(row.info_selector_id),
                    contentAlignment = Alignment.Center,
                ) {
                    CentraidIcon("Info", tint = appAccent("").fill, size = 20.dp)
                }
            }
            if (row.remove_selector_id.isNotEmpty()) {
                QuietRowKey("X", 14.dp, row.remove_label, row.remove_selector_id, onTap)
            }
            if (row.link_selector_id.isNotEmpty()) {
                QuietRowKey("Link", 18.dp, row.link_label, row.link_selector_id, onTap)
            }
        }
    }
    // A boxed row is a rounded block of its own, tinted by its hue.
    val ground = when (row.box_hue) {
        "" -> null
        "card" -> Surface.card
        "neutral" -> Surface.card
        "amber" -> StateColor.Amber.tint
        else -> hueColor(row.box_hue).copy(alpha = 0.14f).compositeOver(Surface.page)
    }
    @Suppress("NAME_SHADOWING")
    val modifier = if (ground == null) {
        modifier
    } else {
        modifier.padding(horizontal = LocalBoxGutter.current, vertical = 4.dp).clip(RoundedCornerShape(CentraidScale.cardRadius.dp)).background(ground)
    }
    CompositionLocalProvider(LocalRowGround provides (ground ?: LocalRowGround.current)) {
        if (swipeActions.isNotEmpty()) {
            Box(modifier.fillMaxWidth()) {
                KitSwipeRow(
                    actions = swipeActions,
                    onTap = tap,
                    modifier = Modifier.fillMaxWidth(),
                    lift = lift,
                    menuActions = menuOrdered(swipeActions, row.menu?.sections.orEmpty().flatMap { it.items }.map { it.label }),
                    content = content,
                )
                submenu?.let { parent ->
                    RoomDropdownMenu(
                        menu = row.menu!!,
                        expanded = true,
                        onDismiss = { submenu = null },
                        initialSubmenu = parent,
                        onTap = { id -> submenu = null; onTap(id) },
                    )
                }
            }
        } else {
            Box(modifier.fillMaxWidth()) { content() }
        }
    }
}

/** The round box that leads a row while its room is selecting: the app's colour with a tick when picked. */
@Composable
private fun QuietRowKey(icon: String, size: Dp, label: String, selector: String, onTap: (String) -> Unit) {
    Box(
        Modifier
            .size(KitGeometry.ROW_MIN)
            .clickable(role = Role.Button) { onTap(selector) }
            .semantics { contentDescription = label }
            .testTag(selector),
        contentAlignment = Alignment.Center,
    ) {
        CentraidIcon(icon, tint = Surface.meta, size = size)
    }
}

@Composable
internal fun RoomPickBox(on: Boolean, modifier: Modifier = Modifier) {
    val tone = appAccent(LocalAppAccentId.current.removePrefix("app.").takeIf { it == "health" }.orEmpty())
    Box(
        modifier
            .size(28.dp.grown())
            .clip(CircleShape)
            .then(
                if (on) {
                    Modifier.background(tone.fill)
                } else {
                    Modifier.border(1.6.dp, Surface.stroke, CircleShape)
                },
            )
            .clearAndSetSemantics { },
        contentAlignment = Alignment.Center,
    ) {
        if (on) CentraidIcon("Check", tint = tone.onFill, size = 14.dp.grown())
    }
}

/** A page's closing verbs: outline pills side by side, each taking its share, a destructive one in red. */
@Composable
internal fun RoomActionsBlock(
    pills: RoomActions,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val gutter = blockMargin()
    val pillModifier = modifier
        .fillMaxWidth()
        .padding(horizontal = gutter, vertical = 8.dp)
        .testTag("block-actions")
    if (pills.round && pills.actions.isNotEmpty()) {
        // Keep a short group together. Equal weights still let four keys shrink on a narrow phone.
        val density = LocalDensity.current
        val crowded = pills.actions.size > 4
        val labelDensity = Density(density.density, minOf(density.fontScale, if (crowded) 1f else 1.3f))
        val keyWidth = 84.dp * maxOf(labelDensity.fontScale, 1f)
        val face = if (crowded) 48.dp else 52.dp
        Row(pillModifier, horizontalArrangement = Arrangement.spacedBy(if (crowded) 2.dp else 8.dp, Alignment.CenterHorizontally)) {
            pills.actions.forEach { action ->
                val filled = action.primary && action.enabled
                val tonal = action.tonal && action.enabled && !filled
                val appTone = appAccent()
                val press = rememberInsetPress()
                val tint = if (filled) appAccent("").onFill else if (tonal) appTone.text else Surface.ink
                Column(
                    Modifier
                        .weight(1f, fill = false)
                        .width(keyWidth)
                        .then(press.button(action.enabled) { onTap(action.selector_id) })
                        .semantics {
                            role = Role.Button
                            contentDescription = action.label
                            if (pills.picks) selected = action.primary
                            if (action.value_.isNotEmpty()) stateDescription = action.value_
                        }
                        .testTag(action.selector_id.ifEmpty { "pill" }),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        Modifier
                            .size(face)
                            .then(press.face(filled = filled))
                            .background(if (filled) appAccent("").fill else if (tonal) appTone.tint ?: appTone.wash(centraidDark()) else Surface.card, CircleShape)
                            .border(1.dp, Surface.border, CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        CompositionLocalProvider(LocalDensity provides labelDensity) {
                            if (action.value_.isEmpty()) {
                                CentraidIcon(iconKey = action.icon, tint = tint, size = 20.dp)
                            } else {
                                Text(action.value_, style = kitTextStyle(KitType.Key), color = tint, maxLines = 1, modifier = Modifier.clearAndSetSemantics {})
                            }
                        }
                    }
                    CompositionLocalProvider(LocalDensity provides labelDensity) {
                        if (crowded) {
                            Text(
                                action.label, style = centraidType("band", scales = false), color = Surface.body,
                                textAlign = TextAlign.Center, maxLines = 1, softWrap = false, overflow = TextOverflow.Visible,
                            )
                        } else {
                            Text(action.label, style = kitTextStyle(KitType.Meta), color = Surface.body, textAlign = TextAlign.Center)
                        }
                    }
                }
            }
        }
        return
    }
    if (pills.keys && pills.actions.isNotEmpty()) {
        val stacked = rememberLargestText()
        val accent = appAccent()
        val keyOf: @Composable (RoomAction, Modifier) -> Unit = { action, keyModifier ->
            Row(
                keyModifier
                    .heightIn(min = 48.dp)
                    .kitCard()
                    .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
                    .padding(horizontal = 8.dp, vertical = 12.dp)
                    .testTag(action.selector_id.ifEmpty { "key" }),
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val off = Modifier.alpha(if (action.enabled) 1f else DISABLED_KEY_ALPHA)
                if (action.icon.isNotEmpty()) CentraidIcon(action.icon, tint = accent.text, size = 18.dp, modifier = off)
                KitText(action.label, KitType.Row, Surface.ink, off)
            }
        }
        if (stacked) {
            Column(pillModifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                pills.actions.forEach { keyOf(it, Modifier.fillMaxWidth()) }
            }
        } else {
            Row(pillModifier, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                pills.actions.forEach { keyOf(it, Modifier.weight(1f)) }
            }
        }
        return
    }
    if (pills.toolbar && pills.actions.isNotEmpty()) {
        KeyboardToolbar(pills.actions, modifier = modifier.testTag("block-actions")) { action ->
            KeyboardKey(
                iconKey = action.icon,
                label = action.label,
                tag = action.selector_id.ifEmpty { "key" },
                selected = action.primary,
                enabled = action.enabled,
            ) { onTap(action.selector_id) }
        }
        return
    }
    if (pills.wrap) {
        val accent = appAccent("")
        FlowRow(
            modifier.fillMaxWidth().padding(horizontal = gutter, vertical = 4.dp).testTag("block-actions"),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            pills.actions.forEach { action ->
                val press = rememberInsetPress()
                Box(
                    Modifier
                        .heightIn(min = 48.dp)
                        .then(press.button(action.enabled) { onTap(action.selector_id) })
                        .semantics { selected = action.primary }
                        .testTag(action.selector_id),
                    contentAlignment = Alignment.Center,
                ) {
                    KitText(
                        action.label,
                        KitType.Row,
                        if (action.primary) accent.onFill else Surface.ink,
                        press.face(filled = action.primary)
                            .background(if (action.primary) accent.fill else Surface.card)
                            .border(1.dp, if (action.primary) Color.Transparent else Surface.border, CircleShape)
                            .padding(horizontal = 14.dp, vertical = 7.dp),
                    )
                }
            }
        }
        return
    }
    val pillContent: @Composable (RowScope?) -> Unit = { row ->
        pills.actions.forEach { action ->
            if (action.link) {
                Box(
                    (if (row != null) with(row) { Modifier.weight(1f) } else Modifier.fillMaxWidth())
                        .heightIn(min = KitGeometry.ROW_MIN)
                        .clickable(enabled = action.enabled, role = Role.Button) { onTap(action.selector_id) }
                        .testTag(action.selector_id.ifEmpty { "link" }),
                    contentAlignment = Alignment.Center,
                ) {
                    Row(Modifier.padding(horizontal = KitGeometry.GUTTER), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (action.icon.isNotEmpty()) CentraidIcon(action.icon, tint = appAccent("").text, size = 18.dp)
                        Text(
                            action.label,
                            style = kitTextStyle(KitType.Key),
                            color = if (action.destructive) StateColor.Red.text else appAccent("").text,
                        )
                    }
                }
                return@forEach
            }
            val filled = action.primary && action.enabled
            val tonal = action.tonal && action.enabled && !filled
            val accent = appAccent("")
            val appTone = appAccent()
            val ink = when {
                filled -> accent.onFill
                tonal -> appTone.text
                action.destructive -> StateColor.Red.text
                else -> Surface.ink
            }
            Box(
                (if (row != null) with(row) { Modifier.weight(1f) } else Modifier.fillMaxWidth())
                    .heightIn(min = KitGeometry.ROW_MIN)
                    .clip(CircleShape)
                    .then(if (filled) Modifier.background(appAccent("").fill, CircleShape) else if (tonal) Modifier.background(appTone.tint ?: appTone.wash(centraidDark()), CircleShape) else Modifier.border(1.dp, if (action.destructive) StateColor.Red.text else Surface.border, CircleShape))
                    .filledClickable(enabled = action.enabled, filled = filled) { onTap(action.selector_id) }
                    .semantics { role = Role.Button }
                    .testTag(action.selector_id.ifEmpty { "pill" }),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    action.label,
                    style = kitTextStyle(if (filled || tonal || pills.stacked) KitType.Key else KitType.Action),
                    color = ink,
                    maxLines = if (rememberLargestText()) Int.MAX_VALUE else 1,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = if (rememberLargestText()) 10.dp else 0.dp),
                )
            }
        }
    }
    if (pills.stacked || rememberLargestText()) {
        Column(pillModifier, verticalArrangement = Arrangement.spacedBy(8.dp)) { pillContent(null) }
    } else {
        Row(pillModifier, horizontalArrangement = Arrangement.spacedBy(12.dp)) { pillContent(this) }
    }
}

/** Each opening owns its revision, even if the row refreshes or opens again before dismissal. */
internal class FactDayPickerState {
    class Request(val fact: RoomFact)

    var active by mutableStateOf<Request?>(null)
        private set
    private var seq = 0L

    fun open(fact: RoomFact) {
        if (active == null) active = Request(fact)
    }

    fun finish(request: Request, day: String? = null): RoomChange? {
        if (request !== active) return null
        active = null
        val fact = request.fact
        if (day == null || day == fact.moment?.value_?.substringBefore('T')) return null
        return RoomChange(selector_id = fact.open_selector_id, seq = ++seq, moment = day)
    }
}

@Composable
private fun FactKeys(keys: List<RoomAction>, onTap: (String) -> Unit, modifier: Modifier = Modifier) {
    if (keys.isEmpty()) return
    val accent = appAccent()
    Row(modifier) {
        keys.forEach { key ->
            val press = rememberInsetPress()
            Box(
                Modifier
                    .size(48.dp)
                    .then(press.button(key.enabled) { onTap(key.selector_id) })
                    .testTag(key.selector_id)
                    .clearAndSetSemantics {
                        contentDescription = key.label
                        role = Role.Button
                        onClick { onTap(key.selector_id); true }
                    },
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    Modifier
                        .size(36.dp)
                        .then(press.face())
                        .background(accent.tint ?: accent.wash(centraidDark()), CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    CentraidIcon(iconKey = key.icon, tint = accent.text, size = 18.dp)
                }
            }
        }
    }
}

@Composable
internal fun RoomFactsBlock(
    facts: RoomFacts,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    onChange: (RoomChange) -> Unit = {},
) {
    val picker = remember { FactDayPickerState() }
    val editing = LocalInlineEditing.current
    val inset = KitGeometry.CARD_INSET
    Column(
        modifier
            .fillMaxWidth()
            .then(
                when {
                    LocalBlockInCard.current -> Modifier
                    LocalBlockInSection.current -> Modifier.kitCard()
                    else -> Modifier.padding(horizontal = KitGeometry.GUTTER).kitCard()
                },
            )
            .testTag("block-facts"),
    ) {
        facts.facts.forEachIndexed { index, fact ->
            val mono = fact.kind == RoomFactKind.ROOM_FACT_KIND_SECRET || fact.kind == RoomFactKind.ROOM_FACT_KIND_MONO
            if (fact.edit != null) {
                RoomInlineEditor(
                    edit = fact.edit!!,
                    display = fact.value_,
                    type = KitType.Action,
                    onTap = onTap,
                    onChange = onChange,
                    inCard = true,
                    label = fact.label.takeIf { fact.value_.isNotEmpty() }.orEmpty(),
                )
                if (index < facts.facts.lastIndex) RoomHairline(startIndent = inset)
                return@forEachIndexed
            }
            if (fact.value_.isEmpty() && fact.open_selector_id.isNotEmpty() && fact.moment == null) {
                KitLink(
                    label = fact.label,
                    onClick = { onTap(fact.open_selector_id) },
                    modifier = Modifier
                        .padding(start = inset - 8.dp)
                        .offset(y = if (index == 0) 0.dp else (-6).dp)
                        .testTag(fact.open_selector_id),
                )
                if (index < facts.facts.lastIndex) RoomHairline(startIndent = inset)
                return@forEachIndexed
            }
            val tint = if (fact.changed) appAccent().wash(centraidDark()) else Color.Transparent
            val opens = fact.open_selector_id.isNotEmpty()
            val below = fact.keys.isNotEmpty() && rememberLargestText()
            var held by remember(fact.open_selector_id) { mutableStateOf(false) }
            val menu = fact.menu?.takeIf { it.sections.isNotEmpty() }
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(tint)
                    .heightIn(min = if (opens) 48.dp else KitGeometry.ROW_MIN)
                    .then(
                        if (opens) {
                            Modifier.combinedClickable(
                                role = Role.Button,
                                onLongClick = if (menu != null) ({ held = true }) else null,
                            ) {
                                editing?.finish()
                                if (fact.moment != null) picker.open(fact) else onTap(fact.open_selector_id)
                            }
                                .semantics {
                                    customActions = menu?.sections.orEmpty().flatMap { it.items }.map { item ->
                                        CustomAccessibilityAction(item.label) { onTap(item.selector_id); true }
                                    }
                                }
                                .testTag(fact.open_selector_id)
                        } else {
                            Modifier
                        },
                    )
                    .padding(horizontal = inset, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                val beside = facts.inline_ && !rememberLargestText()
                if (beside && fact.label.isNotEmpty()) {
                    KitText(fact.label, KitType.Row, Surface.ink, Modifier.padding(end = 6.dp))
                }
                Column(
                    Modifier.weight(1f),
                    horizontalAlignment = if (beside) Alignment.End else Alignment.Start,
                ) {
                    if (fact.label.isNotEmpty() && !beside) {
                        KitText(fact.label, KitType.Meta, Surface.meta)
                    }
                    Text(
                        text = if (fact.sealed_) "••••••" else fact.value_,
                        style = kitTextStyle(if (opens) KitType.Action else KitType.Row).copy(
                            fontFamily = if (mono) FontFamily.Monospace else kitTextStyle(KitType.Row).fontFamily,
                        ),
                        color = when {
                            fact.tone != RoomTone.ROOM_TONE_UNSPECIFIED -> roomToneColor(fact.tone)
                            opens -> Surface.ink
                            beside -> Surface.meta
                            else -> Surface.ink
                        },
                        textAlign = if (beside) TextAlign.End else TextAlign.Start,
                    )
                    if (fact.note.isNotEmpty()) {
                        KitText(
                            fact.note,
                            KitType.Meta,
                            if (fact.changed) Surface.ink else Surface.meta,
                            textAlign = if (beside) TextAlign.End else TextAlign.Start,
                        )
                    }
                    if (below) FactKeys(fact.keys, onTap, Modifier.align(Alignment.End))
                }
                if (!below) FactKeys(fact.keys, onTap)
                HeldMenu(menu, held, onDismiss = { held = false }, onTap = onTap)
                val revealWords = if (fact.sealed_) facts.reveal_label else facts.hide_label
                if (fact.reveal_selector_id.isNotEmpty() && revealWords.isNotEmpty()) {
                    KitLink(
                        label = revealWords,
                        onClick = { onTap(fact.reveal_selector_id) },
                        dense = true,
                        modifier = Modifier.testTag(fact.reveal_selector_id),
                    )
                } else if (fact.reveal_selector_id.isNotEmpty()) {
                    val about = fact.label.ifBlank { KitWords.DETAILS }
                    IconKey(
                        if (fact.sealed_) "Eye" else "EyeOff",
                        if (fact.sealed_) KitWords.reveal(about) else KitWords.hide(about),
                        fact.reveal_selector_id,
                        bordered = false,
                    ) {
                        onTap(fact.reveal_selector_id)
                    }
                }
                if (fact.copy_selector_id.isNotEmpty() && facts.copy_label.isNotEmpty()) {
                    KitLink(
                        label = facts.copy_label,
                        onClick = { onTap(fact.copy_selector_id) },
                        dense = true,
                        modifier = Modifier.testTag(fact.copy_selector_id),
                    )
                } else if (fact.copy_selector_id.isNotEmpty()) {
                    IconKey(
                        "Copy",
                        KitWords.copy(fact.label.ifBlank { KitWords.DETAILS }),
                        fact.copy_selector_id,
                        bordered = false,
                    ) {
                        onTap(fact.copy_selector_id)
                    }
                }
            }
            val next = facts.facts.getOrNull(index + 1)
            val nextIsAction = next != null && next.value_.isEmpty() && next.open_selector_id.isNotEmpty()
            if (index < facts.facts.lastIndex && !nextIsAction) {
                RoomHairline(startIndent = inset)
            }
        }
    }
    picker.active?.let { request ->
        key(request) {
            RoomFactDayPicker(
                label = request.fact.label,
                moment = request.fact.moment!!,
                onDismiss = { picker.finish(request) },
                onPick = { day -> picker.finish(request, day)?.let(onChange) },
            )
        }
    }
}

/** A widget's color: a ground of the design tokens, one that changes with the day, white, a photo, or the phone's own. */
@Composable
private fun RoomGround(id: String, face: Modifier) {
    val context = androidx.compose.ui.platform.LocalContext.current
    fun ground(name: String, tone: MemberWidgetTone = MemberWidgetTone.MEMBER_WIDGET_TONE_COLOR) =
        Color(widgetPaint(context, name, tone).ground)
    val dot = Modifier.size(33.dp).then(face)
    when (id) {
        "photo" -> Box(dot.background(Surface.fill), contentAlignment = Alignment.Center) {
            CentraidIcon("Image", tint = Surface.ink, size = 18.dp)
        }
        "quiet" -> Box(dot.background(Surface.card).border(1.dp, Surface.border, CircleShape))
        "day" -> Row(dot.clip(CircleShape)) {
            for (name in listOf("morning", "blue", "night")) Box(Modifier.weight(1f).fillMaxHeight().background(ground(name)))
        }
        "phone" -> Box(dot.background(ground("blue", MemberWidgetTone.MEMBER_WIDGET_TONE_PHONE)))
        else -> Box(dot.background(ground(id)))
    }
}

/** A colour's or icon's option id is its key; the label is what a screen reader says. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RoomPaletteChoice(choice: RoomChoice, pick: (String) -> Unit) {
    val swatch = choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_SWATCHES
    val grounds = choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_GROUNDS
    val none = choice.options.firstOrNull { it.id.isEmpty() && !swatch }
    val picked = LocalPickedHue.current
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val columns = (maxWidth / 44.dp).toInt().coerceIn(4, 8)
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            choice.options.filter { it !== none }.chunked(columns).forEach { line ->
                Row(Modifier.fillMaxWidth()) {
                    line.forEach { option ->
                        val press = rememberInsetPress()
                        val hue = if (swatch) option.rgb?.let(::paperColor) ?: resolveCanvasHueColor(option.id, Surface.border) else if (option.selected && picked.isNotEmpty()) resolveCanvasHueColor(picked, Surface.body) else Surface.body
                        Box(
                            Modifier
                                .weight(1f)
                                .heightIn(min = KitGeometry.ROW_MIN)
                                .then(press.radio(option.selected) { pick(option.id) })
                                .semantics { contentDescription = option.label }
                                .testTag("${choice.selector_id}-${option.id.ifEmpty { "none" }}"),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (grounds) {
                                RoomGround(option.id, press.face())
                                if (option.selected) Box(Modifier.size(44.dp).border(2.5.dp, Surface.ink, CircleShape))
                            } else if (swatch) {
                                Box(Modifier.size(28.dp).then(press.face()).background(hue))
                                if (option.selected) Box(Modifier.size(40.dp).border(2.5.dp, Surface.ink, CircleShape))
                            } else {
                                Box(
                                    Modifier.size(44.dp).then(press.face()).background(if (option.selected) Surface.fill else Color.Transparent),
                                    contentAlignment = Alignment.Center,
                                ) { CentraidIcon(iconKey = option.id, tint = hue, size = 22.dp) }
                            }
                        }
                    }
                    repeat(columns - line.size) { Spacer(Modifier.weight(1f)) }
                }
            }
            none?.let { option ->
                Column(Modifier.fillMaxWidth().kitCard()) {
                    SheetRow(
                        label = option.label,
                        selected = option.selected,
                        divider = false,
                        testTag = "${choice.selector_id}-none",
                        onTap = { pick(option.id) },
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RoomChoiceBlock(
    choice: RoomChoice,
    onChange: (RoomChange) -> Unit,
    modifier: Modifier = Modifier,
    inForm: Boolean = false,
) {
    var seq by remember(choice.selector_id) { mutableLongStateOf(0L) }
    val pick: (String) -> Unit = { optionId ->
        seq += 1L
        onChange(RoomChange(selector_id = choice.selector_id, seq = seq, option = optionId))
    }
    if (choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_LOOKS) {
        PhotoLooksRow(choice, pick, modifier)
        return
    }
    Column(
        modifier
            .fillMaxWidth()
            .then(
                if (choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_CHIPS || choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_DAYS) {
                    Modifier.kitCard().padding(start = KitGeometry.CARD_INSET, end = KitGeometry.CARD_INSET, top = 10.dp, bottom = 14.dp)
                } else Modifier,
            )
            .testTag(choice.selector_id.ifEmpty { "block-choice" }),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (choice.label.isNotEmpty() && !choice.label_hidden &&
            choice.style != RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU &&
            choice.style != RoomChoiceStyle.ROOM_CHOICE_STYLE_LINK
        ) {
            val grouped = choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_SWATCHES ||
                choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_GLYPHS ||
                choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_SEGMENTED ||
                choice.style == RoomChoiceStyle.ROOM_CHOICE_STYLE_RADIO
            KitText(
                choice.label,
                KitType.Meta,
                Surface.meta,
                if (grouped) Modifier.semantics { heading() } else Modifier,
            )
        }
        when (choice.style) {
            RoomChoiceStyle.ROOM_CHOICE_STYLE_SEGMENTED -> {
                val selected = choice.options.firstOrNull { it.selected }?.id.orEmpty()
                val spoken = if (choice.label_hidden) Modifier.semantics { contentDescription = choice.label } else Modifier
                if (rememberLargestText()) {
                    KitSegmented(
                        modifier = spoken,
                        segments = choice.options.map { option ->
                            KitSegment(id = option.id, label = option.label, selected = option.selected)
                        },
                        testTag = "kit-segment",
                        pairs = LocalAppAccentId.current.removePrefix("app.") == "health",
                        tinted = choice.tinted,
                        onPick = pick,
                    )
                } else {
                    KitSegmented(
                        options = choice.options.map { it.id to it.label },
                        selected = selected,
                        onSelect = pick,
                        modifier = spoken,
                        tinted = choice.tinted,
                    )
                }
            }
            RoomChoiceStyle.ROOM_CHOICE_STYLE_CHIPS -> {
                if (rememberLargestText()) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        choice.options.forEach { option ->
                            KitChip(
                                label = option.label,
                                selected = option.selected,
                                onClick = { pick(option.id) },
                                modifier = Modifier.fillMaxWidth().testTag("${choice.selector_id}-${option.id}"),
                            )
                        }
                    }
                } else {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        choice.options.forEach { option ->
                            KitChip(
                                label = option.label,
                                selected = option.selected,
                                onClick = { pick(option.id) },
                                modifier = Modifier.testTag("${choice.selector_id}-${option.id}"),
                            )
                        }
                    }
                }
            }
            RoomChoiceStyle.ROOM_CHOICE_STYLE_DAYS -> HoldGridText {
                Row(Modifier.fillMaxWidth()) {
                    choice.options.forEach { option ->
                        val press = rememberInsetPress()
                        Box(
                            Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp)
                                .then(press.toggle(option.selected, Role.Checkbox) { pick(option.id) })
                                .semantics { contentDescription = option.label }
                                .testTag("${choice.selector_id}-${option.id}"),
                            contentAlignment = Alignment.Center,
                        ) {
                            Box(
                                Modifier
                                    .size(40.dp)
                                    .then(press.face(filled = option.selected))
                                    .background(if (option.selected) appAccent().fill else Surface.fill),
                                contentAlignment = Alignment.Center,
                            ) {
                                KitText(
                                    option.label.take(1),
                                    if (option.selected) KitType.Key else KitType.Row,
                                    if (option.selected) appAccent().onFill else Surface.ink,
                                    Modifier.clearAndSetSemantics {},
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                }
            }
            RoomChoiceStyle.ROOM_CHOICE_STYLE_SWATCHES,
            RoomChoiceStyle.ROOM_CHOICE_STYLE_GLYPHS,
            RoomChoiceStyle.ROOM_CHOICE_STYLE_GROUNDS,
            -> RoomPaletteChoice(choice, pick)
            RoomChoiceStyle.ROOM_CHOICE_STYLE_LINK -> {
                var expanded by remember { mutableStateOf(false) }
                val current = choice.options.firstOrNull { it.selected }?.label.orEmpty()
                Box {
                    Row(
                        Modifier
                            .heightIn(min = KitGeometry.ROW_MIN)
                            .clickable { expanded = true }
                            .semantics {
                                role = Role.Button
                                contentDescription = "${choice.label}, $current"
                            },
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            current,
                            style = kitTextStyle(KitType.Key),
                            color = Surface.ink,
                        )
                        CentraidIcon("ChevronDown", tint = Surface.ink, size = 12.dp)
                    }
                    KitMenu(
                        expanded = expanded,
                        onDismissRequest = { expanded = false },
                        modifier = Modifier.menuTestIds(),
                        containerColor = Surface.card,
                    ) {
                        choice.options.forEach { option ->
                            KitMenuOption(
                                option.label,
                                option.selected,
                                Modifier.testTag("${choice.selector_id}-${option.id}"),
                            ) {
                                expanded = false
                                pick(option.id)
                            }
                        }
                    }
                }
            }
            RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU -> {
                var expanded by remember { mutableStateOf(false) }
                val current = choice.options.filter { it.selected }.joinToString(", ") { it.label }
                FieldTarget(Modifier.clickable(role = Role.Button) { expanded = true }) { press ->
                    BoxWithConstraints {
                        val textMeasurer = rememberTextMeasurer()
                        val density = LocalDensity.current
                        val labelWidth = textMeasurer.measure(choice.label, kitTextStyle(KitType.Row)).size.width
                        val valueWidth = textMeasurer.measure(current, kitTextStyle(KitType.Row)).size.width
                        val requiredWidth = with(density) { (labelWidth + valueWidth).toDp() } + 50.dp
                        val stackValue = LocalStackedFields.current || requiredWidth > maxWidth || with(density) { valueWidth.toDp() } > (maxWidth - 50.dp) / 2
                        if (stackValue) {
                            Column(
                                Modifier
                                    .fillMaxWidth()
                                    .then(if (LocalFlatFields.current) Modifier else Modifier.kitCard())
                                    .heightIn(min = LABELLED_FIELD_MIN)
                                    .then(press)
                                    .padding(horizontal = if (LocalFlatFields.current) 0.dp else KitGeometry.CARD_INSET, vertical = if (LocalFlatFields.current) 0.dp else 10.dp),
                                verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.CenterVertically),
                            ) {
                                KitText(choice.label, KitType.Meta, Surface.meta)
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    KitText(
                                        current,
                                        KitType.Row,
                                        Surface.ink,
                                        Modifier.weight(1f).testTag("${choice.selector_id}-current"),
                                    )
                                    CentraidIcon("ChevronsUpDown", tint = Surface.meta, size = 14.dp)
                                }
                            }
                        } else {
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .then(if (LocalFlatFields.current) Modifier else Modifier.kitCard())
                                    .heightIn(min = KitGeometry.ROW_MIN)
                                    .then(press)
                                    .padding(horizontal = if (LocalFlatFields.current) 0.dp else KitGeometry.CARD_INSET, vertical = if (choice.mark == null) 10.dp else 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                choice.mark?.let {
                                    RoomMarkView(it, onTap = {}, size = 32.dp, modifier = Modifier.offset(x = 12.dp - KitGeometry.CARD_INSET))
                                    Spacer(Modifier.width(12.dp))
                                }
                                KitText(choice.label, KitType.Row, Surface.ink, Modifier.weight(1f))
                                KitText(current, KitType.Row, Surface.meta, Modifier.padding(end = 6.dp).testTag("${choice.selector_id}-current"))
                                CentraidIcon("ChevronsUpDown", tint = Surface.meta, size = 14.dp)
                            }
                        }
                        KitChoiceMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                            choice.options.forEach { option ->
                                KitMenuOption(
                                    option.label,
                                    option.selected,
                                    Modifier.testTag("${choice.selector_id}-${option.id}"),
                                ) {
                                    if (!choice.multiple) expanded = false
                                    pick(option.id)
                                }
                            }
                        }
                    }
                }
            }
            RoomChoiceStyle.ROOM_CHOICE_STYLE_RADIO -> {
                val ink = appAccent().fill
                val inside = LocalChoiceInline.current
                Column(Modifier.fillMaxWidth().kitCard()) {
                    choice.options.forEachIndexed { index, option ->
                        val holds = option.selected && inside != null
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = KitGeometry.ROW_MIN)
                                .clickable { pick(option.id) }
                                .padding(horizontal = KitGeometry.CARD_INSET, vertical = 10.dp)
                                .semantics {
                                    role = Role.RadioButton
                                    selected = option.selected
                                    if (holds) contentDescription = option.label
                                }
                                .testTag("${choice.selector_id}-${option.id}"),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Box(
                                Modifier
                                    .size(22.dp)
                                    .clip(CircleShape)
                                    .then(
                                        if (option.selected) Modifier.background(ink)
                                        else Modifier.border(1.5.dp, Surface.meta, CircleShape),
                                    ),
                                contentAlignment = Alignment.Center,
                            ) {
                                if (option.selected) CentraidIcon(iconKey = "Check", tint = appAccent().onFill, size = 14.dp)
                            }
                            if (holds) {
                                CompositionLocalProvider(LocalFlatFields provides true) {
                                    Box(Modifier.weight(1f)) { inside?.invoke() }
                                }
                            } else {
                                Column(Modifier.weight(1f)) {
                                    KitText(option.label, KitType.Row, Surface.ink)
                                    if (option.meta.isNotEmpty()) KitText(option.meta, KitType.Meta, Surface.body)
                                }
                            }
                        }
                        if (index < choice.options.lastIndex) RoomHairline(startIndent = 48.dp)
                    }
                }
            }
            else -> {
                Column(Modifier.fillMaxWidth().kitCard()) {
                    choice.options.forEachIndexed { index, option ->
                        SheetRow(
                            label = option.label,
                            selected = option.selected,
                            divider = index < choice.options.lastIndex,
                            testTag = "${choice.selector_id}-${option.id}",
                            onTap = { pick(option.id) },
                        )
                    }
                }
            }
        }
    }
}

@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun RoomFigureBlock(
    figure: RoomFigure,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val clickable = figure.selector_id.isNotEmpty()
    val inCard = LocalBlockInCard.current
    val touch = if (clickable) {
        Modifier.clickable(role = Role.Button) { onTap(figure.selector_id) }
    } else {
        Modifier
    }.testTag(figure.selector_id.ifEmpty { "block-figure" })
    val placed = when {
        inCard -> touch.padding(horizontal = KitGeometry.CARD_INSET, vertical = 10.dp)
        figure.bare -> touch.padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp)
        else -> Modifier.padding(horizontal = KitGeometry.GUTTER)
            .kitCard()
            .then(touch)
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 16.dp)
    }
    Column(
        modifier.fillMaxWidth().then(placed),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        val headline = figure.compact && figure.label.isNotEmpty() && figure.value_.isEmpty() && figure.value_parts.isEmpty()
        val labelledColumns = figure.label.isNotEmpty() && figure.value_.isEmpty() && figure.value_parts.isEmpty() && figure.columns.isNotEmpty() && !headline
        if (labelledColumns) Box(Modifier.fillMaxWidth().height(1.dp).background(Surface.line))
        if (headline) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                KitText(figure.label, KitType.Key, Surface.ink, Modifier.weight(1f))
                if (figure.trailing.isNotEmpty()) KitText(figure.trailing, KitType.Meta, Surface.meta)
            }
        } else if (figure.label.isNotEmpty()) {
            KitText(figure.label, if (figure.bare) KitType.Group else KitType.Meta, Surface.meta)
        }
        if (figure.value_parts.isNotEmpty()) {
            FlowRow(
                Modifier.clearAndSetSemantics { contentDescription = figure.value_ },
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                figure.value_parts.forEach { part ->
                    if (part.unit) {
                        KitText(part.text, KitType.Meta, Surface.meta, Modifier.alignByBaseline())
                    } else {
                        Text(
                            part.text,
                            modifier = Modifier.alignByBaseline(),
                            style = kitTextStyle(KitType.Title).let {
                                if (figure.mono) it.copy(fontFeatureSettings = "tnum") else it
                            },
                            color = roomToneColor(figure.tone),
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
        } else if (figure.value_.isNotEmpty()) {
            FigureText(
                figure.value_,
                (if (figure.compact) kitTextStyle(KitType.Key) else kitTextStyle(KitType.Title))
                    .let { if (figure.mono) it.copy(fontFeatureSettings = "tnum") else it },
                roomToneColor(figure.tone),
            )
        }
        if (figure.chips.isNotEmpty()) {
            Row(Modifier.padding(vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                figure.chips.forEach { chip -> org.centraid.android.kit.StatusChipView(chip) }
            }
        }
        if (figure.segments.isNotEmpty()) FigureShareBar(figure.segments)
        figure.plan_bp?.let { plan -> FigurePlanBar(plan, figure.pace_bp) }
        if (figure.caption.isNotEmpty() || (figure.trailing.isNotEmpty() && !headline)) {
            Row(Modifier.fillMaxWidth()) {
                KitText(figure.caption, KitType.Meta, Surface.meta, Modifier.weight(1f))
                if (figure.trailing.isNotEmpty() && !headline) KitText(figure.trailing, KitType.Meta, Surface.meta)
            }
        }
        if (figure.note.isNotEmpty()) {
            KitText(figure.note, KitType.Meta, if (figure.note_tone == RoomTone.ROOM_TONE_UNSPECIFIED) Surface.meta else roomToneColor(figure.note_tone))
        }
        if (figure.columns.isNotEmpty()) {
            val headed = figure.label.isNotEmpty() || figure.value_.isNotEmpty() || figure.value_parts.isNotEmpty() ||
                figure.chips.isNotEmpty() || figure.segments.isNotEmpty() || figure.plan_bp != null ||
                figure.caption.isNotEmpty() || figure.trailing.isNotEmpty() || figure.note.isNotEmpty()
            if (headed && !labelledColumns) Box(Modifier.fillMaxWidth().padding(top = 8.dp).height(1.dp).background(Surface.line))
            val oneColumn = rememberLargestText()
            figure.columns.chunked(if (oneColumn) 1 else if (figure.grid) 2 else figure.columns.size).forEach { line ->
                Row(Modifier.fillMaxWidth().padding(top = if (headed) 4.dp else 0.dp), verticalAlignment = Alignment.Bottom) {
                    line.forEach { column ->
                        Column(Modifier.weight(1f)) {
                            KitText(column.label, KitType.Meta, Surface.meta)
                            FigureText(
                                column.value_,
                                kitTextStyle(KitType.Key),
                                roomToneColor(column.tone),
                            )
                        }
                    }
                    if (figure.grid && !oneColumn) repeat(2 - line.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

/** A figure never breaks across lines: it shrinks to fit instead. */
@Composable
private fun FigureText(text: String, style: TextStyle, color: Color) {
    BasicText(
        text,
        style = style.copy(color = color, lineHeight = TextUnit.Unspecified),
        softWrap = false,
        maxLines = 1,
        autoSize = TextAutoSize.StepBased(minFontSize = 10.sp, maxFontSize = style.fontSize),
    )
}

/** A stacked bar of shares, each in its hue; a share with no hue is the warm tint (what has no category yet). */
@Composable
private fun FigureShareBar(segments: List<RoomShare>) {
    val rest = centraidResource(R.color.centraid_state_amber_tint)
    Row(
        Modifier
            .fillMaxWidth()
            .padding(vertical = 3.dp)
            .height(14.dp)
            .clip(CircleShape)
            .clearAndSetSemantics { },
    ) {
        segments.forEach { share ->
            val color = if (share.hue_key.isEmpty()) rest else resolveCanvasHueColor(share.hue_key, rest)
            Box(
                Modifier
                    .weight(share.share_bp.coerceIn(1, 10_000).toFloat())
                    .height(14.dp)
                    .background(color),
            )
        }
    }
}

/** The plan bar of a month figure: the fill in the app's colour on its tint, the pace tick in ink. */
@Composable
private fun FigurePlanBar(planBp: Int, paceBp: Int?) {
    val accent = appAccent()
    val track = accent.tint ?: accent.wash(centraidDark())
    val ink = Surface.ink
    androidx.compose.foundation.Canvas(
        Modifier
            .fillMaxWidth()
            .padding(vertical = 6.dp)
            .height(14.dp)
            .clearAndSetSemantics { },
    ) {
        val barTop = (size.height - 8.dp.toPx()) / 2
        val radius = androidx.compose.ui.geometry.CornerRadius(4.dp.toPx())
        drawRoundRect(track, topLeft = androidx.compose.ui.geometry.Offset(0f, barTop), size = androidx.compose.ui.geometry.Size(size.width, 8.dp.toPx()), cornerRadius = radius)
        val fill = size.width * planBp.coerceIn(0, 10_000) / 10_000f
        drawRoundRect(accent.fill, topLeft = androidx.compose.ui.geometry.Offset(0f, barTop), size = androidx.compose.ui.geometry.Size(fill, 8.dp.toPx()), cornerRadius = radius)
        paceBp?.let { pace ->
            val x = size.width * pace.coerceIn(0, 10_000) / 10_000f
            drawRect(ink, topLeft = androidx.compose.ui.geometry.Offset(x - 1.dp.toPx(), 0f), size = androidx.compose.ui.geometry.Size(2.dp.toPx(), size.height))
        }
    }
}

@Composable
internal fun RoomProseBlock(
    prose: RoomProse,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
    card: Boolean = false,
    onCanvas: (RoomCanvasEvent) -> Unit = {},
) {
    if (prose.edit_selector_id.isNotEmpty()) {
        EditableWords(prose, onTap, onCanvas, modifier)
        return
    }
    val linkColor = Surface.ink
    val annotated = remember(prose.text, prose.spans, linkColor) {
        buildAnnotatedString {
            append(prose.text)
            prose.spans.forEach { span ->
                val start = span.start.coerceIn(0, prose.text.length)
                val end = span.end.coerceIn(start, prose.text.length)
                if (end > start && span.selector_id.isNotEmpty()) {
                    addLink(
                        LinkAnnotation.Clickable(
                            tag = span.selector_id,
                            styles = TextLinkStyles(
                                style = SpanStyle(
                                    color = linkColor,
                                    fontWeight = FontWeight.SemiBold,
                                    textDecoration = TextDecoration.Underline,
                                ),
                            ),
                            linkInteractionListener = { onTap(span.selector_id) },
                        ),
                        start,
                        end,
                    )
                }
            }
        }
    }
    val tag = "block-prose"
    val gutter = blockMargin()
    if (prose.lead.isNotEmpty()) {
        Row(
            modifier.fillMaxWidth().padding(horizontal = gutter, vertical = 4.dp).testTag(tag),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(28.dp).background(Surface.fill, CircleShape), contentAlignment = Alignment.Center) {
                CentraidIcon(prose.lead, tint = Surface.meta, size = 14.dp)
            }
            KitText(prose.text, KitType.Row, Surface.meta, Modifier.weight(1f))
        }
        return
    }
    if (prose.strong) {
        KitText(prose.text, KitType.Key, Surface.ink, modifier.fillMaxWidth().padding(horizontal = gutter, vertical = 4.dp).testTag(tag))
        return
    }
    if (prose.quiet) {
        val rung = if (prose.small) KitType.Meta else KitType.Row
        KitText(prose.text, rung, Surface.meta, modifier.fillMaxWidth().padding(horizontal = gutter, vertical = if (prose.small) 4.dp else 8.dp).testTag(tag))
        return
    }
    if (prose.carded) {
        Box(
            modifier
                .fillMaxWidth()
                .padding(horizontal = gutter, vertical = 4.dp)
                .background(Surface.card, RoundedCornerShape(CentraidScale.cardRadius.dp))
                .padding(vertical = 40.dp, horizontal = 16.dp)
                .testTag(tag),
            contentAlignment = Alignment.Center,
        ) {
            Text(prose.text, style = kitTextStyle(KitType.Row), color = Surface.meta, textAlign = TextAlign.Center)
        }
        return
    }
    if (prose.centred) {
        Text(
            prose.text,
            style = kitTextStyle(KitType.Meta),
            color = Surface.meta,
            textAlign = TextAlign.Center,
            modifier = modifier.fillMaxWidth().padding(horizontal = gutter, vertical = 8.dp).testTag(tag),
        )
        return
    }
    if (prose.mark == null && prose.rich.isNotEmpty()) {
        CompositionLocalProvider(LocalTableBleed provides KitGeometry.GUTTER) {
            RoomRichText(prose.rich, onTap, modifier.padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp).testTag(tag), small = prose.small)
        }
        return
    }
    prose.mark?.let { mark ->
        val rich = remember(prose.rich) {
            buildAnnotatedString {
                prose.rich.firstOrNull()?.spans?.forEach { span ->
                    withStyle(SpanStyle(fontWeight = if (span.bold) FontWeight.Bold else FontWeight.Normal)) {
                        append(span.text)
                    }
                }
            }
        }
        Row(
            modifier
                .fillMaxWidth()
                .padding(horizontal = gutter, vertical = 4.dp)
                .kitCard()
                .padding(14.dp)
                .testTag(tag),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            RoomMarkView(mark, onTap, size = 32.dp)
            Text(
                text = if (rich.isNotEmpty()) rich else annotated,
                style = kitTextStyle(KitType.Row),
                color = Surface.ink,
            )
        }
        return
    }
    if (card) {
        Text(
            text = annotated,
            style = kitTextStyle(KitType.Row),
            color = Surface.ink,
            modifier = modifier
                .fillMaxWidth()
                .padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, bottom = 4.dp)
                .kitCard()
                .padding(horizontal = KitGeometry.CARD_INSET, vertical = 16.dp)
                .testTag(tag),
        )
        return
    }
    Text(
        text = annotated,
        style = kitTextStyle(KitType.Row),
        color = Surface.body,
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = gutter, vertical = 4.dp)
            .testTag(tag),
    )
}

/** A text document's words, read on a sheet of paper; a tap opens them for editing at that place. */
@Composable
private fun EditableWords(prose: RoomProse, onTap: (String) -> Unit, onCanvas: (RoomCanvasEvent) -> Unit, modifier: Modifier) {
    val selector = prose.edit_selector_id
    val places = remember(selector) { ProsePlaces() }
    Box(
        modifier
            .fillMaxWidth()
            .padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, bottom = 4.dp)
            .kitCard()
            .heightIn(min = 120.dp)
            .onGloballyPositioned { places.prose = it }
            .pointerInput(selector, prose) {
                detectTapGestures { point ->
                    val at = places.point(places.prose, point)?.let { places.drawnAt(it, maxOf(prose.rich.size, 1)) }
                    if (at == null) {
                        onTap(selector)
                    } else {
                        onCanvas(RoomCanvasEvent(selector_id = selector, prose_tap = RoomProseTapped(line = prose.rich.getOrNull(at.line)?.source_line ?: 0, within = at.within)))
                    }
                }
            }
            .semantics {
                role = Role.Button
                if (prose.text.isEmpty()) contentDescription = KitWords.DOC_EDITOR_BODY
                onClick {
                    onTap(selector)
                    true
                }
            }
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 16.dp)
            .testTag(selector),
    ) {
        if (prose.rich.isNotEmpty()) {
            RoomRichText(prose.rich, onTap, places = places)
        } else {
            Text(
                prose.text,
                style = kitTextStyle(KitType.Row),
                color = Surface.ink,
                onTextLayout = { places.laidOut(0, it) },
                modifier = Modifier.fillMaxWidth().onGloballyPositioned { places.placed(0, it) },
            )
        }
    }
}

@Composable
internal fun RoomMediaBlock(
    media: RoomMedia,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val ratio = if (media.aspect_milli > 0) media.aspect_milli / 1000f else 16f / 9f
    // A file path is not necessarily a picture. If the document decoder could not
    // produce a preview (for example, a locked PDF), keep the tappable file glyph.
    val path = rememberResolvedPath(media.thumb?.ref?.takeUnless { media.kind == RoomMediaKind.ROOM_MEDIA_KIND_FILE })
    val opens = media.open_label.isNotEmpty() && media.selector_id.isNotEmpty()
    val docPreview = rememberDocPreview(media.thumb, countPages = opens)
    val movie = path?.takeIf { it.startsWith("file://") }
    val poster = movie?.let { rememberStoredPoster(it) }
    val icon = when (media.kind) {
        RoomMediaKind.ROOM_MEDIA_KIND_VIDEO -> "Play"
        RoomMediaKind.ROOM_MEDIA_KIND_SCAN, RoomMediaKind.ROOM_MEDIA_KIND_FILE -> "FileText"
        else -> "Image"
    }
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = blockMargin())
            .then(if (opens) Modifier.clickable(role = Role.Button) { onTap(media.selector_id) } else Modifier)
            .testTag(media.selector_id.ifEmpty { "block-media" }),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (opens) {
            val pages = (docPreview as? DocPreview.Picture)?.pages ?: 0
            Row(
                Modifier.fillMaxWidth().heightIn(min = KitGeometry.ROW_MIN),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                KitText(media.open_label, KitType.Key, Surface.ink, Modifier.weight(1f))
                if (pages > 0) KitText(KitWords.pageOf("1", pages.toString()), KitType.Meta, Surface.meta)
            }
        }
        val tap = if (!opens && media.selector_id.isNotEmpty()) {
            Modifier
                .clickable { onTap(media.selector_id) }
                .semantics {
                    role = Role.Button
                    media.thumb?.alt?.takeIf { it.isNotEmpty() }?.let { contentDescription = it }
                }
        } else {
            Modifier
        }
        if (docPreview != null) {
            Box(Modifier.fillMaxWidth().heightIn(max = 520.dp).then(tap), contentAlignment = Alignment.Center) {
                DocPreviewFill(docPreview, fit = true)
            }
        } else if (poster != null) {
            Box(Modifier.fillMaxWidth().heightIn(max = 520.dp).then(tap), contentAlignment = Alignment.Center) {
                val aspect = poster.bitmap.width.toFloat() / poster.bitmap.height
                PosterImage(poster, Modifier.aspectRatio(aspect).testTag("media-video-poster"))
            }
        } else if (path != null && movie == null) {
            Box(Modifier.fillMaxWidth().heightIn(max = 520.dp).then(tap), contentAlignment = Alignment.Center) {
                ContentImage(path = path, fit = true)
            }
        } else {
            Box(
                Modifier
                    .fillMaxWidth()
                    .aspectRatio(ratio.coerceIn(0.5f, 3f))
                    .clip(RoundedCornerShape(CentraidScale.cardRadius.dp))
                    .background(Surface.fill)
                    .then(tap),
                contentAlignment = Alignment.Center,
            ) {
                CentraidIcon(iconKey = icon, tint = Surface.meta, size = 32.dp)
                if (media.duration_label.isNotEmpty()) {
                    Box(
                        Modifier
                            .align(Alignment.BottomEnd)
                            .padding(10.dp)
                            .clip(RoundedCornerShape(6.dp))
                            .background(centraidColor("stage").copy(alpha = 0.72f))
                            .padding(horizontal = 8.dp, vertical = 3.dp),
                    ) {
                        KitText(media.duration_label, KitType.Badge, Color.White)
                    }
                }
            }
        }
        if (media.caption.isNotEmpty()) {
            KitText(media.caption, KitType.Meta, Surface.meta)
        }
    }
}

@Composable
internal fun RoomProgressBlock(
    progress: RoomProgress,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val fraction = if (progress.total > 0L) progress.done.toFloat() / progress.total.toFloat() else 0f
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = blockMargin())
            .kitCard()
            .padding(horizontal = KitGeometry.CARD_INSET, vertical = 14.dp)
            .testTag("block-progress"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                if (progress.label.isNotEmpty()) KitText(progress.label, KitType.Row, Surface.ink)
                if (progress.count_label.isNotEmpty()) KitText(progress.count_label, KitType.Meta, Surface.meta)
            }
            progress.cancel?.let { cancel ->
                KitLink(
                    label = cancel.label.ifEmpty { KitWords.CANCEL },
                    onClick = { onTap(cancel.selector_id) },
                    dense = true,
                    enabled = cancel.enabled,
                    modifier = Modifier.testTag(cancel.selector_id.ifEmpty { "progress-cancel" }),
                )
            }
        }
        if (progress.courtyard) {
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                CourtyardLoader(size = 40.dp, description = progress.label)
            }
        } else {
            KitProgressBar(label = progress.label, fraction = fraction, height = 6.dp)
        }
    }
}

@Composable
internal fun RoomEmptyBlock(
    empty: RoomEmpty,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val glyph = empty.glyph?.takeIf { it.icon.isNotEmpty() }
    KitEmptyCard(
        title = empty.title.takeIf { it.isNotEmpty() },
        body = empty.body,
        iconKey = glyph?.icon,
        mark = glyph?.mark,
        hasAction = empty.action != null,
        testTag = "block-empty",
        modifier = modifier.fillMaxWidth().padding(horizontal = blockMargin(), vertical = 8.dp),
    ) {
        empty.action?.let { action ->
            if (action.quiet) {
                OutlineButton(
                    label = action.label,
                    testTag = action.selector_id.ifEmpty { "empty-action" },
                    modifier = Modifier.padding(top = 16.dp),
                ) { onTap(action.selector_id) }
            } else {
                KitPillButton(
                    label = action.label,
                    enabled = action.enabled,
                    testTag = action.selector_id.ifEmpty { "empty-action" },
                    iconKey = action.icon,
                    modifier = Modifier.padding(top = 16.dp),
                    onPress = { onTap(action.selector_id) },
                )
            }
        }
        empty.also?.let { also ->
            KitLink(
                also.label,
                onClick = { onTap(also.selector_id) },
                modifier = Modifier.padding(top = 4.dp).testTag(also.selector_id),
            )
        }
    }
}

@Composable
internal fun RoomWallBlock(
    wall: RoomWall,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    LaunchedEffect(wall.ask_now) {
        if (wall.ask_now) wall.unlock?.let { onTap(it.selector_id) }
    }
    Column(
        modifier
            .fillMaxWidth()
            .padding(start = KitGeometry.GUTTER, end = KitGeometry.GUTTER, top = 40.dp)
            .testTag("block-wall"),
        horizontalAlignment = Alignment.Start,
    ) {
        val accent = appAccent()
        Box(
            Modifier.size(64.dp).clip(CircleShape).background(accent.wash(centraidDark())).clearAndSetSemantics { },
            contentAlignment = Alignment.Center,
        ) {
            CentraidIcon(iconKey = "Lock", tint = accent.text, size = 30.dp)
        }
        if (wall.title.isNotEmpty()) {
            Text(
                wall.title,
                style = kitTextStyle(KitType.Section),
                color = Surface.ink,
                modifier = Modifier.padding(top = 18.dp, bottom = 8.dp).semantics { heading() },
            )
        }
        if (wall.body.isNotEmpty()) {
            Text(wall.body, style = kitTextStyle(KitType.Row), color = Surface.body)
        }
        if (wall.note.isNotEmpty()) {
            Text(wall.note, style = kitTextStyle(KitType.Meta), color = Surface.meta, modifier = Modifier.padding(top = 10.dp))
        }
        if (wall.failure.isNotEmpty()) {
            val box = RoundedCornerShape(10.dp)
            Text(
                wall.failure,
                style = kitTextStyle(KitType.Meta),
                color = Surface.ink,
                modifier = Modifier
                    .padding(top = 16.dp)
                    .fillMaxWidth()
                    .clip(box)
                    .background(Surface.fill)
                    .border(1.dp, Surface.border, box)
                    .padding(horizontal = 12.dp, vertical = 10.dp)
                    .testTag("wall-failure")
                    .semantics { liveRegion = LiveRegionMode.Polite },
            )
        }
        wall.unlock?.let { unlock ->
            InkButton(
                label = unlock.label,
                enabled = unlock.enabled,
                iconKey = unlock.icon,
                testTag = unlock.selector_id.ifEmpty { "wall-unlock" },
                modifier = Modifier.padding(top = 20.dp),
                onPress = { onTap(unlock.selector_id) },
            )
        }
    }
}

@Composable
internal fun RoomTilesBlock(
    tiles: RoomTiles,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val rows = tiles.tiles.chunked(2)
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = blockMargin())
            .testTag("block-tiles"),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        rows.forEach { pair ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                pair.forEach { tile ->
                    Column(
                        Modifier
                            .weight(1f)
                            .kitCard()
                            .heightIn(min = if (tiles.compact) 0.dp else 96.dp)
                            .clickable(enabled = tile.selector_id.isNotEmpty()) { onTap(tile.selector_id) }
                            .padding(if (tiles.compact) 12.dp else 14.dp)
                            .testTag(tile.selector_id.ifEmpty { "tile-${tile.label}" })
                            .semantics(mergeDescendants = true) { role = Role.Button },
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        tile.glyph?.takeIf { !tiles.compact }?.let { glyph ->
                            val mark = glyph.mark
                            if (mark != null) {
                                CourtyardMarkView(mark, size = 22.dp)
                            } else {
                                CentraidIcon(
                                    iconKey = glyph.icon.ifEmpty { "CheckCircle" },
                                    tint = appAccent().text,
                                    size = 22.dp,
                                )
                            }
                        }
                        KitText(tile.label, KitType.Row, Surface.ink, maxLines = 1)
                        if (tile.subtitle.isNotEmpty()) {
                            KitText(tile.subtitle, KitType.Meta, Surface.meta, maxLines = 2)
                        }
                    }
                }
                if (pair.size == 1) Spacer(Modifier.weight(1f))
            }
        }
    }
}

@Composable
internal fun RoomTrashBlock(
    trash: RoomTrash,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val largest = rememberLargestText()
    Column(
        modifier
            .fillMaxWidth()
            .padding(horizontal = KitGeometry.GUTTER)
            .testTag("block-trash"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (trash.heading.isNotEmpty()) {
            KitText(trash.heading, KitType.Meta, Surface.meta, Modifier.semantics { heading() })
        }
        if (trash.rows.isNotEmpty()) {
            Column(Modifier.fillMaxWidth().kitCard()) {
                trash.rows.forEachIndexed { index, row ->
                    val actions: @Composable RowScope.() -> Unit = {
                        if (row.restore_selector_id.isNotEmpty()) {
                            KitLink(
                                label = KitWords.TRASH_RESTORE,
                                onClick = { onTap(row.restore_selector_id) },
                                modifier = Modifier.testTag(row.restore_selector_id),
                            )
                        }
                    }
                    val words: @Composable ColumnScope.() -> Unit = {
                        KitText(row.title, KitType.Row, Surface.ink, maxLines = if (largest) Int.MAX_VALUE else 2)
                        if (row.detail.isNotEmpty()) MetaLine(listOf(row.detail))
                        if (row.meta.isNotEmpty()) MetaLine(listOf(row.meta))
                    }
                    val menu = buildList {
                        if (row.restore_selector_id.isNotEmpty()) {
                            add(KitRowAction("restore", KitWords.TRASH_RESTORE, menuOnly = true) { onTap(row.restore_selector_id) })
                        }
                        if (row.purge_selector_id.isNotEmpty()) {
                            add(
                                KitRowAction("purge", KitWords.TRASH_PURGE, KitRowAction.Tone.Red, icon = "Trash") {
                                    onTap(row.purge_selector_id)
                                },
                            )
                        }
                    }
                    KitSwipeRow(menu) {
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clickable(enabled = row.selector_id.isNotEmpty(), role = Role.Button) { onTap(row.selector_id) }
                            .heightIn(min = KitGeometry.ROW_MIN)
                            .padding(start = if (row.mark == null) KitGeometry.CARD_INSET else 12.dp, end = 10.dp, top = 6.dp, bottom = 6.dp)
                            .testTag(row.selector_id.ifEmpty { "trash-row-$index" }),
                    ) {
                        Row(
                            Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(KitGeometry.CARD_INSET),
                        ) {
                            row.mark?.let { RoomMarkView(it, onTap, size = 32.dp) }
                            Column(Modifier.weight(1f), content = words)
                            if (!largest) actions()
                        }
                        if (largest) {
                            Row(
                                Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End),
                                content = actions,
                            )
                        }
                    }
                    }
                    if (index < trash.rows.lastIndex) RoomHairline()
                }
            }
        }
        NextPageFoot(trash.next_page_selector_id, trash.next_page_failed, onTap)
        trash.empty_trash?.let { emptyAction ->
            KitText(
                emptyAction.label,
                KitType.Key,
                if (emptyAction.enabled) StateColor.Red.text else Surface.meta,
                Modifier
                    .clickable(enabled = emptyAction.enabled, role = Role.Button) { onTap(emptyAction.selector_id) }
                    .heightIn(min = KitGeometry.ROW_MIN)
                    .wrapContentHeight()
                    .testTag(emptyAction.selector_id.ifEmpty { "trash-empty" }),
            )
        }
    }
}

@Composable
internal fun RoomConfirmBlock(
    confirm: RoomConfirm,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    ConfirmSheet(confirm, onTap, modifier.testTag("block-confirm"))
}

@Composable
internal fun RoomMenuBlock(
    menu: RoomMenu,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier
            .fillMaxWidth()
            .testTag(menu.selector_id.ifEmpty { "block-menu" }),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        menu.sections.forEach { section ->
            if (section.heading.isNotEmpty()) {
                KitText(
                    section.heading,
                    KitType.Meta,
                    Surface.meta,
                    Modifier.padding(horizontal = KitGeometry.GUTTER, vertical = 4.dp).semantics { heading() },
                )
            }
            section.items.forEachIndexed { index, item ->
                SheetRow(
                    label = item.label,
                    iconKey = item.icon.takeIf { it.isNotEmpty() },
                    detail = item.secondary,
                    value = item.value_,
                    chevron = item.chevron || item.submenu.isNotEmpty(),
                    destructive = item.destructive,
                    selected = item.checked,
                    enabled = item.enabled,
                    divider = index < section.items.lastIndex,
                    testTag = item.selector_id.ifEmpty { "menu-item-$index" },
                    onTap = { onTap(item.selector_id) },
                )
            }
        }
    }
}

@Composable
internal fun RoomDropdownMenu(
    menu: RoomMenu,
    expanded: Boolean,
    onDismiss: () -> Unit,
    initialSubmenu: RoomMenuItem? = null,
    onTap: (String) -> Unit,
) {
    var activeSubmenu by remember(expanded, initialSubmenu) { mutableStateOf(initialSubmenu) }
    if (menu.sheet) {
        if (expanded) {
            SheetRoom(title = menu.title, onDismiss = onDismiss, expanded = true) {
                RoomMenuBlock(menu.copy(title = ""), onTap = { id -> onDismiss(); onTap(id) })
            }
        }
        return
    }
    KitMenu(
        expanded = expanded,
        onDismissRequest = {
            activeSubmenu = null
            onDismiss()
        },
        modifier = Modifier.menuTestIds().testTag(menu.selector_id.ifEmpty { "room-dropdown" }),
        containerColor = Surface.card,
    ) {
        val sub = activeSubmenu
        if (sub != null) {
            KitMenuItem(
                text = { Text(sub.label, style = kitTextStyle(KitType.Key), color = Surface.ink) },
                leadingIcon = { CentraidIcon("ChevronLeft", tint = Surface.meta, size = 16.dp) },
                onClick = { activeSubmenu = null },
            )
            RoomHairline()
            val subChoice = sub.submenu.any { it.checked }
            sub.submenu.forEach { child ->
                RoomDropdownItem(child, choice = subChoice, onTap = {
                    activeSubmenu = null
                    onTap(child.selector_id)
                }, onOpenSubmenu = {})
            }
        } else {
            val choice = menu.sections.any { section -> section.items.any { it.checked } }
            menu.sections.forEachIndexed { sIndex, section ->
                if (sIndex > 0) KitMenuDivider()
                if (section.heading.isNotEmpty()) {
                    KitText(
                        section.heading,
                        KitType.Meta,
                        Surface.meta,
                        Modifier.padding(start = if (choice) KIT_MENU_WORDS else 16.dp, top = 4.dp, bottom = 2.dp),
                    )
                }
                section.items.forEach { item ->
                    RoomDropdownItem(
                        item = item,
                        choice = choice,
                        onTap = { onTap(item.selector_id) },
                        onOpenSubmenu = { activeSubmenu = item },
                    )
                }
            }
        }
    }
}

@Composable
internal fun RoomDropdownItem(
    item: RoomMenuItem,
    choice: Boolean = false,
    onTap: () -> Unit,
    onOpenSubmenu: () -> Unit,
) {
    val hasSub = item.submenu.isNotEmpty()
    val ink = if (item.destructive) StateColor.Red.text else Surface.ink
    KitMenuAction(
        label = item.label,
        icon = item.icon,
        secondary = item.secondary,
        destructive = item.destructive,
        enabled = item.enabled,
        opens = hasSub || item.chevron,
        check = if (choice) ({ KitMenuCheck(item.checked) }) else null,
        trailing = if (choice && item.icon.isNotEmpty()) ({ CentraidIcon(item.icon, tint = ink, size = KIT_MENU_LEAD) }) else null,
        onClick = { if (hasSub) onOpenSubmenu() else onTap() },
        modifier = Modifier
            .testTag(item.selector_id.ifEmpty { "dropdown-${item.label}" })
            .semantics { selected = item.checked },
    )
}


private val APP_IDS = setOf("calendar", "reminders", "photos", "money", "health", "people", "locker", "notes", "docs")
