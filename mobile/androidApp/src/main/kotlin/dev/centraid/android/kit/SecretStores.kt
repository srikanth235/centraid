package dev.centraid.android.kit

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import centraid.core.v1.SecretAnswer
import centraid.core.v1.SecretBatch
import centraid.core.v1.SecretBatched
import centraid.core.v1.SecretOp
import centraid.core.v1.SecretStore
import centraid.core.v1.SyncedSecretsStatus
import com.google.android.gms.auth.blockstore.Blockstore
import com.google.android.gms.auth.blockstore.DeleteBytesRequest
import com.google.android.gms.auth.blockstore.RetrieveBytesRequest
import com.google.android.gms.auth.blockstore.StoreBytesData
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.GoogleApiAvailabilityLight
import java.security.KeyStore
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.tasks.await

/**
 * THE SHELL'S TWO SECRET STORES (#1135, lane H2): the performer of the generic
 * `SecretBatch` and `SyncedSecretsProbe` effects. The shell keeps bytes; Rust
 * decides what to keep and where (`crates/screens/src/custody/secrets.rs`).
 *
 * * DEVICE: preferences `centraid-secure-store`, every value AES-GCM sealed to
 *   its name under a Keystore key and every name an HMAC under another, so an
 *   enumeration of the file names nothing. Auto Backup and device transfer
 *   exclude it, which is what `ThisDeviceOnly` buys on iOS. **Listing** needs the
 *   plain names, which the HMAC hides: the store therefore keeps one sealed
 *   index of the names it has written ([INDEX]).
 * * SYNCED: Block Store, end-to-end encrypted where the device supports it.
 *   It holds at most 16 keys per app (the member's seed, the index of vaults on
 *   their own words, and so fourteen such vaults). A refused set answers
 *   `ok: false` and Rust keeps the seed on this phone only. Block Store returns
 *   bytes during the new-phone setup flow and at no other time, so a synced SET
 *   reads back and answers `ok: false` unless the value is there.
 */
internal object SecretStores {
    private const val PREFIX = "centraid.v1."
    private const val FILE_NAME = "centraid-secure-store"
    private const val VALUE_KEY_ALIAS = "centraid.v1.secure-store.values"
    private const val NAME_KEY_ALIAS = "centraid.v1.secure-store.names"
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val INDEX = PREFIX + "\u0000names"
    private val keyLock = Any()
    // Every ShellEffects instance shares the device value/index mutation boundary.
    // Block Store awaits stay outside it; only synchronous local operations enter.
    private val deviceMutations = DeviceSecretMutations()

    /** Run [batch] in order, one answer per op. */
    suspend fun run(context: Context, batch: SecretBatch): SecretBatched =
        SecretBatched(answers = batch.ops.map {
            currentCoroutineContext().ensureActive()
            perform(context, it)
        })

    /**
     * Whether Block Store would carry a key to another device right now.
     * `restores_after_setup` is false on Android, always: it is what the API does
     * (Block Store restores only in the device-setup flow).
     */
    suspend fun probe(context: Context): SyncedSecretsStatus {
        val cloud = storeResult(false) {
            Blockstore.getClient(context).isEndToEndEncryptionAvailable.await()
        }
        return SyncedSecretsStatus(synchronizing = cloud, restores_after_setup = false)
    }

