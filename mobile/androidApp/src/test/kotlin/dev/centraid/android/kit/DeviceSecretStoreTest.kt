package dev.centraid.android.kit

import android.content.Context
import android.security.keystore.KeyProperties
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.security.KeyStoreException
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class DeviceSecretStoreTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val keys = mutableMapOf<String, SecretKey>()
    private val dead = mutableSetOf<String>()
    private var noNewKeys = false
    private val pointer = File(context.noBackupFilesDir, "secure-store-generation")

    private fun store(publish: (File, File) -> Boolean = File::renameTo) = DeviceSecretStore(
        preferences = { context.getSharedPreferences(it, Context.MODE_PRIVATE) },
        key = { alias, algorithm ->
            if (alias in dead || (noNewKeys && alias !in keys)) throw KeyStoreException("Invalid key blob")
            keys.getOrPut(alias) {
                val hmac = algorithm == KeyProperties.KEY_ALGORITHM_HMAC_SHA256
                KeyGenerator.getInstance(if (hmac) SealedEntries.HMAC else "AES").generateKey()
            }
        },
        generations = SecretGenerations(pointer, publish),
        mutations = DeviceSecretMutations(),
    )

    private fun held(file: String) = context.getSharedPreferences(file, Context.MODE_PRIVATE).all.toMap()

    private fun killKeys() {
        dead += keys.keys
    }

    @Test
    fun aReadableStoreIsNotSetAside() {
        assertTrue(store().write("root", "kept"))
        assertTrue(store().setAside())
        assertFalse(pointer.exists())
        assertEquals("kept", store().read("root"))
    }

    @Test
    fun anUnreadableStoreIsSetAsideWithoutDeletingAnythingAndAgainLater() {
        assertTrue(store().write("root", "first"))
        val original = held("centraid-secure-store")
        killKeys()
        assertThrows(KeyStoreException::class.java) { store().list("") }

        assertTrue(store().setAside())
        assertEquals(emptyList<Pair<String, String>>(), store().list(""))
        assertTrue(store().write("root", "second"))
        val replaced = held("centraid-secure-store.1")
        assertEquals("second", store().read("root"))
        assertEquals(original, held("centraid-secure-store"))

        killKeys()
        assertTrue(store().setAside())
        assertEquals(emptyList<Pair<String, String>>(), store().list(""))
        assertTrue(store().write("root", "third"))
        assertEquals(original, held("centraid-secure-store"))
        assertEquals(replaced, held("centraid-secure-store.1"))
        assertEquals(6, keys.size)
    }

    @Test
    fun aPhoneThatMakesNoNewKeysKeepsTheOldStoreForAfterARestart() {
        assertTrue(store().write("root", "first"))
        killKeys()
        noNewKeys = true
        assertFalse(store().setAside())
        assertFalse(pointer.exists())

        dead.clear()
        noNewKeys = false
        assertEquals("first", store().read("root"))
    }

    @Test
    fun aSetAsideCutShortLeavesTheOldStoreActive() {
        assertTrue(store().write("root", "first"))
        killKeys()
        assertFalse(store(publish = { _, _ -> false }).setAside())
        assertFalse(pointer.exists())
        assertThrows(KeyStoreException::class.java) { store().list("") }

        dead.clear()
        assertEquals("first", store().read("root"))
    }

    @Test
    fun theNewStoreStaysOutOfBackupAndDeviceTransfer() {
        assertTrue(store().write("root", "first"))
        killKeys()
        assertTrue(store().setAside())
        assertTrue(store().write("root", "second"))
        assertTrue(File(context.dataDir, "shared_prefs/centraid-secure-store.1.xml").isFile)
        assertEquals(context.noBackupFilesDir, pointer.parentFile)
        val res = File("src/main/res/xml")
        for (rules in listOf("data_extraction_rules.xml", "full_backup_content.xml")) {
            val xml = File(res, rules).readText()
            assertTrue(xml.contains("<exclude domain=\"sharedpref\""))
            assertFalse(xml.contains("<include"))
        }
    }
}
