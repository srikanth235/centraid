package org.centraid.android.screens

import centraid.core.v1.BackupHomeRoute
import centraid.core.v1.Route
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackupRootTest {
    @Test
    fun onlyTheBackupRootSelectsItsTab() {
        assertTrue(isBackupRoot(Route(backup_home = BackupHomeRoute())))
        assertFalse(isBackupRoot(Route(backup_home = BackupHomeRoute(gateway_id = "gateway"))))
        assertFalse(isBackupRoot(Route(backup_home = BackupHomeRoute(options = true))))
        assertFalse(isBackupRoot(Route(backup_home = BackupHomeRoute(from_settings = true))))
        assertFalse(isBackupRoot(Route()))
    }
}
