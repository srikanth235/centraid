package org.centraid.android.kit

internal class DeviceSecretMutations {
    private val lock = Any()

    // Unwrapped keys by store file, for the life of the process. Read and written only inside [exclusive].
    val unlocked = mutableMapOf<String, StoreKeys>()

    fun change(
        key: String,
        present: Boolean,
        readNames: () -> Set<String>,
        commit: (Set<String>) -> Boolean,
    ): Boolean = exclusive {
        val names = readNames().toMutableSet()
        if (present) names += key else names -= key
        commit(names)
    }

    // Reentrant for listing's reads; this coordinator never calls a suspending provider.
    fun <T> exclusive(operation: () -> T): T = synchronized(lock) { operation() }
}
