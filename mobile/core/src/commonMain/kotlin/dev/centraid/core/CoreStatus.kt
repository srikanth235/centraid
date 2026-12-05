package dev.centraid.core

public enum class CoreStatus(public val code: Int) {
    OK(0),
    BAD_ARGUMENT(-1),
    MALFORMED(-2),
    CLOSED(-3),
    PANICKED(-4),
    TIMEOUT(-5),
    VAULT_DAMAGED(-6),
    ;

    public companion object {
        /**
         * A code the header does not define is [UNKNOWN_STATUS]-shaped: it is
         * returned as `null` and the binding turns it into
         * [CoreFailure.UnknownStatus] naming the number, rather than mapping it
         * onto the nearest known code. A core one version ahead of a shell that
         * invented a sixth code must not have it read as `CLOSED`.
         */
        public fun of(code: Int): CoreStatus? = entries.firstOrNull { it.code == code }

        public const val UNKNOWN_STATUS: String = "an ABI status this build does not define"
    }
}
