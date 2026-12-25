package org.centraid.android.kit

import android.content.SharedPreferences
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlin.io.encoding.Base64

/**
 * THE DEVICE SECRET STORE: preferences whose values are AES-GCM sealed to their names and whose
 * names are HMACs, with one sealed index of the plain names for listing. Both keys are derived from
 * one data key that the file holds wrapped by a Keystore key, unwrapped once per process.
 *
 * A store that can no longer be read is set aside, never deleted: the next generation has its own
 * file and its own Keystore key.
 */
internal class DeviceSecretStore(
    private val preferences: (String) -> SharedPreferences,
    private val wrapping: WrappingKeys,
    private val generations: SecretGenerations,
    private val mutations: DeviceSecretMutations,
) {
    fun read(key: String): String? = mutations.exclusive { open(generations.active()).read(key) }

    fun write(key: String, value: String): Boolean {
        require(key.isNotBlank() && '\n' !in key && PREFIX + key != INDEX)
        return mutations.exclusive {
            val store = open(generations.active())
            if (value.isEmpty() && store.empty()) return@exclusive true
            mutations.change(
                key = key,
                present = value.isNotEmpty(),
                readNames = store::names,
                commit = { names -> store.commit(key, value, names) },
            )
        }
    }

    fun list(prefix: String): List<Pair<String, String>> = mutations.exclusive {
        val store = open(generations.active())
        store.names().filter { it.startsWith(prefix) }.map { it to checkNotNull(store.read(it)) }
    }

    fun setAside(): Boolean = mutations.exclusive {
        effectAttempt { list("") }.isSuccess ||
            generations.advance { next -> effectAttempt { open(next).prove() }.isSuccess }
    }

    private fun open(generation: SecretGeneration) = Store(generation)

    private inner class Store(private val generation: SecretGeneration) {
        private val prefs = preferences(generation.file)
        private val sealing = SealedEntries(valueKey = { keys().values }, nameKey = { keys().names })

        fun empty(): Boolean = prefs.all.isEmpty()

        fun prove() {
            names()
            sealing.seal(INDEX, "")
        }

        fun read(key: String): String? {
            val name = PREFIX + key
            require(name != INDEX)
            if (empty()) return null
            val sealed = prefs.getString(sealing.nameOf(name), null)
            if (sealed == null) {
                check(key !in names())
                return null
            }
            return sealing.open(name, sealed)
        }

        fun names(): Set<String> {
            if (empty()) return emptySet()
            val stored = prefs.getString(sealing.nameOf(INDEX), null)
            if (stored == null) {
                check(prefs.all.keys == setOf(DATA_KEY))
                return emptySet()
            }
            val names = sealing.open(INDEX, stored).split('\n').filter { it.isNotEmpty() }.toSet()
            check(names.size + 2 == prefs.all.size)
            return names
        }

        fun commit(key: String, value: String, names: Set<String>): Boolean {
            val name = PREFIX + key
            val edit = prefs.edit()
            if (value.isEmpty()) {
                edit.remove(sealing.nameOf(name))
            } else {
                edit.putString(sealing.nameOf(name), sealing.seal(name, value))
            }
            return edit.putString(sealing.nameOf(INDEX), sealing.seal(INDEX, names.sorted().joinToString("\n"))).commit()
        }

        private fun keys(): StoreKeys = mutations.unlocked[generation.file]
            ?: unlock().also { mutations.unlocked[generation.file] = it }

        private fun unlock(): StoreKeys {
            // Only an empty file may get a new Keystore key: it replaces whatever the alias held.
            if (empty()) create()
            val wrapped = checkNotNull(prefs.getString(DATA_KEY, null))
            val dataKey = wrapping.unwrap(generation.alias, wrapped)
            return StoreKeys.derive(dataKey).also { dataKey.fill(0) }
        }

        private fun create() {
            val dataKey = ByteArray(DATA_KEY_BYTES).also(SecureRandom()::nextBytes)
            val wrapped = wrapping.create(generation.alias, dataKey)
            dataKey.fill(0)
            check(prefs.edit().putString(DATA_KEY, wrapped).commit())
        }
    }

    private companion object {
        const val PREFIX = "centraid.v1."
        const val INDEX = PREFIX + "\u0000names"

        // An HMAC name is base64url, so it cannot collide with this one.
        const val DATA_KEY = PREFIX + "data-key"
        const val DATA_KEY_BYTES = 32
    }
}

