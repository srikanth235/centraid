package dev.centraid.android.kit

import org.junit.Test
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue

class ChoiceControlTest {
    @Test
    fun threeShortWordsStaySegmentedAtNormalTextSize() {
        assertFalse(choiceNeedsMenu(listOf("System", "Light", "Dark"), largestText = false))
    }

    @Test
    fun moreThanThreeOptionsLongWordsOrLargestTextBecomeAMenuRow() {
        assertTrue(choiceNeedsMenu(listOf("A", "B", "C", "D"), largestText = false))
        assertTrue(choiceNeedsMenu(listOf("Use the phone's region", "Metric"), largestText = false))
        assertTrue(choiceNeedsMenu(listOf("On", "Off"), largestText = true))
    }
}
