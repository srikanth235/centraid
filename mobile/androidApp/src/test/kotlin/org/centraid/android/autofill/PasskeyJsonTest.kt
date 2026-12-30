package org.centraid.android.autofill

import centraid.core.v1.LockerFillRequest
import centraid.core.v1.LockerPasskeyClient
import centraid.core.v1.LockerSaveAsk
import centraid.core.v1.ShellPasskeyMade
import centraid.core.v1.ShellPasskeySigned
import okio.ByteString.Companion.encodeUtf8
import okio.ByteString.Companion.toByteString
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class PasskeyJsonTest {
    private val client = LockerPasskeyClient(origin = "https://rail.example")

    @Test
    fun aSiteAskingForANewPasskeyIsReadWhole() {
        val request = """{"rp":{"id":"rail.example","name":"Harbour Rail"},
            "user":{"id":"dXNlci0x","name":"alex@example.com","displayName":"Alex"},"challenge":"-_8A",
            "pubKeyCredParams":[{"type":"public-key","alg":-7},{"type":"public-key","alg":-257}],
            "excludeCredentials":[{"type":"public-key","id":"AQID"}]}"""
        val asked = PasskeyJson.new(request, client)
        assertEquals("rail.example", asked.site)
        assertEquals("Harbour Rail", asked.site_name)
        assertEquals("user-1".encodeUtf8(), asked.user_handle)
        assertEquals("alex@example.com" to "Alex", asked.user_name to asked.display_name)
        assertEquals(listOf(-7, -257), asked.algorithms)
        assertEquals(listOf(byteArrayOf(1, 2, 3).toByteString()), asked.exclude)
        assertEquals(byteArrayOf(-5, -1, 0).toByteString(), PasskeyJson.challenge(request))
        assertEquals("rail.example", PasskeyJson.site(request, creating = true))
    }

    @Test
    fun aSiteThatNamesNoPasskeyTakesAny() {
        val asked = PasskeyJson.use("""{"rpId":"rail.example","challenge":"AQID"}""", client, passwordToo = true)
        assertEquals("rail.example" to true, asked.site to asked.password_too)
        assertEquals(emptyList<Any>(), asked.allow)
        val one = """{"rpId":"rail.example","allowCredentials":[{"type":"public-key","id":"AQID"}]}"""
        assertEquals(listOf(byteArrayOf(1, 2, 3).toByteString()), PasskeyJson.use(one, client, false).allow)
    }

    @Test
    fun anAnswerIsWrittenAsTheWebWritesIt() {
        val id = byteArrayOf(-5, -1, 0).toByteString()
        val made = JSONObject(PasskeyJson.made(ShellPasskeyMade(credential_id = id, algorithm = -7, public_key = id)))
        assertEquals("-_8A", made.getString("id"))
        assertEquals("-_8A", made.getString("rawId"))
        assertEquals("public-key", made.getString("type"))
        assertEquals("-_8A", made.getJSONObject("response").getString("publicKey"))
        assertEquals(-7, made.getJSONObject("response").getInt("publicKeyAlgorithm"))
        val signed = JSONObject(
            PasskeyJson.signed(ShellPasskeySigned(credential_id = id, signature = id, client_data_json = "{\"a\":1}".encodeUtf8())),
        )
        assertEquals("-_8A", signed.getJSONObject("response").getString("signature"))
        assertEquals("eyJhIjoxfQ", signed.getJSONObject("response").getString("clientDataJSON"))
    }

    @Test
    fun aLoginToKeepIsHandedOverOnceAndOnlyTheLastOne() {
        val first = LockerFillRequest(save = LockerSaveAsk(password = "one"))
        val second = LockerFillRequest(save = LockerSaveAsk(password = "two"))
        val old = LoginToKeep.hold(first)
        val number = LoginToKeep.hold(second)
        assertNull(LoginToKeep.take(old))
        assertSame(second, LoginToKeep.take(number))
        assertNull(LoginToKeep.take(number))
    }
}
