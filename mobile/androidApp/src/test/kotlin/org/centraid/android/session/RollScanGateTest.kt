package org.centraid.android.session

import android.content.Context
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class RollScanGateTest {
    private val prefs = RuntimeEnvironment.getApplication().getSharedPreferences("gate-test", Context.MODE_PRIVATE)
    private val starts = mutableListOf<String>()
    private var marker: String? = "external_primary=v:7"
    private var asks = 0L

    @Before
    fun clear() {
        prefs.edit().clear().commit()
    }

    private fun pass(
        gate: RollScanGate,
        vault: String = "vault-a",
        fullAccess: Boolean = true,
        accept: Boolean = true,
        pages: Map<String, String> = mapOf("" to ""),
        during: () -> Unit = {},
    ) = runBlocking {
        val ask = ++asks
        gate.gone(ask, vault, fullAccess, { marker }) { start ->
            starts += start
            during()
            RollDeletions.Scan(emptyList(), pages.getValue(start))
        }
        if (accept) gate.accepted(ask, granted = true)
    }

    private fun launch(vault: String = "vault-a") = pass(RollScanGate(prefs), vault)

    @Test
    fun anUnchangedLibraryIsScannedOnceAcrossLaunches() {
        repeat(3) { launch() }
        assertEquals(1, starts.size)

        marker = "external_primary=v:8"
        repeat(2) { launch() }
        assertEquals(2, starts.size)
    }

    @Test
    fun onlyAFinishedAndAcceptedScanSavesTheMarker() {
        val pages = mapOf("" to "image:2", "image:2" to "")
        pass(RollScanGate(prefs), pages = pages)
        pass(RollScanGate(prefs), accept = false)
        launch()
        assertEquals(listOf("", "", ""), starts)

        val gate = RollScanGate(prefs)
        clear()
        starts.clear()
        repeat(3) { pass(gate, pages = pages) }
        assertEquals(listOf("", "image:2"), starts)
        launch()
        assertEquals(2, starts.size)
    }

    @Test
    fun theSavedMarkerIsTheOneReadBeforeTheScanBegan() {
        pass(RollScanGate(prefs), during = { marker = "external_primary=v:9" })
        launch()

        assertEquals(2, starts.size)
    }

    @Test
    fun anotherVaultPartialAccessAndARememberedPhotoEachScanAgain() {
        launch()
        launch("vault-b")
        launch("vault-b")
        assertEquals(2, starts.size)

        pass(RollScanGate(prefs), fullAccess = false)
        launch()
        assertEquals(3, starts.size)

        RollScanGate(prefs).forget()
        launch()
        assertEquals(4, starts.size)

        val gate = RollScanGate(prefs)
        gate.forget()
        pass(gate, during = gate::forget)
        launch()
        assertEquals(6, starts.size)
    }

    @Test
    fun aPlatformWithNoGenerationScansAtEveryLaunch() {
        marker = null
        repeat(3) { launch() }

        assertEquals(3, starts.size)
    }

    @Test
    @Config(sdk = [29])
    fun androidTenHasNoLibraryMarker() {
        assertEquals(null, RollDeletions.libraryMarker(RuntimeEnvironment.getApplication()))
    }
}
