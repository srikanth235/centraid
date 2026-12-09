package dev.centraid.android.kit

import centraid.core.v1.AssistNetwork
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatDeviceFactsTest {
    @Test
    fun debugFactsParseAnySubsetAndIgnoreTheRest() {
        val all = ChatDeviceFacts.parse("network=cellular, free=200000000,memory=2000000000,hold=1,cap=3")
        assertEquals(AssistNetwork.ASSIST_NETWORK_CELLULAR, all.network)
        assertEquals(200_000_000L, all.freeBytes)
        assertEquals(2_000_000_000L, all.memoryBytes)
        assertTrue(all.hold)
        assertEquals(3, all.pendingCap)

        val none = ChatDeviceFacts.parse("network=satellite,free=lots,hold=0,cap=0,colour=red")
        assertNull(none.network)
        assertNull(none.freeBytes)
        assertFalse(none.hold)
        assertNull(none.pendingCap)
    }

    @Test
    fun noDebugTextOverridesNothing() {
        assertEquals(ChatDeviceFacts.Override(), ChatDeviceFacts.parse(""))
    }
}
