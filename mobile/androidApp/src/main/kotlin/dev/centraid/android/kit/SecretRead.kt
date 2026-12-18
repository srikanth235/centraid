package dev.centraid.android.kit

import centraid.core.v1.SecretAnswer
import centraid.core.v1.SecretEntry
import okio.ByteString.Companion.encodeUtf8

internal inline fun secretReadAnswer(read: () -> String?): SecretAnswer =
    effectAttempt {
        val value = read()
        require(value == null || value.isNotEmpty())
        SecretAnswer(ok = true, found = value != null, value_ = value.orEmpty().encodeUtf8())
    }.getOrElse { SecretAnswer(ok = false) }

internal inline fun secretListAnswer(read: () -> List<Pair<String, String>>): SecretAnswer =
    effectAttempt {
        val entries = read().map { (key, value) ->
            require(key.isNotBlank() && value.isNotEmpty())
            SecretEntry(key = key, value_ = value.encodeUtf8())
        }
        SecretAnswer(ok = true, entries = entries)
    }.getOrElse { SecretAnswer(ok = false) }