    /** [bytes] as text, or null when they are not valid UTF-8. */
    internal fun strictUtf8(bytes: ByteArray): String? = try {
        Charsets.UTF_8.newDecoder()
            .onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)
            .onUnmappableCharacter(java.nio.charset.CodingErrorAction.REPORT)
            .decode(java.nio.ByteBuffer.wrap(bytes)).toString()
    } catch (error: java.nio.charset.CharacterCodingException) {
        null
    }

    private suspend fun perform(context: Context, op: SecretOp): SecretAnswer {
        val synced = op.store == SecretStore.SECRET_STORE_SYNCED
        // A SET WHOSE BYTES ARE NOT UTF-8 IS REFUSED, NEVER REPLACED: the stores keep text, and a lossy
        // decode would hand the core back a different secret than it stored.
        val value = strictUtf8(op.value_.toByteArray()) ?: return SecretAnswer(ok = false)
        return when (op.op) {
            SecretOp.Op.OP_GET -> secretReadAnswer {
                if (synced) syncedGet(context, op.key) else deviceRead(context, op.key)
            }
            SecretOp.Op.OP_SET -> SecretAnswer(ok = storeResult(false) {
                when {
                    value.isEmpty() -> if (synced) syncedDelete(context, op.key) else deviceDelete(context, op.key)
                    synced -> syncedSet(context, op.key, value) && syncedGet(context, op.key) == value
                    else -> deviceSet(context, op.key, value)
                }
            })
            SecretOp.Op.OP_DELETE -> SecretAnswer(ok = storeResult(false) {
                if (synced) syncedDelete(context, op.key) else deviceDelete(context, op.key)
            })
            SecretOp.Op.OP_LIST -> secretListAnswer {
                if (synced) syncedList(context, op.key) else deviceList(context, op.key)
            }
            else -> SecretAnswer()
        }
    }

    // ---- device -----------------------------------------------------------------

    /**
     * ONE DEVICE-STORE VALUE, for the shell's own keys and the generic `Keychain` effect: the same
     * file, the same names, the same sealing as `SecretBatch`'s device store. An empty value deletes.
     */
    fun read(context: Context, key: String): String? = deviceGet(context, key)

    /** Unlike [read], this preserves a storage/decryption failure for effect callers. */
    fun readForEffect(context: Context, key: String): SecretRead = try {
        SecretRead(value = deviceRead(context, key))
    } catch (_: Exception) {
        SecretRead(failed = true)
    }

    fun write(context: Context, key: String, value: String): Boolean =
        if (value.isEmpty()) deviceDelete(context, key) else deviceSet(context, key, value)


    private fun preferences(context: Context) = context.getSharedPreferences(FILE_NAME, Context.MODE_PRIVATE)

    private fun deviceGet(context: Context, key: String): String? = try {
        deviceRead(context, key)
    } catch (error: Exception) {
        null
    }

    private fun deviceRead(context: Context, key: String): String? = deviceMutations.exclusive {
        val name = PREFIX + key
        preferences(context).getString(nameOf(name), null)?.let { open(name, it) }
    }

    private fun deviceSet(context: Context, key: String, value: String): Boolean = try {
        val name = PREFIX + key
        val sealedValue = seal(name, value)
        deviceMutations.change(
            key = key,
            present = true,
            readNames = { indexNames(context) },
            commit = { names ->
                preferences(context).edit()
                    .putString(nameOf(name), sealedValue)
                    .putString(nameOf(INDEX), seal(INDEX, names.sorted().joinToString("\n")))
                    .commit()
            },
        )
    } catch (error: Exception) {
        false
    }

    private fun deviceDelete(context: Context, key: String): Boolean = try {
        val name = PREFIX + key
        deviceMutations.change(
            key = key,
            present = false,
            readNames = { indexNames(context) },
            commit = { names ->
                preferences(context).edit()
                    .remove(nameOf(name))
                    .putString(nameOf(INDEX), seal(INDEX, names.sorted().joinToString("\n")))
                    .commit()
            },
        )
    } catch (error: Exception) {
        false
    }

    private fun deviceList(context: Context, prefix: String): List<Pair<String, String>> = deviceMutations.exclusive {
        indexNames(context).filter { it.startsWith(prefix) }.map { key ->
            key to checkNotNull(deviceRead(context, key))
        }
    }

    private fun indexNames(context: Context): Set<String> =
        preferences(context).getString(nameOf(INDEX), null)?.let { open(INDEX, it) }
            ?.split('\n')?.filter { it.isNotEmpty() }?.toSet().orEmpty()

    /** Every value AES-GCM sealed to its name, every name an HMAC: both keys in the Keystore. */
    private val sealing = SealedEntries(
        valueKey = { keystoreKey(VALUE_KEY_ALIAS, KeyProperties.KEY_ALGORITHM_AES) },
        nameKey = { keystoreKey(NAME_KEY_ALIAS, KeyProperties.KEY_ALGORITHM_HMAC_SHA256) },
    )

    private fun nameOf(logicalName: String): String = sealing.nameOf(logicalName)

    private fun seal(logicalName: String, value: String): String = sealing.seal(logicalName, value)

    /** THROWS on a value that does not open: a null would read as "no credential". */
    private fun open(logicalName: String, sealed: String): String = sealing.open(logicalName, sealed)

    /** The Keystore key under [alias], generated on first use, under a lock so two first reads cannot each generate one. */
    private fun keystoreKey(alias: String, algorithm: String): SecretKey = synchronized(keyLock) {
        val keystore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        (keystore.getKey(alias, null) as SecretKey?) ?: KeyGenerator.getInstance(algorithm, ANDROID_KEYSTORE)
            .apply { init(spec(alias, algorithm)) }
            .generateKey()
    }

    private fun spec(alias: String, algorithm: String): KeyGenParameterSpec =
        if (algorithm == KeyProperties.KEY_ALGORITHM_AES) {
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        } else {
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN).build()
        }

    // ---- synchronised (Block Store) ------------------------------------------------

    private suspend fun syncedSet(context: Context, key: String, value: String): Boolean {
        val bytes = value.encodeToByteArray()
        val stored = Blockstore.getClient(context).storeBytes(
            StoreBytesData.Builder()
                .setBytes(bytes)
                .setKey(key)
                .setShouldBackupToCloud(true)
                .build(),
        ).await()
        return stored == bytes.size
    }

    private suspend fun syncedGet(context: Context, key: String): String? =
        Blockstore.getClient(context).retrieveBytes(
            RetrieveBytesRequest.Builder().setKeys(listOf(key)).build(),
        ).await().blockstoreDataMap[key]?.bytes?.decodeToString(throwOnInvalidSequence = true)

    private suspend fun syncedDelete(context: Context, key: String): Boolean =
        Blockstore.getClient(context).deleteBytes(
            DeleteBytesRequest.Builder().setKeys(listOf(key)).build(),
        ).await()

    private suspend fun syncedList(context: Context, prefix: String): List<Pair<String, String>> {
        // Phones shipped without Play services have only the device store. A failed read on
        // a phone with a provider must still reach Rust as a refusal.
        if (GoogleApiAvailabilityLight.getInstance().isGooglePlayServicesAvailable(context) ==
            ConnectionResult.SERVICE_MISSING
        ) return emptyList()
        return Blockstore.getClient(context).retrieveBytes(
            RetrieveBytesRequest.Builder().setRetrieveAll(true).build(),
        ).await().blockstoreDataMap
            .filterKeys { it.startsWith(prefix) }
            .map { (key, data) -> key to data.bytes.decodeToString(throwOnInvalidSequence = true) }
    }
}

internal data class SecretRead(val value: String? = null, val failed: Boolean = false)
