package com.ardia.android.system

import android.content.Context
import android.content.res.Configuration
import com.ardia.android.core.CoreStore
import com.ardia.android.sync.AndroidSync
import com.ardia.android.sync.PendingSends
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

object SystemEntryPoints {
    private var lastNight: Int? = null

    fun watch(context: Context, store: CoreStore, sync: AndroidSync, scope: CoroutineScope) {
        val app = context.applicationContext
        lastNight = app.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        val exporter = SystemSnapshotExporter(app, SystemStore.shared(app))
        scope.launch {
            sync.loaded.first { it }
            combine(
                sync.state,
                store.snapshot.map { it.spaces.current }.distinctUntilChanged(),
                store.settingValues.map { (it[SettingKey.COLOR] as? SettingValue.Text)?.v1 }.distinctUntilChanged(),
            ) { state, space, color ->
                if (state.isEnabled && state.view == null) null else SystemSnapshots.of(state, space, color)
            }
                .filterNotNull()
                .distinctUntilChanged()
                .collectLatest(exporter::export)
        }
        scope.launch { PendingSends.keepResuming(app, sync) }
    }

    fun configurationChanged(context: Context, uiMode: Int, scope: CoroutineScope) {
        val night = uiMode and Configuration.UI_MODE_NIGHT_MASK
        if (lastNight == night) return
        lastNight = night
        val app = context.applicationContext
        scope.launch {
            ArdiaWidgets.refreshSearch(app)
            ArdiaWidgets.refreshMacTabs(app)
        }
    }
}
