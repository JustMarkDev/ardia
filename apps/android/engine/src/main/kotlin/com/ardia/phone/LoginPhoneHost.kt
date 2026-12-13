package com.ardia.phone

import android.content.Context
import com.ardia.sync.SyncController
import com.ardia.sync.TabProfile

object SyncOffer {
    @Volatile
    var isOffered: Boolean = false
}

object UsageConsent {
    @Volatile
    var windowOf: ((Context) -> Long?)? = null

    fun window(context: Context): Long? = runCatching { windowOf?.invoke(context) }.getOrNull()
}

object PhoneSync {
    fun source(context: Context): TabProfiles = TabProfiles
}

object TabProfiles {
    fun profileOf(tabId: String): TabProfile? = SyncController.active?.tabProfile(tabId)
}
