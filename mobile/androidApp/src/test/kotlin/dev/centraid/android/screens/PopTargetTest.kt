package dev.centraid.android.screens

import centraid.core.v1.PairLaptopState
import centraid.core.v1.StackEntry
import centraid.core.v1.TabStack
import centraid.core.v1.ViewState
import centraid.core.v1.WordsEnterState
import centraid.core.v1.WordsMakeState
import centraid.core.v1.WordsShowState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PopTargetTest {
    private val tabs = listOf(
        TabStack(tab = "home", entries = listOf(StackEntry(instance = 1))),
        TabStack(tab = "backup", entries = listOf(StackEntry(instance = 2), StackEntry(instance = 3), StackEntry(instance = 4))),
    )

    @Test
    fun aFinishedScreenIsFoundWhereverItSitsInItsStack() {
        assertEquals("backup", tabHolding(tabs, 4)?.tab)
        assertEquals("backup", tabHolding(tabs, 3)?.tab)
        assertEquals("home", tabHolding(tabs, 1)?.tab)
    }

    @Test
    fun aScreenAlreadyPoppedHasNoTab() {
        assertNull(tabHolding(tabs, 9))
    }

    @Test
    fun aPageThatHasFinishedGivesItsPlaceToTheOneItOpens() {
        val entries = listOf(StackEntry(instance = 1), StackEntry(instance = 5))
        fun top(view: ViewState) = finishedOnTop(entries, mapOf(5L to view))

        assertEquals(5L, top(ViewState(words_enter = WordsEnterState(finished = true))))
        assertEquals(5L, top(ViewState(words_make = WordsMakeState(finished = true))))
        assertEquals(5L, top(ViewState(words_show = WordsShowState(finished = true))))
        assertEquals(5L, top(ViewState(pair_laptop = PairLaptopState(finished = true))))
        assertNull(top(ViewState(words_enter = WordsEnterState())))
        assertNull(finishedOnTop(entries, mapOf(1L to ViewState(words_enter = WordsEnterState(finished = true)))))
    }
}
