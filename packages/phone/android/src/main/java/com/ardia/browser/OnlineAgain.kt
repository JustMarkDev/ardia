package com.ardia.browser

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities

internal fun Context.reachesInternet(): Boolean {
    val connectivity = getSystemService(ConnectivityManager::class.java) ?: return true
    val capabilities = connectivity.getNetworkCapabilities(connectivity.activeNetwork) ?: return false
    return capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
}

class OnlineAgain(startedOffline: Boolean) {
    @Volatile
    private var sawOffline = startedOffline

    fun lost() {
        sawOffline = true
    }

    fun available(): Boolean {
        if (!sawOffline) return false
        sawOffline = false
        return true
    }
}
