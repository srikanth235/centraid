package dev.centraid.android.kit

import android.content.SharedPreferences
import android.security.keystore.KeyProperties
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import javax.crypto.SecretKey

/**
 * THE DEVICE SECRET STORE: preferences whose values are AES-GCM sealed to their names and whose
 * names are HMACs, with one sealed index of the plain names for listing.
 *
 * A store that can no longer be read is set aside, never deleted: the next generation has its own
 * file and its own two keys.
 */
internal class DeviceSecretStore(
    private val preferences: (String) -> SharedPreferences,
    private val key: (alias: String, algorithm: String) -> SecretKey,
    private val generations: SecretGenerations,
    private val mutations: DeviceSecretMutations,
) {
    fun read(key: String): String? = mutations.exclusive { open(generations.active()).read(key) }

    fun write(key: String, value: String): Boolean {
        require(key.isNotBlank() && '\n' !in key && PREFIX + key != INDEX)
        return mutations.exclusive {
            val store = open(generations.active())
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

    private inner class Store(generation: SecretGeneration) {
        private val prefs = preferences(generation.file)
        private val sealing = SealedEntries(
            valueKey = { key(generation.valueAlias, KeyProperties.KEY_ALGORITHM_AES) },
            nameKey = { key(generation.nameAlias, KeyProperties.KEY_ALGORITHM_HMAC_SHA256) },
        )

        fun prove() {
            names()
            sealing.seal(INDEX, "")
        }

        fun read(key: String): String? {
            val name = PREFIX + key
            require(name != INDEX)
            val sealed = prefs.getString(sealing.nameOf(name), null)
            if (sealed == null) {
                check(key !in names())
                return null
            }
            return sealing.open(name, sealed)
        }

        fun names(): Set<String> {
            val stored = prefs.getString(sealing.nameOf(INDEX), null)
            // A lost name key makes the index unreachable even when the sealed values remain.
            if (stored == null) {
                check(prefs.all.isEmpty())
                return emptySet()
            }
            val names = sealing.open(INDEX, stored).split('\n').filter { it.isNotEmpty() }.toSet()
            check(names.size + 1 == prefs.all.size)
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
    }

    private companion object {
        const val PREFIX = "centraid.v1."
        const val INDEX = PREFIX + "\u0000names"
    }
}

/** The preferences file and the two key aliases of one device store. */
internal data class SecretGeneration(val number: Int) {
    private val suffix = if (number == 0) "" else ".$number"
    val file = "centraid-secure-store$suffix"
    val valueAlias = "centraid.v1.secure-store.values$suffix"
    val nameAlias = "centraid.v1.secure-store.names$suffix"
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
