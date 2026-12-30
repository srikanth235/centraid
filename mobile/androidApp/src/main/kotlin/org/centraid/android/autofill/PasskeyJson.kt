package org.centraid.android.autofill

import android.util.Base64
import centraid.core.v1.LockerPasskeyClient
import centraid.core.v1.LockerPasskeyNewAsk
import centraid.core.v1.LockerPasskeyUseAsk
import centraid.core.v1.ShellPasskeyMade
import centraid.core.v1.ShellPasskeySigned
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.json.JSONArray
import org.json.JSONObject

/** A passkey as the web writes it (WebAuthn's JSON), read into what the core asks for and written back. */
internal object PasskeyJson {
    fun site(request: String, creating: Boolean): String = JSONObject(request).let {
        if (creating) it.optJSONObject("rp")?.optString("id").orEmpty() else it.optString("rpId")
    }

    fun challenge(request: String): ByteString = bytes(JSONObject(request).getString("challenge"))

    fun new(request: String, client: LockerPasskeyClient): LockerPasskeyNewAsk {
        val asked = JSONObject(request)
        val site = asked.getJSONObject("rp")
        val user = asked.getJSONObject("user")
        return LockerPasskeyNewAsk(
            client = client,
            site = site.optString("id"),
            site_name = site.optString("name"),
            user_handle = bytes(user.getString("id")),
            user_name = user.optString("name"),
            display_name = user.optString("displayName"),
            algorithms = asked.optJSONArray("pubKeyCredParams").each { it.optInt("alg") },
            exclude = asked.optJSONArray("excludeCredentials").each { bytes(it.getString("id")) },
        )
    }

    fun use(request: String, client: LockerPasskeyClient, passwordToo: Boolean): LockerPasskeyUseAsk {
        val asked = JSONObject(request)
        return LockerPasskeyUseAsk(
            client = client,
            site = asked.optString("rpId"),
            allow = asked.optJSONArray("allowCredentials").each { bytes(it.getString("id")) },
            password_too = passwordToo,
        )
    }

    fun made(passkey: ShellPasskeyMade): String = credential(passkey.credential_id) {
        put("clientDataJSON", text(clientData(passkey.client_data_json)))
        put("attestationObject", text(passkey.attestation_object))
        put("authenticatorData", text(passkey.authenticator_data))
        put("publicKey", text(passkey.public_key))
        put("publicKeyAlgorithm", passkey.algorithm)
        put("transports", JSONArray(listOf("internal", "hybrid")))
    }

    fun signed(passkey: ShellPasskeySigned): String = credential(passkey.credential_id) {
        put("clientDataJSON", text(clientData(passkey.client_data_json)))
        put("authenticatorData", text(passkey.authenticator_data))
        put("signature", text(passkey.signature))
        put("userHandle", text(passkey.user_handle))
    }

    private fun credential(id: ByteString, response: JSONObject.() -> Unit): String = JSONObject()
        .put("id", text(id))
        .put("rawId", text(id))
        .put("type", "public-key")
        .put("authenticatorAttachment", "platform")
        .put("clientExtensionResults", JSONObject())
        .put("response", JSONObject().apply(response))
        .toString()

    /** A browser that gave the hash wrote the client data itself and puts its own here. */
    private fun clientData(written: ByteString): ByteString =
        if (written.size > 0) written else "{}".toByteArray().toByteString()

    private const val WEB = Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP

    private fun text(bytes: ByteString): String = Base64.encodeToString(bytes.toByteArray(), WEB)

    private fun bytes(text: String): ByteString = Base64.decode(text, WEB).toByteString()

    private fun <T> JSONArray?.each(read: (JSONObject) -> T): List<T> =
        if (this == null) emptyList() else (0 until length()).map { read(getJSONObject(it)) }
}
