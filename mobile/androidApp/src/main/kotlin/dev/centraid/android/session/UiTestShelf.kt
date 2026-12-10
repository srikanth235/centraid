package dev.centraid.android.session

import java.io.File

/**
 * A UI TEST'S OWN COPY OF THE VAULTS, IN A DEBUG BUILD ONLY.
 *
 * A flow that types into an app must never leave rows in the member's vault. When the launch names
 * a run (`MainActivity.UI_TEST_RUN_EXTRA`), the run's first launch copies the vaults into a scratch
 * shelf, its relaunches reuse that copy, and the copies of earlier runs are removed.
 */
internal object UiTestShelf {
    private const val RUNS = "centraid-ui-test-runs"

    fun of(files: File, cache: File, run: String): File? {
        if (run.isEmpty() || run.contains('/') || run.startsWith(".")) return null
        val runs = File(cache, RUNS)
        val shelf = File(runs, run)
        if (shelf.isDirectory) return shelf
        runs.listFiles()?.forEach { it.deleteRecursively() }
        shelf.mkdirs()
        files.listFiles()
            ?.filter { it.isDirectory && File(it, "vault.db").isFile }
            ?.forEach { it.copyRecursively(File(shelf, it.name), overwrite = true) }
        return shelf
    }
}
