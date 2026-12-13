package com.ardia.android.browse

import android.content.SharedPreferences
import com.ardia.browser.SitePermission
import com.ardia.phone.SiteCapability
import com.ardia.phone.SiteGrant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SitePermissionsTest {
    private val preferences = MemoryPreferences()
    private val forgotten = ArrayList<Pair<String, Set<SitePermission>>>()
    private var counted = 0
    private var androidHolds = true

    private fun sites() = SitePermissions(
        preferences,
        held = { androidHolds },
        forget = { origin, revoked -> forgotten += origin to revoked },
        counted = { counted += 1 },
        now = { 5_000L },
    )

    @Test
    fun grantsTheExpoAppRememberedAreKeptAfterTheUpgrade() {
        preferences.edit().putString(
            "browsing.sitePermissions",
            """[{"origin":"https://meet.google.com","host":"meet.google.com","permissions":["camera","microphone"],"grantedAt":42}]""",
        ).apply()
        val sites = sites()
        assertEquals("ardia-site-preferences", SitePermissions.PREFERENCES)
        assertEquals(listOf(SiteGrant("https://meet.google.com", "meet.google.com", setOf(SiteCapability.Camera, SiteCapability.Microphone), 42L)), sites.grants.value)
        assertTrue(sites.allows("https://meet.google.com/room", SitePermission.CameraAndMicrophone))
    }

    @Test
    fun aRememberedSiteAsksAgainOnceAndroidNoLongerHoldsThePermission() {
        val sites = sites()
        sites.remember("https://maps.example", "maps.example", SitePermission.Location)
        assertTrue(sites.allows("https://maps.example", SitePermission.Location))
        androidHolds = false
        assertFalse(sites.allows("https://maps.example", SitePermission.Location))
    }

    @Test
    fun rememberingShowsTheSiteInTheListAtOnce() {
        val sites = sites()
        assertTrue(sites.grants.value.isEmpty())
        sites.remember("https://meet.google.com:443/", "meet.google.com", SitePermission.Camera)
        assertEquals(listOf("https://meet.google.com"), sites.grants.value.map { it.origin })
        assertEquals(1, sites.grantsFor("https://meet.google.com/abc").size)
        assertTrue("another port is another site", sites.grantsFor("https://meet.google.com:8443/").isEmpty())
        assertTrue("http is another site", sites.grantsFor("http://meet.google.com/").isEmpty())
    }

    @Test
    fun revokingOnePermissionForgetsOnlyItAndCountsOnce() {
        val sites = sites()
        sites.remember("https://meet.google.com", "meet.google.com", SitePermission.CameraAndMicrophone)
        assertTrue(sites.revoke("https://meet.google.com", SiteCapability.Camera))
        assertEquals(listOf("https://meet.google.com" to setOf(SitePermission.Camera)), forgotten)
        assertEquals(1, counted)
        assertFalse(sites.allows("https://meet.google.com", SitePermission.Camera))
        assertTrue(sites.allows("https://meet.google.com", SitePermission.Microphone))
        assertEquals(setOf(SiteCapability.Microphone), sites.grants.value.single().permissions)
    }

    @Test
    fun revokingEverythingRemovesTheSiteAndSurvivesRelaunch() {
        val sites = sites()
        sites.remember("https://meet.google.com", "meet.google.com", SitePermission.CameraAndMicrophone)
        assertTrue(sites.revoke("https://meet.google.com"))
        assertEquals(setOf(SitePermission.Camera, SitePermission.Microphone), forgotten.single().second)
        assertTrue(sites.grants.value.isEmpty())
        assertTrue(sites().grants.value.isEmpty())
        assertFalse(sites().allows("https://meet.google.com", SitePermission.Camera))
    }

    @Test
    fun revokingWhatWasNeverAllowedDoesNothing() {
        val sites = sites()
        sites.remember("https://meet.google.com", "meet.google.com", SitePermission.Camera)
        assertFalse(sites.revoke("https://meet.google.com", SiteCapability.Location))
        assertFalse(sites.revoke("https://other.example"))
        assertTrue(forgotten.isEmpty())
        assertEquals(0, counted)
    }
}

private class MemoryPreferences : SharedPreferences {
    private val values = HashMap<String, Any?>()

    override fun getAll(): Map<String, *> = HashMap(values)

    override fun getString(key: String, defValue: String?): String? = values[key] as? String ?: defValue

    @Suppress("UNCHECKED_CAST")
    override fun getStringSet(key: String, defValues: Set<String>?): Set<String>? = values[key] as? Set<String> ?: defValues

    override fun getInt(key: String, defValue: Int): Int = values[key] as? Int ?: defValue

    override fun getLong(key: String, defValue: Long): Long = values[key] as? Long ?: defValue

    override fun getFloat(key: String, defValue: Float): Float = values[key] as? Float ?: defValue

    override fun getBoolean(key: String, defValue: Boolean): Boolean = values[key] as? Boolean ?: defValue

    override fun contains(key: String): Boolean = key in values

    override fun edit(): SharedPreferences.Editor = Editor()

    override fun registerOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener) = Unit

    override fun unregisterOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener) = Unit

    private inner class Editor : SharedPreferences.Editor {
        private val changes = HashMap<String, Any?>()
        private var clearing = false

        override fun putString(key: String, value: String?) = apply { changes[key] = value }

        override fun putStringSet(key: String, values: Set<String>?) = apply { changes[key] = values }

        override fun putInt(key: String, value: Int) = apply { changes[key] = value }

        override fun putLong(key: String, value: Long) = apply { changes[key] = value }

        override fun putFloat(key: String, value: Float) = apply { changes[key] = value }

        override fun putBoolean(key: String, value: Boolean) = apply { changes[key] = value }

        override fun remove(key: String) = apply { changes[key] = null }

        override fun clear() = apply { clearing = true }

        override fun commit(): Boolean {
            if (clearing) values.clear()
            for ((key, value) in changes) if (value == null) values.remove(key) else values[key] = value
            return true
        }

        override fun apply() {
            commit()
        }
    }
}
