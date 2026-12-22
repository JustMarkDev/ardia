package com.ardia.logins

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginsManifestTest {
    @Test
    fun theLibraryAsksForThePermissionTheDeviceCheckNeeds() {
        val manifest = File("src/main/AndroidManifest.xml")
        assertTrue(manifest.readText().contains("android.permission.USE_BIOMETRIC"))
    }
}
