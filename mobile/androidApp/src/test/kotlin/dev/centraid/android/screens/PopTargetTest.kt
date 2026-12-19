package dev.centraid.android.screens

import centraid.core.v1.StackEntry
import centraid.core.v1.TabStack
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
}
