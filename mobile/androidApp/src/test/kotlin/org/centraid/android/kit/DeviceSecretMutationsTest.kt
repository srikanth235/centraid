package org.centraid.android.kit

import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceSecretMutationsTest {
    @Test
    fun competingSetsAndDeletesNeverLoseASuccessfullyWrittenName() {
        for (firstKind in listOf("set", "delete")) {
            val mutations = DeviceSecretMutations()
            val initial = if (firstKind == "delete") setOf("remove") else emptySet()
            val names = AtomicReference(initial)
            val values = ConcurrentHashMap<String, String>()
            if (firstKind == "delete") values["remove"] = "old public value"
            val reads = AtomicInteger()
            val indexWrites = AtomicInteger()
            val firstRead = CountDownLatch(1)
            val releaseFirst = CountDownLatch(1)
            val secondStarted = CountDownLatch(1)
            val firstOK = AtomicBoolean()
            val secondOK = AtomicBoolean()
            val readNames = {
                val snapshot = names.get()
                if (reads.incrementAndGet() == 1) {
                    firstRead.countDown()
                    check(releaseFirst.await(10, TimeUnit.SECONDS))
                }
                snapshot
            }
            val writeNames = { next: Set<String> ->
                indexWrites.incrementAndGet()
                names.set(next)
                true
            }
            val first = Thread {
                firstOK.set(
                    mutations.change(
                        key = if (firstKind == "delete") "remove" else "first",
                        present = firstKind != "delete",
                        readNames = readNames,
                        commit = { next ->
                            if (firstKind == "delete") values.remove("remove") else values["first"] = "first public value"
                            writeNames(next)
                        },
                    ),
                )
            }
            val second = Thread {
                secondStarted.countDown()
                secondOK.set(
                    mutations.change(
                        key = "second",
                        present = true,
                        readNames = readNames,
                        commit = { next ->
                            values["second"] = "second public value"
                            writeNames(next)
                        },
                    ),
                )
            }
            first.start()
            try {
                assertTrue(firstRead.await(5, TimeUnit.SECONDS))
                second.start()
                assertTrue(secondStarted.await(5, TimeUnit.SECONDS))
                assertEquals(1, reads.get())
            } finally {
                releaseFirst.countDown()
                first.join(5_000)
                second.join(5_000)
            }
            assertFalse(first.isAlive || second.isAlive)
            assertTrue(firstKind, firstOK.get())
            assertTrue(firstKind, secondOK.get())
            assertEquals(firstKind, values.keys.toSet(), names.get())
            assertEquals(2, reads.get())
            assertEquals(2, indexWrites.get())
        }
    }

    @Test
    fun aFailedCommitIsNeverAcknowledgedAsACompleteMutation() {
        val mutations = DeviceSecretMutations()
        var committed = emptySet<String>()
        assertFalse(
            mutations.change(
                key = "public",
                present = true,
                readNames = { committed },
                commit = { false },
            ),
        )
        assertEquals(emptySet<String>(), committed)

        assertTrue(
            mutations.change(
                key = "public",
                present = true,
                readNames = { committed },
                commit = { committed = it; true },
            ),
        )
        assertEquals(setOf("public"), committed)
    }
}
