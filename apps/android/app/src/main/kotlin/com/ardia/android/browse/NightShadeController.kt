package com.ardia.android.browse

import com.ardia.android.core.CoreStore
import com.ardia.browser.NightShadeMode
import com.ardia.mobile.AdaptiveDarkChoice
import com.ardia.mobile.SettingKey
import java.util.WeakHashMap
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class SiteDarkChoice { Default, On, Off }

interface AdaptiveDarkSites {
    fun globalMode(): NightShadeMode

    fun choice(url: String): SiteDarkChoice

    fun toggle(url: String): Boolean?

    fun reset(site: String): Boolean
}

object NightShadeScript {
    const val MARKER = "__ardiaNightShade"
    const val STYLE_ID = "ardia-night-shade"
    const val CSS = "html{filter:invert(0.87) hue-rotate(180deg) contrast(0.92)!important;background-color:#fff!important}" +
        "img,video,canvas,picture,iframe,embed,object,svg image,:not(html)[style*=\"background-image\"]{filter:invert(1) hue-rotate(180deg)!important}" +
        "picture img{filter:none!important}"

    fun apply(mode: NightShadeMode): String = "window.$MARKER && window.$MARKER(\"${mode.raw}\")"

    fun mode(raw: String?): NightShadeMode = NightShadeMode.entries.firstOrNull { it.raw == raw } ?: NightShadeMode.Disabled
}

class NightShadeController(
    private val sites: AdaptiveDarkSites,
    private val privateTabsOpen: () -> Boolean = { true },
) {
    private val privateChoices = HashMap<String, Boolean>()
    private val revisionState = MutableStateFlow(0L)
    val revision: StateFlow<Long> = revisionState.asStateFlow()

    fun choice(host: String?, isPrivate: Boolean): SiteDarkChoice {
        val site = siteOf(host) ?: return SiteDarkChoice.Default
        if (isPrivate) {
            privateChoice(site)?.let { return if (it) SiteDarkChoice.On else SiteDarkChoice.Off }
        }
        return runCatching { sites.choice(siteUrl(site)) }.getOrDefault(SiteDarkChoice.Default)
    }

    fun mode(host: String?, isPrivate: Boolean): NightShadeMode {
        if (siteOf(host) == null) return NightShadeMode.Disabled
        return when (choice(host, isPrivate)) {
            SiteDarkChoice.On -> NightShadeMode.Always
            SiteDarkChoice.Off -> NightShadeMode.Disabled
            SiteDarkChoice.Default -> runCatching { sites.globalMode() }.getOrDefault(NightShadeMode.Disabled)
        }
    }

    fun isOn(host: String?, isPrivate: Boolean, dark: Boolean): Boolean = when (mode(host, isPrivate)) {
        NightShadeMode.Always -> true
        NightShadeMode.Automatic -> dark
        NightShadeMode.Disabled -> false
    }

    fun setSite(on: Boolean, host: String?, isPrivate: Boolean): Boolean {
        val site = siteOf(host) ?: return false
        if (isPrivate) {
            synchronized(privateChoices) { privateChoices[site] = on }
            changed()
            return true
        }
        val wanted = if (on) SiteDarkChoice.On else SiteDarkChoice.Off
        if (choice(site, isPrivate = false) == wanted) return true
        var reached = false
        for (attempt in 1..TOGGLE_ATTEMPTS) {
            val result = runCatching { sites.toggle(siteUrl(site)) }.getOrNull() ?: break
            if (result == on) {
                reached = true
                break
            }
        }
        changed()
        return reached
    }

    fun resetSite(host: String?, isPrivate: Boolean): Boolean {
        val site = siteOf(host) ?: return false
        val reset = if (isPrivate) {
            synchronized(privateChoices) { privateChoices.remove(site) != null }
        } else {
            runCatching { sites.reset(site) }.getOrDefault(false)
        }
        if (reset) changed()
        return reset
    }

    fun privateBrowsingEnded() {
        val had = synchronized(privateChoices) { privateChoices.isNotEmpty().also { privateChoices.clear() } }
        if (had) changed()
    }

    private fun privateChoice(site: String): Boolean? {
        if (!privateTabsOpen()) privateBrowsingEnded()
        return synchronized(privateChoices) { privateChoices[site] }
    }

    private fun changed() {
        revisionState.value += 1
    }

    companion object {
        private const val TOGGLE_ATTEMPTS = 2
        private const val LONGEST_SITE = 253
        private val controllers = WeakHashMap<CoreStore, NightShadeController>()

        fun siteOf(host: String?): String? {
            val site = host?.trim()?.lowercase()?.removeSuffix(".")?.ifEmpty { null } ?: return null
            if (site.length > LONGEST_SITE) return null
            return site.takeIf { value -> value.all { it.isLetterOrDigit() && it.code < 128 || it in ".-_:[]" } }
        }

        fun siteUrl(site: String): String = "https://$site/"

        fun of(store: CoreStore): NightShadeController = synchronized(controllers) {
            controllers.getOrPut(store) {
                NightShadeController(StoreAdaptiveDarkSites(store)) { store.snapshot.value.privates.isNotEmpty() }
            }
        }
    }
}

private class StoreAdaptiveDarkSites(private val store: CoreStore) : AdaptiveDarkSites {
    override fun globalMode(): NightShadeMode = NightShadeScript.mode(store.text(SettingKey.NIGHT_SHADE))

    override fun choice(url: String): SiteDarkChoice = when (store.settings.adaptiveDarkChoice(url)) {
        AdaptiveDarkChoice.ON -> SiteDarkChoice.On
        AdaptiveDarkChoice.OFF -> SiteDarkChoice.Off
        AdaptiveDarkChoice.DEFAULT -> SiteDarkChoice.Default
    }

    override fun toggle(url: String): Boolean? = runCatching { store.settings.toggleAdaptiveDarkSite(url).on }.getOrNull()

    override fun reset(site: String): Boolean = runCatching { store.settings.resetAdaptiveDarkSite(site) }.getOrDefault(false)
}