/** The two subkeys of one store's data key, each an HKDF-Expand block of one label. */
internal class StoreKeys(val names: SecretKey, val values: SecretKey) {
    companion object {
        fun derive(dataKey: ByteArray): StoreKeys {
            require(dataKey.size == 32)
            val mac = Mac.getInstance(SealedEntries.HMAC)
            mac.init(SecretKeySpec(dataKey, SealedEntries.HMAC))
            fun expand(label: String) = mac.doFinal(label.encodeToByteArray() + 1.toByte())
            return StoreKeys(
                names = SecretKeySpec(expand("centraid.v1.secure-store.names"), SealedEntries.HMAC),
                values = SecretKeySpec(expand("centraid.v1.secure-store.values"), "AES"),
            )
        }
    }
}

/**
 * THE KEYSTORE DOOR. It holds one AES key and never an HMAC key: a keymaster1 chip (LeEco Le 2) served
 * 507 HMACs in a boot, then refused every key until a restart, while 3,000 AES opens cost it nothing.
 * [create] replaces the alias; [unwrap] never creates.
 */
internal class WrappingKeys(
    private val find: (alias: String) -> SecretKey?,
    private val generate: (alias: String) -> SecretKey,
) {
    fun create(alias: String, plain: ByteArray): String {
        val cipher = Cipher.getInstance(SealedEntries.AEAD)
        cipher.init(Cipher.ENCRYPT_MODE, generate(alias))
        val nonce = cipher.iv
        check(nonce.size == SealedEntries.NONCE_BYTES)
        return Base64.encode(nonce + cipher.doFinal(plain))
    }

    fun unwrap(alias: String, wrapped: String): ByteArray {
        val bytes = Base64.decode(wrapped)
        require(bytes.size > SealedEntries.NONCE_BYTES)
        val cipher = Cipher.getInstance(SealedEntries.AEAD)
        cipher.init(
            Cipher.DECRYPT_MODE,
            checkNotNull(find(alias)),
            GCMParameterSpec(SealedEntries.TAG_BITS, bytes, 0, SealedEntries.NONCE_BYTES),
        )
        return cipher.doFinal(bytes, SealedEntries.NONCE_BYTES, bytes.size - SealedEntries.NONCE_BYTES)
    }
}

/** The preferences file and the Keystore alias of one device store. */
internal data class SecretGeneration(val number: Int) {
    private val suffix = if (number == 0) "" else ".$number"
    val file = "centraid-secure-store$suffix"
    val alias = "centraid.v1.secure-store.key$suffix"
}

/** Which generation of the device store is active, recorded in a file of its own. */
internal class SecretGenerations(
    private val pointer: File,
    private val publish: (File, File) -> Boolean = File::renameTo,
) {
    fun active(): SecretGeneration = SecretGeneration(if (pointer.exists()) pointer.readText().toInt() else 0)

    /** Moves to the next generation, only once [usable] has shown that it works. */
    fun advance(usable: (SecretGeneration) -> Boolean): Boolean {
        val staged = File(pointer.path + ".new")
        return try {
            val next = SecretGeneration(active().number + 1)
            if (!usable(next)) return false
            FileOutputStream(staged).use {
                it.write(next.number.toString().encodeToByteArray())
                it.fd.sync()
            }
            publish(staged, pointer)
        } catch (_: IOException) {
            false
        }
    }
}
