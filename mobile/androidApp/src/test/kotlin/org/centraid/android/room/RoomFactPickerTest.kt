package org.centraid.android.room

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import centraid.core.v1.Room
import centraid.core.v1.RoomBlock
import centraid.core.v1.RoomChange
import centraid.core.v1.RoomChoice
import centraid.core.v1.RoomChoiceStyle
import centraid.core.v1.RoomFact
import centraid.core.v1.RoomFactKind
import centraid.core.v1.RoomFacts
import centraid.core.v1.RoomField
import centraid.core.v1.RoomHero
import centraid.core.v1.RoomKind
import centraid.core.v1.RoomMoment
import centraid.core.v1.RoomMomentKind
import centraid.core.v1.RoomOption
import centraid.core.v1.RoomReady
import centraid.core.v1.RoomRow
import centraid.core.v1.RoomSection
import org.centraid.android.kit.KitWords
import org.centraid.android.theme.CentraidTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "en-rUS-w411dp-h891dp-xhdpi", sdk = [34])
class RoomFactPickerTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val taps = mutableListOf<String>()
    private val changes = mutableListOf<RoomChange>()
    private val day = RoomMoment(
        kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY,
        value_ = "2026-12-11",
        day_label = "Friday 11 December",
        clearable = true,
    )
    private val due = RoomFact(
        label = "Due",
        value_ = day.day_label,
        kind = RoomFactKind.ROOM_FACT_KIND_DATE,
        open_selector_id = "due/4",
        moment = day,
    )
    private val current = mutableStateOf(due)

    private fun show(vararg extra: RoomFact) {
        rule.setContent {
            CentraidTheme(dark = false) {
                val facts = RoomFacts(facts = listOf(current.value, *extra), inline_ = true)
                RoomView(
                    room = Room(
                        key = "detail",
                        kind = RoomKind.ROOM_KIND_PUSHED_PAGE,
                        ready = RoomReady(blocks = listOf(
                            RoomBlock(hero = RoomHero(title = "Parcel", leading = true)),
                            RoomBlock(facts = facts),
                        )),
                    ),
                    onTap = taps::add,
                    onChange = changes::add,
                )
            }
        }
    }

    private fun open() {
        rule.onNodeWithTag("due/4")
            .assertHasClickAction()
            .assertHeightIsAtLeast(48.dp)
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button))
            .performClick()
    }

    @Test
    fun delayedDismissalAndDuplicatePicksCannotAffectTheNextOpeningOfTheSameFact() {
        val state = FactDayPickerState()
        state.open(due)
        val first = state.active!!
        state.open(due)
        assertEquals(first, state.active)
        assertEquals("2026-12-12", state.finish(first, "2026-12-12")?.moment)
        assertEquals(null, state.active)
        assertEquals(null, state.finish(first, "2026-12-12"))
        state.open(due)
        val second = state.active!!
        assertEquals(null, state.finish(first))
        assertEquals(null, state.finish(first, ""))
        assertEquals(second, state.active)
        assertEquals(2L, state.finish(second, "")?.seq)
    }

    @Test
    fun clearingUsesTheOriginallyOpenedSelectorAfterARefresh() {
        show()
        open()
        rule.runOnIdle { current.value = due.copy(open_selector_id = "due/5") }
        rule.onNodeWithText(KitWords.REMOVE_DATE).assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("due/4" to ""), changes.map { it.selector_id to it.moment })
        assertTrue(taps.isEmpty())
    }

    @Test
    fun chosenDaySendsOnlyTheDayAndTheOriginalRevision() {
        show()
        open()
        rule.onNodeWithText("December 12", substring = true).performClick()
        assertEquals(listOf(RoomChange(selector_id = "due/4", seq = 1, moment = "2026-12-12")), changes)
        assertTrue(taps.isEmpty())
    }

    @Test
    fun sameDayClosesThePickerWithoutWriting() {
        show()
        open()
        rule.onNodeWithText("December 11", substring = true).performClick()
        rule.onNodeWithText(KitWords.REMOVE_DATE).assertDoesNotExist()
        assertTrue(changes.isEmpty())
        assertTrue(taps.isEmpty())
    }

    @Test
    fun emptyDateCanBeOpenedButCannotBeCleared() {
        current.value = due.copy(value_ = "None", moment = day.copy(value_ = "", day_label = "", clearable = false))
        show()
        open()
        rule.onNodeWithText(KitWords.REMOVE_DATE).assertDoesNotExist()
        rule.onNodeWithText(KitWords.DONE).assertDoesNotExist()
        rule.onNodeWithText(KitWords.CANCEL).assertDoesNotExist()
        assertTrue(changes.isEmpty())
    }

    @Test
    fun timedDateSendsOnlyTheDayWithoutOpeningTimeOrSavingAnUnchangedDay() {
        current.value = due.copy(moment = day.copy(
            kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
            value_ = "2026-12-11T18:45",
            display = "Fri 11 Dec · 18:45 · America/New_York",
            time_label = "18:45",
            zone = "America/New_York",
        ))
        show()
        open()
        val header = rule.onNodeWithText("Fri 11 Dec · 18:45 · America/New_York").assertIsDisplayed()
        val calendar = rule.onNodeWithTag("fact-calendar").assertIsDisplayed()
        assertTrue(header.fetchSemanticsNode().boundsInRoot.bottom <= calendar.fetchSemanticsNode().boundsInRoot.top)
        rule.onNodeWithText("December 11", substring = true).performClick()
        rule.onNodeWithText(KitWords.REMOVE_DATE).assertDoesNotExist()
        assertTrue(changes.isEmpty())
        open()
        rule.onNodeWithText("December 13", substring = true).performClick()
        rule.onNodeWithText(KitWords.DONE).assertDoesNotExist()
        assertEquals(listOf("2026-12-13"), changes.map { it.moment })
    }

    @Test
    fun anOpenMonthKeepsTheTimeOfThePickedDayAndFollowsTheValueRustGives() {
        val field = mutableStateOf(RoomField(
            selector_id = "field/starts",
            label = "Starts",
            moment = day.copy(
                kind = RoomMomentKind.ROOM_MOMENT_KIND_DAY_TIME,
                value_ = "2026-12-11T18:45",
                time_label = "18:45",
                month_open = true,
            ),
        ))
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.width(320.dp).verticalScroll(rememberScrollState())) {
                    RoomFieldView(field = field.value, onTap = taps::add, onChange = changes::add)
                }
            }
        }
        rule.onNodeWithTag("field/starts-day").assertDoesNotExist()
        rule.onNodeWithTag("field/starts-month").assertIsDisplayed()
        rule.onNodeWithText("December 11", substring = true).assertIsSelected()
        rule.onNodeWithText("December 18", substring = true).performClick()
        assertEquals(listOf("2026-12-18T18:45"), changes.map { it.moment })
        rule.runOnIdle {
            field.value = field.value.copy(moment = field.value.moment!!.copy(value_ = "2026-12-18T18:45"))
        }
        rule.onNodeWithText("December 18", substring = true).assertIsSelected()
        rule.onNodeWithText("December 11", substring = true).assertIsNotSelected()
    }

    @Test
    fun choiceSheetExposesTheSelectedOptionAndFullSizeTargets() {
        val options = listOf(
            RoomBlock(row = RoomRow(selector_id = "none", title = "None", selected = true)),
            RoomBlock(row = RoomRow(selector_id = "low", title = "Low")),
            RoomBlock(row = RoomRow(selector_id = "high", title = "High")),
        )
        val block = RoomBlock(section = RoomSection(blocks = options))
        val room = Room(kind = RoomKind.ROOM_KIND_SHEET, ready = RoomReady(blocks = listOf(block)))
        rule.setContent {
            CentraidTheme(dark = false) { RoomSheetBody(room, taps::add, {}) }
        }
        rule.onNodeWithTag("none").assertIsSelected().assertHeightIsAtLeast(48.dp)
        rule.onNodeWithTag("low").assertIsNotSelected().assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("low"), taps)
    }

    @Test
    fun repeatAndContactUseTheirExistingOpenActions() {
        current.value = due.copy(moment = null)
        show(RoomFact(
            label = "Phone",
            kind = RoomFactKind.ROOM_FACT_KIND_PHONE,
            value_ = "5550100",
            open_selector_id = "open/contact",
        ))
        open()
        rule.onNodeWithTag("open/contact").performClick()
        assertEquals(listOf("due/4", "open/contact"), taps)
        assertTrue(changes.isEmpty())
    }

    @Test
    fun focusedRepeatScrollsIntoViewWithoutOpeningTheMenu() {
        val choice = RoomChoice(
            selector_id = "repeat",
            style = RoomChoiceStyle.ROOM_CHOICE_STYLE_MENU,
            label = "Repeat",
            options = listOf(
                RoomOption(id = "week", label = "Weekly", selected = true),
                RoomOption(id = "month", label = "Monthly"),
            ),
        )
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.height(180.dp).verticalScroll(rememberScrollState())) {
                    Spacer(Modifier.height(650.dp))
                    RoomFieldView(
                        field = RoomField(selector_id = "repeat", label = "Repeat", focused = true, choice = choice),
                        onTap = taps::add,
                        onChange = changes::add,
                    )
                }
            }
        }
        rule.onNodeWithText("Weekly").assertIsDisplayed()
        rule.onNodeWithText("Monthly").assertDoesNotExist()
        assertTrue(changes.isEmpty())
    }

    @Test
    fun focusedDueScrollsIntoViewWithoutOpeningOrChanging() {
        rule.setContent {
            CentraidTheme(dark = false) {
                Column(Modifier.height(180.dp).verticalScroll(rememberScrollState())) {
                    Spacer(Modifier.height(650.dp))
                    RoomFieldView(
                        field = RoomField(selector_id = "due", label = "Date", focused = true, moment = day),
                        onTap = taps::add,
                        onChange = changes::add,
                    )
                }
            }
        }
        rule.onNodeWithTag("due-day").assertIsDisplayed()
        rule.onNodeWithText(KitWords.DONE).assertDoesNotExist()
        assertTrue(changes.isEmpty())
    }
}
