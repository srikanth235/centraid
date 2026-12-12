package dev.centraid.android.session

import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UiTestShelfTest {
    @Test
    fun aRunWritesToItsOwnCopyAndLeavesTheVaultAlone() {
        val files = Files.createTempDirectory("files").toFile()
        val cache = Files.createTempDirectory("cache").toFile()
        val vault = files.resolve("centraid-vault-a").apply { mkdirs() }
        vault.resolve("vault.db").writeText("member")
        files.resolve("glance.json").writeText("{}")

        val shelf = UiTestShelf.of(files, cache, "run1")!!
        assertEquals("member", shelf.resolve("centraid-vault-a/vault.db").readText())
        assertFalse(shelf.resolve("glance.json").exists())

        shelf.resolve("centraid-vault-a/vault.db").writeText("test row")
        assertEquals(shelf, UiTestShelf.of(files, cache, "run1"))
        assertEquals("test row", shelf.resolve("centraid-vault-a/vault.db").readText())
        assertEquals("member", vault.resolve("vault.db").readText())

        val next = UiTestShelf.of(files, cache, "run2")!!
        assertFalse(shelf.exists())
        assertTrue(next.resolve("centraid-vault-a/vault.db").isFile)
        assertNull(UiTestShelf.of(files, cache, "../x"))
    }
}
