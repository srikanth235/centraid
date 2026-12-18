package dev.centraid.android.kit

import centraid.core.v1.SecretAnswer
import centraid.core.v1.SecretEntry
import java.util.concurrent.CancellationException
import okio.ByteString.Companion.encodeUtf8

internal inline fun <T> storeResult(onFailure: T, operation: () -> T): T = try {
    operation()
} catch (cancelled: CancellationException) {
    throw cancelled
} catch (_: Exception) {
    onFailure
}

internal inline fun secretReadAnswer(read: () -> String?): SecretAnswer =
    storeResult(SecretAnswer(ok = false)) {
        val value = read()
        SecretAnswer(ok = true, found = value != null, value_ = value.orEmpty().encodeUtf8())
    }

internal inline fun secretListAnswer(read: () -> List<Pair<String, String>>): SecretAnswer =
    storeResult(SecretAnswer(ok = false)) {
        val entries = read().map { (key, value) ->
            require(key.isNotEmpty() && value.isNotEmpty())
            SecretEntry(key = key, value_ = value.encodeUtf8())
        }
        SecretAnswer(ok = true, entries = entries)
    }
