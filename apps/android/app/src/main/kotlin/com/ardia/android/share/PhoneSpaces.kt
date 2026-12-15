package com.ardia.android.share

import com.ardia.android.browse.Browser
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin

sealed interface PhoneSpaceTarget {
    data object Shown : PhoneSpaceTarget

    data class Other(val id: String, val name: String) : PhoneSpaceTarget

    data object Unknown : PhoneSpaceTarget

    companion object {
        fun resolve(requested: String, known: List<Pair<String, String>>, current: String?, default: String?): PhoneSpaceTarget {
            val match = known.firstOrNull { it.first == requested } ?: return Unknown
            val shown = current ?: default
            return if (shown == requested) Shown else Other(match.first, match.second)
        }
    }
}

object PhoneSpaces {
    fun addedTo(name: String): String = "Added to ${name.ifBlank { "Space" }}"

    fun open(browser: Browser, url: String, spaceId: String): Boolean {
        val spaces = browser.store.snapshot.value.spaces
        val known = browser.store.spaces.value.map { it.id to it.name }
        return when (val target = PhoneSpaceTarget.resolve(spaceId, known, spaces.current, spaces.defaultId)) {
            PhoneSpaceTarget.Unknown -> false
            PhoneSpaceTarget.Shown -> browser.openTab(url, TabOrigin.SHARE, isPrivate = false) != null
            is PhoneSpaceTarget.Other -> {
                val id = browser.openTab(url, TabOrigin.SHARE, isPrivate = false, select = false) ?: return false
                browser.store.apply(TabAction.MoveToSpace(id, target.id))
                browser.notice(addedTo(target.name))
                true
            }
        }
    }
}
