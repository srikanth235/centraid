package dev.centraid.android.autofill

import android.text.InputType
import android.view.View
import android.widget.EditText
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class CentraidAutofillServiceTest {

    @Test
    fun urlMatchModesEnforceDomainHostStartsWithExactRegexAndNever() {
        assertEquals(LockerUrlMatchMode.DOMAIN, LockerUrlMatchMode.fromRaw(null))

        val domainUrl = LockerAutofillUrl("https://portal.github.com/login", LockerUrlMatchMode.DOMAIN)
        assertTrue(LockerUrlMatcher.matchesUrl("https://gist.github.com/auth", domainUrl))
        assertFalse(LockerUrlMatcher.matchesUrl("https://evilgithub.com", domainUrl))

        val coUkUrl = LockerAutofillUrl("https://shop.bbc.co.uk", LockerUrlMatchMode.DOMAIN)
        assertTrue(LockerUrlMatcher.matchesUrl("https://news.bbc.co.uk/sign-in", coUkUrl))
        assertFalse(LockerUrlMatcher.matchesUrl("https://other.co.uk", coUkUrl))

        val hostUrl = LockerAutofillUrl("https://accounts.example.com/v1", LockerUrlMatchMode.HOST)
        assertTrue(LockerUrlMatcher.matchesUrl("https://accounts.example.com/login", hostUrl))
        assertFalse(LockerUrlMatcher.matchesUrl("https://mail.example.com/login", hostUrl))

        val prefixUrl = LockerAutofillUrl("https://example.com/app/", LockerUrlMatchMode.STARTS_WITH)
        assertTrue(LockerUrlMatcher.matchesUrl("https://example.com/app/login", prefixUrl))
        assertFalse(LockerUrlMatcher.matchesUrl("https://example.com/admin", prefixUrl))

        val exactUrl = LockerAutofillUrl("https://example.com/login?tenant=acme", LockerUrlMatchMode.EXACT)
        assertTrue(LockerUrlMatcher.matchesUrl("https://example.com/login?tenant=acme", exactUrl))
        assertFalse(LockerUrlMatcher.matchesUrl("https://example.com/login?tenant=other", exactUrl))

        val regexUrl = LockerAutofillUrl("^https://.*\\.internal\\.example\\.com/login$", LockerUrlMatchMode.REGEX)
        assertTrue(LockerUrlMatcher.matchesUrl("https://vpn.internal.example.com/login", regexUrl))
        assertFalse(LockerUrlMatcher.matchesUrl("https://vpn.external.example.com/login", regexUrl))
        assertFalse(LockerUrlMatcher.matchesUrl("https://example.com", LockerAutofillUrl("[invalid(", LockerUrlMatchMode.REGEX)))

        val neverUrl = LockerAutofillUrl("https://example.com", LockerUrlMatchMode.NEVER)
        assertFalse(LockerUrlMatcher.matchesUrl("https://example.com", neverUrl))
    }

    @Test
    fun androidAppPackagesMatchAcrossAppAndUrlContexts() {
        val item = LockerAutofillItem(
            id = "item-app",
            title = "Example App",
            username = "ada@example.com",
            secret = "hunter2",
            urls = listOf(LockerAutofillUrl("androidapp://com.example.mobile", LockerUrlMatchMode.DOMAIN)),
        )
        assertTrue(LockerUrlMatcher.matchesItem(ParsedFillContext(packageName = "com.example.mobile"), item))
        assertFalse(LockerUrlMatcher.matchesItem(ParsedFillContext(packageName = "com.other.mobile"), item))
        assertFalse(LockerUrlMatcher.matchesItem(ParsedFillContext(webDomain = "com.example.mobile"), item))
    }

    @Test
    fun snapshotParserExtractsWebDomainPackageNameAndFieldRoles() {
        val roots = listOf(
            AutofillNodeSnapshot(
                webDomain = "signin.example.com",
                webScheme = "https",
                packageName = "com.android.chrome",
                autofillType = View.AUTOFILL_TYPE_NONE,
                children = listOf(
                    AutofillNodeSnapshot(autofillHints = listOf(View.AUTOFILL_HINT_USERNAME)),
                    AutofillNodeSnapshot(inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD),
                    AutofillNodeSnapshot(htmlAutocomplete = "one-time-code"),
                    AutofillNodeSnapshot(autofillHints = listOf("passkey")),
                ),
            ),
        )
        val parsed = SnapshotStructureParser.parse(roots)
        assertEquals("signin.example.com", parsed.context.webDomain)
        assertEquals("https", parsed.context.webScheme)
        assertEquals("com.android.chrome", parsed.context.packageName)
        assertEquals(
            listOf(
                AutofillFieldRole.USERNAME,
                AutofillFieldRole.PASSWORD,
                AutofillFieldRole.OTP,
                AutofillFieldRole.PASSKEY,
            ),
            parsed.fields.map { it.role },
        )
    }

    @Test
    fun passkeyMetadataAndRepromptGatingControlDatasetPlanningAndResponses() {
        val normalPasskey = LockerAutofillItem(
            id = "pk-1",
            title = "GitHub",
            username = "octocat",
            passkey = LockerPasskeyMeta(
                rpId = "github.com",
                rpName = "GitHub Passkey",
                userName = "octocat@github.com",
                signCount = 7L,
            ),
            reprompt = false,
        )
        val gatedSecret = LockerAutofillItem(
            id = "vault-secret-1",
            title = "Bank Login",
            username = "member@bank.example",
            secret = "ultra-secret-password",
            otpCode = "654321",
            urls = listOf(LockerAutofillUrl("https://github.com/login")),
            reprompt = true,
        )

        val service = CentraidAutofillService().apply {
            credentialSource = object : AutofillCredentialSource {
                override fun lookup(context: ParsedFillContext): CredentialLookupResult =
                    CredentialLookupResult.Ready(listOf(normalPasskey, gatedSecret))
            }
        }

        val ctx = ParsedFillContext(webDomain = "gist.github.com", webScheme = "https")
        val plan = service.planFill(
            ctx,
            listOf(AutofillFieldRole.USERNAME, AutofillFieldRole.PASSWORD, AutofillFieldRole.PASSKEY),
        ) as FillPlan.Datasets

        assertEquals(2, plan.items.size)

        val passkeyPlan = plan.items[0]
        assertEquals("GitHub Passkey", passkeyPlan.title)
        assertEquals("octocat@github.com · github.com · #7", passkeyPlan.subtitle)
        assertFalse(passkeyPlan.requiresReprompt)
        assertEquals("octocat@github.com", passkeyPlan.fieldValues[AutofillFieldRole.PASSKEY])
        assertEquals(7L, passkeyPlan.passkey?.signCount)

        val gatedPlan = plan.items[1]
        assertTrue(gatedPlan.requiresReprompt)
        assertTrue("reprompt-gated dataset must omit secret fields before auth", gatedPlan.fieldValues.isEmpty())

        val app = RuntimeEnvironment.getApplication()
        val userView = EditText(app)
        val passView = EditText(app)
        val extracted = ExtractedStructure(
            context = ctx,
            fields = listOf(
                ExtractedViewField(userView.autofillId!!, AutofillFieldRole.USERNAME, ctx.webDomain, ctx.webScheme),
                ExtractedViewField(passView.autofillId!!, AutofillFieldRole.PASSWORD, ctx.webDomain, ctx.webScheme),
            ),
        )
        assertNotNull(service.buildFillResponse(app, extracted))

        service.credentialSource = object : AutofillCredentialSource {
            override fun lookup(context: ParsedFillContext): CredentialLookupResult = CredentialLookupResult.Locked()
        }
        assertEquals(
            FillPlan.UnlockRequired,
            service.planFill(ctx, listOf(AutofillFieldRole.USERNAME, AutofillFieldRole.PASSWORD)),
        )
        assertNotNull(service.buildFillResponse(app, extracted))

        service.credentialSource = object : AutofillCredentialSource {
            override fun lookup(context: ParsedFillContext): CredentialLookupResult = CredentialLookupResult.Unavailable
        }
        assertNull(service.buildFillResponse(app, extracted))
    }
}
