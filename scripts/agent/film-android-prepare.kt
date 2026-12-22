package com.ardia.android.film

import android.util.Log
import androidx.test.platform.app.InstrumentationRegistry
import com.ardia.android.ArdiaRustApp
import com.ardia.android.Launch
import com.ardia.mobile.SettingKey
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Test

class PrepareApp {
    @Test
    fun turnOnSettings() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val app = instrumentation.targetContext.applicationContext as ArdiaRustApp
        val launch = runBlocking { app.launch.first { it !is Launch.Opening } }
        val store = checkNotNull(launch as? Launch.Ready) { "Ardia didn't open: $launch" }.browser.store
        val skipsUnknown = InstrumentationRegistry.getArguments().getString("skipsUnknown") == "true"
        for (name in InstrumentationRegistry.getArguments().getString("settings").orEmpty().split(',')) {
            val key = SettingKey.entries.firstOrNull { it.name == name }
            if (key == null && skipsUnknown) {
                Log.w("FilmAndroid", "no setting $name")
                continue
            }
            requireNotNull(key) { "no setting $name" }
            instrumentation.runOnMainSync { store.setFlag(key, true) }
            assertTrue(name, store.flag(key))
        }
        Thread.sleep(500)
    }
}
