package org.centraid.android.autofill

import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId
import centraid.core.v1.LockerFillBox.LOCKER_FILL_BOX_CODE as CODE
import centraid.core.v1.LockerFillBox.LOCKER_FILL_BOX_PASSWORD as PASSWORD
import centraid.core.v1.LockerFillBox.LOCKER_FILL_BOX_USERNAME as USERNAME
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LoginPageTest {
    private fun id(): AutofillId = View(RuntimeEnvironment.getApplication()).apply { id = View.generateViewId() }.autofillId

    private fun web(
        type: String,
        complete: String = "",
        words: String = "",
        domain: String? = "rail.example",
        text: String = "",
        focused: Boolean = false,
    ) = PageBox(
        id(), domain, "https", html = mapOf("type" to type, "autocomplete" to complete), words = words, text = text, focused = focused,
    )

    private fun kinds(vararg boxes: PageBox) = LoginPage.of("com.example.app", boxes.toList()).boxes.map { it.kind }

    @Test
    fun aBoxIsWhatThePageOrTheAppSaysItIs() {
        assertEquals(listOf(USERNAME, PASSWORD), kinds(web("email"), web("password")))
        assertEquals(listOf(USERNAME, PASSWORD), kinds(web("text", "username webauthn"), web("password", "current-password")))
        assertEquals(listOf(CODE), kinds(web("text", "one-time-code")))
        assertEquals(listOf(CODE), kinds(web("tel", words = "otp")))
        val typed = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        val app = listOf(PageBox(id(), hints = listOf("username")), PageBox(id(), inputType = typed))
        val page = LoginPage.of("com.example.app", app)
        assertEquals(listOf(USERNAME, PASSWORD), page.boxes.map { it.kind })
        assertEquals("", page.address)
    }

    @Test
    fun aPageThatAsksForNoLoginHasNoBox() {
        assertEquals(emptyList<Any>(), kinds(web("search", words = "login")))
        assertEquals("an email for news is no login", emptyList<Any>(), kinds(web("email", words = "email")))
        assertEquals(listOf(USERNAME), kinds(web("text", "username")))
    }

    @Test
    fun theBoxBeforeAPasswordIsItsNameWhenNothingSaysSo() {
        val page = LoginPage.of("com.example.app", listOf(web("text"), web("text", words = "customer"), web("password")))
        assertEquals(listOf(USERNAME, PASSWORD), page.boxes.map { it.kind })
        assertEquals("customer", page.boxes.first().box.words)
    }

    @Test
    fun aFrameOfAnotherSiteIsNeverFilledWithThePage() {
        val page = LoginPage.of(
            "com.android.chrome",
            listOf(web("password", domain = "ads.example"), web("email"), web("password", focused = true)),
        )
        assertEquals("https://rail.example", page.address)
        assertEquals(listOf(USERNAME, PASSWORD), page.boxes.map { it.kind })
        assertTrue(page.boxes.all { it.box.domain == "rail.example" })
    }

    @Test
    fun eachFrameFindsItsOwnNameBesideItsPassword() {
        val name = web("text", words = "member number", focused = true)
        val page = LoginPage.of(
            "com.android.chrome",
            listOf(web("email", domain = "news.example"), name, web("password")),
        )
        assertEquals("https://rail.example", page.address)
        assertEquals(listOf(USERNAME, PASSWORD), page.boxes.map { it.kind })
        assertEquals(name, page.boxes.first().box)
    }

    @Test
    fun aPasswordElsewhereDoesNotMakeAnEmailSubscriptionALogin() {
        val page = LoginPage.of(
            "com.android.chrome",
            listOf(web("email", domain = "news.example", focused = true), web("password")),
        )
        assertTrue(page.boxes.isEmpty())
    }

    @Test
    fun aOneTimeCodeBeforeAPasswordKeepsItsOwnKind() {
        assertEquals(listOf(CODE, PASSWORD), kinds(web("text", "one-time-code"), web("password")))
    }

    @Test
    fun aBoxFromAnotherSchemeCannotSupplyTheName() {
        val name = PageBox(id(), "rail.example", "http", hints = listOf("username"))
        assertEquals(listOf(PASSWORD), kinds(name, web("password", focused = true)))
    }

    @Test
    fun anExplicitCodeBetweenANameAndPasswordStaysACode() {
        assertEquals(
            listOf(USERNAME, CODE, PASSWORD),
            kinds(web("text"), web("tel", "one-time-code"), web("password")),
        )
    }

    @Test
    fun aNewPasswordIsKeptAndNeverFilled() {
        val page = LoginPage.of(
            "com.example.app",
            listOf(
                web("text", "username", text = "alex"),
                web("password", "current-password", text = "old"),
                web("password", "new-password", text = "new"),
            ),
        )
        assertEquals(listOf(USERNAME, PASSWORD), page.fillable.map { it.kind })
        assertEquals("new", page.typed(PASSWORD))
        assertEquals("alex", page.typed(USERNAME))
    }

    @Test
    fun whatWasTypedIsInNoDescription() {
        val box = web("password", text = "FILL-SECRET")
        val page = LoginPage.of("com.example.app", listOf(box))
        assertFalse(listOf(box, page, page.boxes, page.boxes.first()).joinToString().contains("FILL-SECRET"))
    }
}
