package com.ardia.phone

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import androidx.core.content.ContextCompat
import com.ardia.browser.SitePermission

object SitePermissionGate {
    fun needed(permission: SitePermission): Array<String> = when (permission) {
        SitePermission.Camera -> arrayOf(Manifest.permission.CAMERA)
        SitePermission.Microphone -> arrayOf(Manifest.permission.RECORD_AUDIO)
        SitePermission.CameraAndMicrophone -> arrayOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO)
        SitePermission.Location -> arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)
    }

    fun held(context: Context, permission: SitePermission): Map<String, Boolean> =
        needed(permission).associateWith { ContextCompat.checkSelfPermission(context, it) == PackageManager.PERMISSION_GRANTED }

    fun granted(permission: SitePermission, held: Map<String, Boolean>): Boolean = when (permission) {
        SitePermission.Location -> held[Manifest.permission.ACCESS_FINE_LOCATION] == true || held[Manifest.permission.ACCESS_COARSE_LOCATION] == true
        else -> needed(permission).all { held[it] == true }
    }

    fun holds(context: Context, permission: SitePermission): Boolean = granted(permission, held(context, permission))

    fun grantedAfterAsking(context: Context, permission: SitePermission, answers: Map<String, Boolean>): Boolean =
        granted(permission, held(context, permission) + answers.filterValues { it })
}
