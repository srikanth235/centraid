package dev.centraid.android.kit

import centraid.core.v1.Route
import centraid.core.v1.ShellOpenScreen
import centraid.core.v1.WordsShowRoute
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test

class ScreenEffectsRoutingTest {
    @Test
    fun openScreenForwardsTheCompleteRustRouteToTheExistingHost() {
        val requested = Route(
            screen = "words.show",
            sheet = true,
            words_show = WordsShowRoute(),
        )
        val opened = mutableListOf<Route>()

        val result = performOpenScreenEffect(ShellOpenScreen(route = requested), opened::add)

        assertEquals(listOf(requested), opened)
        assertNotNull(result.done)
        assertEquals(null, result.failed)
    }

    @Test
    fun malformedOpenScreenWithoutRouteFailsClosed() {
        val opened = mutableListOf<Route>()

        val result = performOpenScreenEffect(ShellOpenScreen(), opened::add)

        assertEquals(emptyList<Route>(), opened)
        assertEquals(EffectReason.UNAVAILABLE, result.failed?.reason)
        assertEquals(null, result.done)
    }
}
