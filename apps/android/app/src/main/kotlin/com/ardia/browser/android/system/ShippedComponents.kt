package com.ardia.browser.android.system

import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import com.ardia.android.system.ArdiaTileService
import com.ardia.android.system.MacTabsWidget
import com.ardia.android.system.SearchWidget
import com.ardia.android.telemetry.Counted
import com.ardia.appmodel.SystemLink

class SearchTileService : ArdiaTileService(SystemLink.Search(null), Counted.SearchTileTaps, 41)

class VoiceSearchTileService : ArdiaTileService(SystemLink.VoiceSearch, Counted.VoiceTileTaps, 42)

class IncognitoTileService : ArdiaTileService(SystemLink.Incognito, Counted.IncognitoTileTaps, 43)

class SearchWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = SearchWidget()
}

class MacTabsWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = MacTabsWidget()
}
