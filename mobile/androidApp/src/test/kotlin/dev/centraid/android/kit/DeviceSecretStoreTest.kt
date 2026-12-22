package dev.centraid.android.kit

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.security.GeneralSecurityException
import java.security.KeyStoreException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import kotlin.io.encoding.Base64
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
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
    private var failingFinds = 0
    private var finds = 0
    private var generates = 0
    private val pointer = File(context.noBackupFilesDir, "secure-store-generation")

    private val wrapping = WrappingKeys(
        find = { alias ->
            finds++
            if (alias in dead || failingFinds-- > 0) throw KeyStoreException("Invalid key blob")
            keys[alias]
        },
        generate = { alias ->
            generates++
            if (noNewKeys) throw KeyStoreException("Invalid key blob")
            dead -= alias
            KeyGenerator.getInstance("AES").apply { init(256) }.generateKey().also { keys[alias] = it }
        },
    )

    private fun store(
        process: DeviceSecretMutations = DeviceSecretMutations(),
        publish: (File, File) -> Boolean = File::renameTo,
    ) = DeviceSecretStore(
        preferences = { context.getSharedPreferences(it, Context.MODE_PRIVATE) },
        wrapping = wrapping,
        generations = SecretGenerations(pointer, publish),
        mutations = process,
    )

    private fun prefs(file: String = FIRST) = context.getSharedPreferences(file, Context.MODE_PRIVATE)

    private fun bytes(file: String = FIRST) = File(context.dataDir, "shared_prefs/$file.xml").readBytes()

    private fun entries() = prefs().all.keys - DATA_KEY

    private fun <T> operations(block: () -> T): Int {
        val before = finds + generates
        block()
        return finds + generates - before
    }

    private fun filled(count: Int) {
        val process = DeviceSecretMutations()
        repeat(count) { assertTrue(store(process).write("secret-$it", "value-$it")) }
    }

    private fun assertUnreadable() {
        val file = bytes()
        val aliases = keys.toMap()
        val made = generates
        val process = DeviceSecretMutations()
        assertThrows(Exception::class.java) { store(process).read("secret-0") }
        assertThrows(Exception::class.java) { store(process).list("") }
        assertThrows(Exception::class.java) { store(process).write("secret-0", "replaced") }
        assertThrows(Exception::class.java) { store(process).write("secret-0", "") }
        assertTrue(file.contentEquals(bytes()))
        assertEquals(aliases, keys)
        assertEquals(made, generates)
    }

    @Test
    fun loadingSevenSecretsUsesTheKeystoreOnce() = loadingUsesTheKeystoreOnce(7)

    @Test
    fun loadingSixtySecretsUsesTheKeystoreOnce() = loadingUsesTheKeystoreOnce(60)

    private fun loadingUsesTheKeystoreOnce(count: Int) {
        filled(count)
        val process = DeviceSecretMutations()
        assertEquals(1, operations { assertEquals(count, store(process).list("").size) })
        assertEquals(
            0,
            operations {
                repeat(count) { assertEquals("value-$it", store(process).read("secret-$it")) }
                assertNull(store(process).read("absent"))
                assertTrue(store(process).write("secret-0", "changed"))
                assertTrue(store(process).write("secret-1", ""))
                assertEquals(count - 1, store(process).list("secret-").size)
                assertTrue(store(process).setAside())
            },
        )
        assertEquals(1, operations { assertEquals("changed", store().read("secret-0")) })
    }

    @Test
    fun manyThreadsReadingFirstUseTheKeystoreOnce() {
        filled(7)
        val process = DeviceSecretMutations()
        val pool = Executors.newFixedThreadPool(8)
        val start = CountDownLatch(1)
        try {
            val used = operations {
                val reads = (0 until 8).map { thread ->
                    pool.submit<String?> {
                        start.await()
                        store(process).read("secret-${thread % 7}")
                    }
                }
                start.countDown()
                reads.forEachIndexed { thread, read -> assertEquals("value-${thread % 7}", read.get(30, TimeUnit.SECONDS)) }
            }
            assertEquals(1, used)
        } finally {
            pool.shutdownNow()
        }
    }

    @Test
    fun aFailedUnwrapIsAskedAgainAndTheSuccessIsKept() {
        filled(1)
        val process = DeviceSecretMutations()
        failingFinds = 1
        assertEquals(1, operations { assertThrows(KeyStoreException::class.java) { store(process).read("secret-0") } })
        assertEquals(1, operations { assertEquals("value-0", store(process).read("secret-0")) })
        assertEquals(0, operations { assertEquals("value-0", store(process).read("secret-0")) })
    }

    @Test
    fun anEmptyStoreIsReadAndDeletedFromWithoutTheKeystore() {
        val process = DeviceSecretMutations()
        assertEquals(
            0,
            operations {
                assertNull(store(process).read("secret-0"))
                assertEquals(emptyList<Pair<String, String>>(), store(process).list(""))
                assertTrue(store(process).write("secret-0", ""))
                assertTrue(store(process).setAside())
            },
        )
        assertTrue(prefs().all.isEmpty())
    }

    @Test
    fun theFirstWriteMakesOneKeyAndProvesIt() {
        val process = DeviceSecretMutations()
        assertEquals(2, operations { assertTrue(store(process).write("secret-0", "value-0")) })
        assertEquals(1, generates)
        assertEquals(1, finds)
        assertEquals(0, operations { assertTrue(store(process).write("secret-1", "value-1")) })
    }

    @Test
    fun aKeyLeftWithoutAFileIsReplaced() {
        keys[SecretGeneration(0).alias] = KeyGenerator.getInstance("AES").generateKey()
        val left = keys.getValue(SecretGeneration(0).alias)
        assertTrue(store().write("secret-0", "value-0"))
        assertNotEquals(left, keys.getValue(SecretGeneration(0).alias))
        assertEquals("value-0", store().read("secret-0"))
    }

    @Test
    fun aCreationCutShortAfterTheCommitIsACompleteEmptyStore() {
        failingFinds = 1
        assertThrows(KeyStoreException::class.java) { store().write("secret-0", "value-0") }
        assertEquals(setOf(DATA_KEY), prefs().all.keys)
        assertEquals(emptyList<Pair<String, String>>(), store().list(""))
        assertNull(store().read("secret-0"))
        assertTrue(store().write("secret-0", "value-0"))
        assertEquals("value-0", store().read("secret-0"))
        assertEquals(1, generates)
    }

    @Test
    fun entriesWithoutADataKeyAreUnreadable() {
        filled(2)
        assertTrue(prefs().edit().remove(DATA_KEY).commit())
        assertUnreadable()
    }

    @Test
    fun aStoreSealedByTwoKeystoreKeysIsUnreadableAndKept() {
        val values = KeyGenerator.getInstance("AES").generateKey()
        val names = KeyGenerator.getInstance(SealedEntries.HMAC).generateKey()
        keys["centraid.v1.secure-store.values"] = values
        keys["centraid.v1.secure-store.names"] = names
        val old = SealedEntries(valueKey = { values }, nameKey = { names })
        assertTrue(
            prefs().edit()
                .putString(old.nameOf("centraid.v1.secret-0"), old.seal("centraid.v1.secret-0", "value-0"))
                .putString(old.nameOf("centraid.v1.\u0000names"), old.seal("centraid.v1.\u0000names", "secret-0"))
                .commit(),
        )
        assertUnreadable()
    }

    @Test
    fun aMissingAliasIsUnreadable() {
        filled(2)
        keys.clear()
        assertUnreadable()
    }

    @Test
    fun aWrongAliasKeyIsUnreadable() {
        filled(2)
        keys[SecretGeneration(0).alias] = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
        assertUnreadable()
    }

    @Test
    fun aTamperedDataKeyIsUnreadable() {
        filled(2)
        assertTrue(prefs().edit().putString(DATA_KEY, tampered(prefs().getString(DATA_KEY, null)!!)).commit())
        assertUnreadable()
    }

    @Test
    fun aTamperedValueThrows() {
        filled(1)
        val name = entries().single(::isValue)
        assertTrue(prefs().edit().putString(name, tampered(prefs().getString(name, null)!!)).commit())
        assertThrows(GeneralSecurityException::class.java) { store().read("secret-0") }
    }

    @Test
    fun aValueMovedToAnotherNameThrows() {
        filled(1)
        val first = entries()
        val process = DeviceSecretMutations()
        assertTrue(store(process).write("secret-1", "value-1"))
        val moved = (entries() - first).single()
        val source = first.single(::isValue)
        assertTrue(prefs().edit().putString(moved, prefs().getString(source, null)).commit())
        assertThrows(GeneralSecurityException::class.java) { store().read("secret-1") }
    }

    private fun isValue(name: String): Boolean {
        val process = DeviceSecretMutations()
        store(process).list("")
        val derived = process.unlocked.getValue(FIRST)
        val sealing = SealedEntries(valueKey = { derived.values }, nameKey = { derived.names })
        return name != sealing.nameOf("centraid.v1.\u0000names")
    }

    private fun tampered(sealed: String): String {
        val bytes = Base64.decode(sealed)
        bytes[bytes.size - 1] = (bytes[bytes.size - 1].toInt() xor 1).toByte()
        return Base64.encode(bytes)
    }

    private fun held(file: String) = prefs(file).all.toMap()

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
        assertEquals(3, keys.size)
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

    private companion object {
        const val FIRST = "centraid-secure-store"
        const val DATA_KEY = "centraid.v1.data-key"
    }
}
