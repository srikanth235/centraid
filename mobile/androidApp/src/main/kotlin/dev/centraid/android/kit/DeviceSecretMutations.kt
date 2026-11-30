package dev.centraid.android.kit

internal class DeviceSecretMutations {
    private val lock = Any()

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

    // Reentrant for listing/adoption's reads; this coordinator never calls a suspending provider.
    fun <T> exclusive(operation: () -> T): T = synchronized(lock) { operation() }
}
