package com.ardia.android.filtering

import android.content.SharedPreferences
import com.ardia.android.core.CoreStore
import com.ardia.blocking.BlockingStore
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue

internal class CoreBlockingStore(
    private val store: CoreStore,
    private val local: SharedPreferences,
) : BlockingStore {
    override fun boolean(key: String): Boolean? {
        val mirrored = coreFlags[key] ?: return if (local.contains(key)) local.getBoolean(key, false) else null
        return (current(mirrored) as? SettingValue.Bool)?.v1
    }

    override fun setBoolean(key: String, value: Boolean) {
        val mirrored = coreFlags[key]
        if (mirrored == null) {
            local.edit().putBoolean(key, value).apply()
            return
        }
        if ((current(mirrored) as? SettingValue.Bool)?.v1 == value) return
        store.setFlag(mirrored, value)
    }

    override fun string(key: String): String? {
        val mirrored = coreTexts[key] ?: return local.getString(key, null)
        local.getString(heldLocally(key), null)?.let { return it }
        return (current(mirrored) as? SettingValue.Text)?.v1
    }

    override fun setString(key: String, value: String) {
        val mirrored = coreTexts[key]
        if (mirrored == null) {
            local.edit().putString(key, value).apply()
            return
        }
        if (string(key) == value) return
        store.setText(mirrored, value)
        val kept = (current(mirrored) as? SettingValue.Text)?.v1 == value
        val editor = local.edit()
        if (kept) editor.remove(heldLocally(key)) else editor.putString(heldLocally(key), value)
        editor.apply()
    }

    private fun current(key: SettingKey): SettingValue? = runCatching { store.settings.get(key) }.getOrNull()

    private fun heldLocally(key: String) = "$key.heldLocally"

    private companion object {
        val coreFlags = mapOf(
            "blocking.ads" to SettingKey.BLOCKING_ADS,
            "blocking.trackers" to SettingKey.BLOCKING_TRACKERS,
            "blocking.cookieBanners" to SettingKey.BLOCKING_COOKIE_BANNERS,
        )
        val coreTexts = mapOf(
            "blocking.exemptHosts" to SettingKey.BLOCKING_EXEMPT_HOSTS,
            "filters.selection" to SettingKey.FILTER_SELECTION,
            "filters.myFilters" to SettingKey.MY_FILTERS,
        )
    }
}
