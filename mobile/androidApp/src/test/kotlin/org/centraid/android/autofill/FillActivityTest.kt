package org.centraid.android.autofill

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.Signature
import android.content.pm.SigningInfo
import android.view.View
import android.view.WindowManager
import android.view.autofill.AutofillId
import androidx.credentials.provider.CallingAppInfo
import centraid.core.v1.LockerFillAsk
import centraid.core.v1.LockerFillBox
import centraid.core.v1.LockerFillPlace
import centraid.core.v1.LockerFillRequest
import centraid.core.v1.LockerSaveAsk
import centraid.core.v1.ShellFillLogin
import okio.ByteString.Companion.toByteString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FillActivityTest {
    private val context: Context = RuntimeEnvironment.getApplication()

    private fun id(): AutofillId = View(context).apply { id = View.generateViewId() }.autofillId

    @Suppress("DEPRECATION")
    private fun Intent.holds(secret: String): Boolean =
        extras?.keySet().orEmpty().any { key ->
            val value = extras?.get(key)
            (value as? ByteArray)?.toByteString()?.utf8()?.contains(secret) == true || value.toString().contains(secret)
        }

    @Test
    fun aLoginToKeepIsNotInTheIntentTheSystemHolds() {
        val login = LockerFillRequest(save = LockerSaveAsk(username = "FILL-NAME", password = "FILL-SECRET"))
        val intent = shadowOf(FillActivity.toKeep(context, login)).savedIntent
        assertFalse(intent.holds("FILL-SECRET"))
        assertFalse(intent.holds("FILL-NAME"))
        val ask = LockerFillAsk(place = LockerFillPlace(address = "https://rail.example"))
        assertNotNull(FillActivity.toFill(context, ask, listOf(FillBox(id(), LockerFillBox.LOCKER_FILL_BOX_PASSWORD))))
    }

    @Test
    fun thePageIsInNoPictureNoRecentListAndNoOtherAppsReach() {
        val page = shadowOf(context.packageManager).getInternalMutablePackageInfo(context.packageName)
            .activities.orEmpty().single { it.name == FillActivity::class.java.name }
        assertFalse(page.exported)
        assertTrue(page.flags and ActivityInfo.FLAG_EXCLUDE_FROM_RECENTS != 0)
        assertNull(page.taskAffinity)
        val shown = Robolectric.buildActivity(FillActivity::class.java).create().get()
        assertTrue(shown.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
    }

    @Test
    fun aPhoneWithNoVaultFillsNothingAndMakesNone() {
        val shown = Robolectric.buildActivity(FillActivity::class.java).setup().get()
        assertTrue(shown.isFinishing)
        assertEquals(android.app.Activity.RESULT_CANCELED, shadowOf(shown).resultCode)
        assertFalse(hasVault(context))
    }

    @Test
    fun onlyTheBoxesAskedForAreFilled() {
        val login = ShellFillLogin(username = "alex", password = "one", code = "")
        val name = FillBox(id(), LockerFillBox.LOCKER_FILL_BOX_USERNAME)
        val code = FillBox(id(), LockerFillBox.LOCKER_FILL_BOX_CODE)
        assertNotNull(Suggestions.filled(context, listOf(name, code), login))
        assertNull(Suggestions.filled(context, listOf(code), login))
    }

    @Test
    fun aBrowserIsBelievedOnlyWhenItsCertificateIsKnownAndAnAppOnlyForItsOwnSite() {
        val certificate = "browser certificate".toByteArray()
        val signing = SigningInfo().also { shadowOf(it).setSignatures(arrayOf(Signature(certificate))) }
        val print = certificate.toByteString().sha256().hex().uppercase().chunked(2).joinToString(":")
        fun list(app: String) = """{"apps":[{"type":"android","info":{"package_name":"$app",
            "signatures":[{"build":"release","cert_fingerprint_sha256":"$print"}]}}]}"""
        val request = """{"rpId":"rail.example","challenge":"AQID"}"""
        val browser = CallingAppInfo("com.example.browser", signing, "https://rail.example/")
        val known = clientOf(context, browser, list("com.example.browser"), request, null, creating = false)
        assertEquals("https://rail.example", known?.origin)
        assertFalse(known!!.site_checked)
        assertNull(clientOf(context, browser, list("com.example.other"), request, null, creating = false))
        val app = CallingAppInfo("com.example.rail", signing)
        assertNull(clientOf(context, app, list("com.example.browser"), request, null, creating = false))
        assertEquals(listOf(certificate.toByteString().sha256()), signersOf(signing))
    }
}
