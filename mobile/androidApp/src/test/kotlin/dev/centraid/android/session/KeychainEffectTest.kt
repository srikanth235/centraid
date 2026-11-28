package dev.centraid.android.session

import centraid.core.v1.KeychainOp
import dev.centraid.android.kit.EffectReason
import dev.centraid.android.kit.SecretRead
import okio.ByteString.Companion.encodeUtf8
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class KeychainEffectTest {
    @Test
    fun missingKeyIsDistinctFromReadFailure() {
        val op = KeychainOp(op = KeychainOp.Op.OP_GET, key = "test")
        val missing = performKeychain(op, read = { SecretRead() }, write = { true })
        val failed = performKeychain(op, read = { SecretRead(failed = true) }, write = { true })

        assertTrue(requireNotNull(missing.keychain).found.not())
        assertEquals(EffectReason.UNREADABLE, requireNotNull(failed.failed).reason)
    }

    @Test
    fun failedSecretWritesAreNotReportedAsDone() {
        val set = KeychainOp(op = KeychainOp.Op.OP_SET, key = "test", value_ = "secret".encodeUtf8())
        val delete = KeychainOp(op = KeychainOp.Op.OP_DELETE, key = "test")

        val failedSet = performKeychain(set, read = { SecretRead() }, write = { false })
        val failedDelete = performKeychain(delete, read = { SecretRead() }, write = { false })

        assertTrue(requireNotNull(failedSet.failed).reason.isNotEmpty())
        assertTrue(requireNotNull(failedDelete.failed).reason.isNotEmpty())
        assertEquals(EffectReason.UNWRITABLE, requireNotNull(failedSet.failed).reason)
        assertEquals(EffectReason.UNWRITABLE, requireNotNull(failedDelete.failed).reason)
    }
}
