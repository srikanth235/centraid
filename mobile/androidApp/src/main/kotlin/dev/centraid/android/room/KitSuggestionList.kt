package dev.centraid.android.room

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import centraid.core.v1.RoomNoteMentionCandidate
import centraid.core.v1.RoomNoteMentionSuggest
import dev.centraid.android.kit.CentraidIcon
import dev.centraid.android.kit.KitGeometry
import dev.centraid.android.kit.KitText
import dev.centraid.android.kit.KitType
import dev.centraid.android.kit.Surface
import dev.centraid.android.kit.appAccent
import dev.centraid.android.theme.centraidDark

internal val SuggestionRowHeight = 48.dp

private val SuggestionListMax = SuggestionRowHeight * 3 + 24.dp

internal fun suggestionListOpen(suggest: RoomNoteMentionSuggest?): Boolean =
    suggest != null && (suggest.candidates.isNotEmpty() || suggest.unavailable.isNotEmpty())

/** The one suggestion list: what `@`, `[[` and `#` offer in a note, a Reminders field or Chat. The caller places it. */
@Composable
internal fun KitSuggestionList(
    suggest: RoomNoteMentionSuggest,
    tagPrefix: String,
    onTap: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val shape = RoundedCornerShape(18.dp)
    Box(
        modifier
            .fillMaxWidth()
            .shadow(12.dp, shape)
            .clip(shape)
            .background(Surface.card)
            .border(KitGeometry.HAIRLINE, Surface.border, shape)
            .testTag("$tagPrefix-list"),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .heightIn(max = SuggestionListMax)
                .verticalScroll(rememberScrollState()),
        ) {
            if (suggest.unavailable.isNotEmpty()) KitText(suggest.unavailable, KitType.Meta, Surface.meta, Modifier.padding(12.dp))
            suggest.candidates.forEachIndexed { idx, candidate ->
                SuggestionRow(candidate, "$tagPrefix-$idx", onTap)
            }
        }
    }
}

/** The same list pinned just above the keyboard, for a field in a form where the caret is off screen. */
@Composable
internal fun DockedSuggestionList(
    suggest: RoomNoteMentionSuggest,
    tagPrefix: String,
    onTap: (String) -> Unit,
) {
    val density = LocalDensity.current
    val bottomInset = maxOf(WindowInsets.ime.getBottom(density), WindowInsets.navigationBars.getBottom(density))
    val root = LocalView.current.rootView
    val gap = with(density) { 8.dp.roundToPx() }
    val position = remember(bottomInset, root, gap) {
        object : PopupPositionProvider {
            override fun calculatePosition(
                anchorBounds: IntRect,
                windowSize: IntSize,
                layoutDirection: LayoutDirection,
                popupContentSize: IntSize,
            ): IntOffset = IntOffset(0, maxOf(root.height - bottomInset - gap - popupContentSize.height, 0))
        }
    }
    Popup(popupPositionProvider = position, properties = PopupProperties(focusable = false)) {
        KitSuggestionList(
            suggest = suggest,
            tagPrefix = tagPrefix,
            onTap = onTap,
            modifier = Modifier.padding(horizontal = KitGeometry.GUTTER),
        )
    }
}

@Composable
private fun SuggestionRow(
    candidate: RoomNoteMentionCandidate,
    fallbackTag: String,
    onTap: (String) -> Unit,
) {
    val accent = appAccent(candidate.app_key)
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = SuggestionRowHeight)
            .clickable(enabled = candidate.selector_id.isNotEmpty()) { onTap(candidate.selector_id) }
            .padding(horizontal = 16.dp)
            .testTag(candidate.selector_id.ifEmpty { fallbackTag })
            .semantics(mergeDescendants = true) { role = Role.Button },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            Modifier
                .size(30.dp)
                .clip(RoundedCornerShape(11.dp))
                .background(accent.tint ?: accent.wash(centraidDark())),
            contentAlignment = Alignment.Center,
        ) {
            CentraidIcon(candidate.icon, tint = accent.fill, size = 15.dp)
        }
        KitText(candidate.title, KitType.Row, Surface.ink, Modifier.weight(1f), maxLines = 1)
        if (candidate.noun.isNotEmpty()) {
            KitText(candidate.noun, KitType.Meta, Surface.meta, maxLines = 1)
        }
    }
}

private val MentionWikiLink = Regex("\\[\\[[^\\]]+\\]\\]")
private val MentionAt = Regex("(?<=^|\\s)@[\\p{L}\\p{N}_.-]+")
private val MentionTag = Regex("(?<=^|[\\s(,])#[\\p{L}_][\\p{L}\\p{N}_/-]*")

/** Where a mention or a `#tag` stands in a text: one chip style in every field that takes them. */
internal fun mentionSpans(raw: String): List<IntRange> =
    (MentionWikiLink.findAll(raw) + MentionAt.findAll(raw) + MentionTag.findAll(raw)).map { it.range }.toList()

internal fun mentionStyle(ink: androidx.compose.ui.graphics.Color, tint: androidx.compose.ui.graphics.Color) =
    androidx.compose.ui.text.SpanStyle(
        color = ink,
        background = tint,
        fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
    )
