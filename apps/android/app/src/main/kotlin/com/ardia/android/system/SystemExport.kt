package com.ardia.android.system

import android.content.Context
import android.graphics.Bitmap
import com.ardia.android.sync.SyncState
import com.ardia.browser.BrowserUrl
import com.ardia.design.FaviconPixels
import com.ardia.design.HttpFaviconFetcher
import com.ardia.design.ProfileLook
import com.ardia.mobile.DeviceKind
import com.ardia.mobile.SyncView
import com.ardia.mobile.ViewDevice
import com.ardia.mobile.ViewProfile
import java.io.ByteArrayOutputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

object SystemSnapshots {
    private const val SHARE_SPACE_LIMIT = 64

    fun kindOf(kind: DeviceKind): String = if (kind == DeviceKind.MAC) SystemDevice.MAC else SystemDevice.PHONE

    fun receivers(view: SyncView, profileSyncId: String?): List<ViewDevice> {
        val profile = view.profiles.firstOrNull { it.syncId == profileSyncId } ?: return emptyList()
        return profile.sendTargets.mapNotNull { id -> view.devices.firstOrNull { it.id == id && it.canReceiveTabs && !it.isCurrent } }
    }

    fun selectedProfile(view: SyncView, currentSpaceId: String?): ViewProfile? =
        view.profiles.firstOrNull { it.syncId == currentSpaceId } ?: view.profiles.firstOrNull { it.isDefault } ?: view.profiles.firstOrNull()

    fun of(sync: SyncState, currentSpaceId: String?, colorChoice: String?): SystemSnapshot {
        val view = sync.view
        val profile = view?.let { selectedProfile(it, currentSpaceId) }
        if (!sync.isEnabled || view == null || profile == null) return SystemSnapshot(isSyncEnabled = sync.isEnabled, color = colorChoice)
        val current = view.devices.filter { it.isCurrent }.map { it.id }.toSet()
        val lastSeen = view.devices.groupBy { it.id }.mapValues { (_, group) -> group.maxOf { it.lastSeen ?: Long.MIN_VALUE } }
        val macs = profile.deviceTabs
            .filter { it.kind == DeviceKind.MAC && it.deviceId !in current }
            .sortedByDescending { lastSeen[it.deviceId] ?: Long.MIN_VALUE }
            .map { group ->
                SystemDeviceTabs(
                    device = SystemDevice(group.deviceId, group.deviceName, SystemDevice.MAC),
                    tabs = group.tabs
                        .filter { BrowserUrl.isWeb(it.url) }
                        .take(SystemSnapshot.TAB_LIMIT_PER_DEVICE)
                        .map { tab -> SystemTab(tab.title, tab.url, BrowserUrl.host(tab.url)?.let(SystemStore::faviconName)) },
                )
            }
        fun devices(syncId: String) = receivers(view, syncId).map { SystemDevice(it.id, it.name, kindOf(it.kind)) }
        val shareSpaces = (listOf(profile) + view.profiles.filter { it.syncId != profile.syncId })
            .asSequence()
            .map { space -> SystemShareSpace(space.syncId, space.name, devices(space.syncId)) }
            .filter { it.id == profile.syncId || it.targets.isNotEmpty() }
            .take(SHARE_SPACE_LIMIT)
            .toList()
        return SystemSnapshot(
            isSyncEnabled = true,
            macTabs = macs,
            sendTargets = devices(profile.syncId),
            gradient = if (colorChoice == null) profile.theme?.colors.orEmpty() else emptyList(),
            darkGradient = if (colorChoice == null) profile.theme?.darkColors else null,
            color = colorChoice ?: profile.color,
            selectedSpaceId = profile.syncId,
            shareSpaces = shareSpaces,
            phoneSpaces = view.profiles.asSequence().map { SystemPhoneSpace(it.syncId, it.name) }.take(SHARE_SPACE_LIMIT).toList(),
        )
    }
}

class SystemSnapshotExporter(private val context: Context, private val store: SystemStore) {
    private var last: SystemSnapshot? = null
    private var publishedLook: ProfileLook? = null
    private val failedHosts = HashSet<String>()

    suspend fun export(snapshot: SystemSnapshot) {
        val previous = last ?: withContext(Dispatchers.IO) { store.loadSnapshot() }
        if (last == null) {
            last = previous
            publishedLook = previous.look
        }
        val changed = snapshot != previous
        if (!changed && snapshot.look == publishedLook) return
        if (changed) {
            val saved = withContext(Dispatchers.IO) { store.save(snapshot) }
            if (!saved) return
            last = snapshot
            ArdiaWidgets.refreshMacTabs(context)
        }
        if (snapshot.look != publishedLook) {
            ArdiaWidgets.refreshSearch(context)
            publishedLook = snapshot.look
        }
        if (changed && fetchFavicons(snapshot) > 0) ArdiaWidgets.refreshMacTabs(context)
    }

    private suspend fun fetchFavicons(snapshot: SystemSnapshot): Int = withContext(Dispatchers.IO) {
        val hosts = LinkedHashMap<String, String>()
        for (tab in snapshot.macTabs.flatMap { it.tabs }) {
            val host = tab.host ?: continue
            val name = tab.favicon ?: continue
            if (store.hasFavicon(name) || host in failedHosts || host in hosts) continue
            hosts[host] = name
        }
        var saved = 0
        for ((host, name) in hosts.entries.take(FAVICON_BUDGET)) {
            val png = FaviconFetcher.png(host, FAVICON_SIDE)
            if (png != null && store.saveFavicon(png, name)) saved++ else failedHosts.add(host)
        }
        saved
    }

    companion object {
        const val FAVICON_SIDE = 64
        const val FAVICON_BUDGET = 24
    }
}

object FaviconFetcher {
    private val fetcher = HttpFaviconFetcher()

    suspend fun png(host: String, side: Int): ByteArray? {
        for (path in listOf("/apple-touch-icon.png", "/favicon.ico")) {
            val bytes = fetcher.fetch("https://$host$path") ?: continue
            val bitmap = FaviconPixels.decode(bytes, side) ?: continue
            return render(bitmap, side)
        }
        return null
    }

    private fun render(bitmap: Bitmap, side: Int): ByteArray {
        val scaled = Bitmap.createScaledBitmap(bitmap, side, side, true)
        return ByteArrayOutputStream().use { out ->
            scaled.compress(Bitmap.CompressFormat.PNG, 100, out)
            out.toByteArray()
        }
    }
}
