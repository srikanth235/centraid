package dev.centraid.android.kit

import android.content.Context
import android.content.pm.PackageManager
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
import java.io.File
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
 * * DEVICE: [DeviceSecretStore], which Auto Backup and device transfer exclude,
 *   which is what `ThisDeviceOnly` buys on iOS.
 * * SYNCED: Block Store, end-to-end encrypted where the device supports it.
 *   It holds at most 16 keys per app (the member's seed, the index of vaults on
 *   their own words, and so fourteen such vaults). A refused set answers
 *   `ok: false` and Rust keeps the seed on this phone only. Block Store returns
 *   bytes during the new-phone setup flow and at no other time, so a synced SET
 *   reads back and answers `ok: false` unless the value is there.
 */
internal object SecretStores {
    private const val GENERATION_FILE = "secure-store-generation"
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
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
        val cloud = effectAttempt {
            Blockstore.getClient(context).isEndToEndEncryptionAvailable.await()
        }.getOrDefault(false)
        return SyncedSecretsStatus(synchronizing = cloud, restores_after_setup = false)
    }

    internal fun strictUtf8(bytes: ByteArray): String? =
        effectAttempt { bytes.decodeToString(throwOnInvalidSequence = true) }.getOrNull()

    private suspend fun perform(context: Context, op: SecretOp): SecretAnswer {
        val synced = when (op.store) {
            SecretStore.SECRET_STORE_SYNCED -> true
            SecretStore.SECRET_STORE_DEVICE -> false
            else -> return SecretAnswer(ok = false)
        }
        if (op.op == SecretOp.Op.OP_SET_ASIDE) {
            return SecretAnswer(ok = !synced && effectAttempt { device(context).setAside() }.getOrDefault(false))
        }
        if (op.op != SecretOp.Op.OP_LIST && op.key.isBlank()) return SecretAnswer(ok = false)
        return when (op.op) {
            SecretOp.Op.OP_GET -> secretReadAnswer {
                if (synced) syncedGet(context, op.key) else read(context, op.key)
            }
            SecretOp.Op.OP_SET, SecretOp.Op.OP_DELETE -> {
                val value = if (op.op == SecretOp.Op.OP_DELETE) {
                    ""
                } else {
                    strictUtf8(op.value_.toByteArray()) ?: return SecretAnswer(ok = false)
                }
                val written = effectAttempt {
                    when {
                        !synced -> write(context, op.key, value)
                        value.isEmpty() -> syncedDelete(context, op.key)
                        else -> syncedSet(context, op.key, value) && syncedGet(context, op.key) == value
                    }
                }
                SecretAnswer(ok = written.getOrDefault(false))
            }
            SecretOp.Op.OP_LIST -> secretListAnswer {
                if (synced) syncedList(context, op.key) else device(context).list(op.key)
            }
            else -> SecretAnswer(ok = false)
        }
    }

    private fun device(context: Context) = DeviceSecretStore(
        preferences = { context.getSharedPreferences(it, Context.MODE_PRIVATE) },
        key = ::keystoreKey,
        generations = SecretGenerations(File(context.noBackupFilesDir, GENERATION_FILE)),
        mutations = deviceMutations,
    )

    fun read(context: Context, key: String): String? = device(context).read(key)

    fun write(context: Context, key: String, value: String): Boolean = device(context).write(key, value)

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

    private suspend fun syncedDelete(context: Context, key: String): Boolean {
        Blockstore.getClient(context).deleteBytes(
            DeleteBytesRequest.Builder().setKeys(listOf(key)).build(),
        ).await()
        // Block Store returns false on a successful delete of an already absent key.
        return true
    }

    private suspend fun syncedList(context: Context, prefix: String): List<Pair<String, String>> {
        // A phone without either Play package can report SERVICE_INVALID (missing Play Store).
        // Only confirmed absence of Play services permits device-only enrolment.
        val availability = GoogleApiAvailabilityLight.getInstance().isGooglePlayServicesAvailable(context)
        if (availability == ConnectionResult.SERVICE_MISSING || availability == ConnectionResult.SERVICE_INVALID) {
            try {
                context.packageManager.getApplicationInfo("com.google.android.gms", PackageManager.MATCH_UNINSTALLED_PACKAGES)
            } catch (_: PackageManager.NameNotFoundException) {
                return emptyList()
            }
        }
        return Blockstore.getClient(context).retrieveBytes(
            RetrieveBytesRequest.Builder().setRetrieveAll(true).build(),
        ).await().blockstoreDataMap
            .filterKeys { it.startsWith(prefix) }
            .map { (key, data) -> key to data.bytes.decodeToString(throwOnInvalidSequence = true) }
    }
}
