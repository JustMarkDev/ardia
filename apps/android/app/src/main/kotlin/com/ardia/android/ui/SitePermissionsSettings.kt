package com.ardia.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.SitePermissions
import com.ardia.phone.SiteCapability
import com.ardia.phone.SiteGrant

internal object SitePermissionWords {
    const val header = "Permissions"
    const val footer = "Sites you allowed to use your camera, microphone or location. Incognito tabs forget what you allow when they close."
    const val revokeAll = "Revoke All"
    const val cancel = "Cancel"

    fun name(capability: SiteCapability): String = when (capability) {
        SiteCapability.Camera -> "Camera"
        SiteCapability.Microphone -> "Microphone"
        SiteCapability.Location -> "Location"
    }

    fun summary(capabilities: Collection<SiteCapability>): String {
        val names = capabilities.sortedBy { it.ordinal }.map(::name)
        return when (names.size) {
            0 -> ""
            1 -> names[0]
            2 -> "${names[0]} and ${names[1]}"
            else -> "${names.dropLast(1).joinToString(", ")}, and ${names.last()}"
        }
    }

    fun allowed(capabilities: Collection<SiteCapability>): String = "Allowed: ${summary(capabilities)}"

    fun revoke(capabilities: Collection<SiteCapability>): String = if (capabilities.size > 1) revokeAll else "Revoke ${summary(capabilities)}"

    fun revokeOne(capability: SiteCapability): String = "Revoke ${name(capability)}"
}

@Composable
internal fun SitePermissionsGroup(permissions: SitePermissions) {
    val grants by permissions.grants.collectAsState()
    if (grants.isEmpty()) return
    var asking by remember { mutableStateOf<SiteGrant?>(null) }
    SettingsGroup(header = SitePermissionWords.header, footer = SitePermissionWords.footer) {
        grants.forEachIndexed { index, grant ->
            SettingsNavRow(
                grant.host,
                detail = SitePermissionWords.summary(grant.permissions),
                leading = { Favicon(null, grant.origin, size = SettingsLayout.tile) },
                chevron = false,
                divider = index < grants.lastIndex,
            ) { asking = grant }
        }
    }
    asking?.let { grant -> RevokeSiteDialog(grant, permissions) { asking = null } }
}

@Composable
private fun RevokeSiteDialog(grant: SiteGrant, permissions: SitePermissions, close: () -> Unit) {
    val kinds = grant.permissions.sortedBy { it.ordinal }
    AlertDialog(
        onDismissRequest = close,
        title = { Text(grant.host) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(SitePermissionWords.allowed(kinds))
                if (kinds.size > 1) {
                    kinds.forEach { kind ->
                        TextButton(onClick = {
                            close()
                            permissions.revoke(grant.origin, kind)
                        }) { Text(SitePermissionWords.revokeOne(kind), color = MaterialTheme.colorScheme.error) }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                close()
                permissions.revoke(grant.origin)
            }) { Text(SitePermissionWords.revoke(kinds), color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(onClick = close) { Text(SitePermissionWords.cancel) } },
    )
}
