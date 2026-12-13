package com.ardia.android.browse

import android.content.Context
import android.content.SharedPreferences
import com.ardia.browser.RememberedSitePermissions
import com.ardia.browser.SiteOrigin
import com.ardia.browser.SitePermission
import com.ardia.phone.SiteCapability
import com.ardia.phone.SiteGrant
import com.ardia.phone.SitePermissionGate
import com.ardia.phone.SitePermissionStore
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

class SitePermissions(
    preferences: SharedPreferences,
    held: (SitePermission) -> Boolean,
    private val forget: (origin: String, revoked: Set<SitePermission>) -> Unit,
    private val counted: () -> Unit = {},
    now: () -> Long = System::currentTimeMillis,
) : RememberedSitePermissions {
    private val store = SitePermissionStore(preferences, held, now)
    private val grantsState = MutableStateFlow(store.grants)
    val grants: StateFlow<List<SiteGrant>> = grantsState.asStateFlow()

    override fun allows(origin: String, permission: SitePermission): Boolean = store.allows(origin, permission)

    override fun remember(origin: String, host: String, permission: SitePermission) {
        store.remember(origin, host, permission)
        grantsState.value = store.grants
    }

    fun grantsFor(pageUrl: String?): List<SiteGrant> {
        val site = pageUrl?.let(SiteOrigin::of) ?: return emptyList()
        return grantsState.value.filter { it.origin == site }
    }

    fun revoke(origin: String, capability: SiteCapability? = null): Boolean {
        val revoked = store.revoke(origin, capability)
        grantsState.value = store.grants
        if (revoked.isEmpty()) return false
        forget(origin, revoked.mapTo(HashSet(), SiteCapability::permission))
        counted()
        return true
    }

    companion object {
        const val PREFERENCES = "ardia-site-preferences"

        fun live(context: Context, forget: (String, Set<SitePermission>) -> Unit, counted: () -> Unit): SitePermissions {
            val app = context.applicationContext ?: context
            return SitePermissions(
                app.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE),
                held = { permission -> SitePermissionGate.holds(app, permission) },
                forget = forget,
                counted = counted,
            )
        }
    }
}
