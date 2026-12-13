package com.ardia.android.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import com.ardia.browser.PageRequest
import com.ardia.browser.SitePermission
import com.ardia.phone.SitePermissionGate

internal enum class SitePermissionStep { AndroidFirst, AskingAndroidFirst, AskingSite, AskingAndroidOnAllow }

internal data class SitePermissionTurn(val step: SitePermissionStep, val answer: PageRequest.Answer? = null)

internal object SitePermissionFlow {
    fun start(androidHolds: Boolean): SitePermissionStep = if (androidHolds) SitePermissionStep.AskingSite else SitePermissionStep.AndroidFirst

    fun afterAndroid(step: SitePermissionStep, granted: Boolean): SitePermissionTurn = when (step) {
        SitePermissionStep.AskingAndroidFirst ->
            if (granted) SitePermissionTurn(SitePermissionStep.AskingSite) else SitePermissionTurn(step, PageRequest.Answer.Dismissed)
        SitePermissionStep.AskingAndroidOnAllow ->
            SitePermissionTurn(step, if (granted) PageRequest.Answer.Accepted else PageRequest.Answer.Dismissed)
        else -> SitePermissionTurn(step)
    }

    fun allow(androidHolds: Boolean): SitePermissionTurn =
        if (androidHolds) SitePermissionTurn(SitePermissionStep.AskingSite, PageRequest.Answer.Accepted) else SitePermissionTurn(SitePermissionStep.AskingAndroidOnAllow)
}

@Composable
internal fun SitePermissionPrompt(request: PageRequest, permission: SitePermission, title: String) {
    val context = LocalContext.current
    var step by rememberSaveable(request.id) { mutableStateOf(SitePermissionFlow.start(SitePermissionGate.holds(context, permission))) }
    val android = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { answers ->
        val turn = SitePermissionFlow.afterAndroid(step, SitePermissionGate.grantedAfterAsking(context, permission, answers))
        step = turn.step
        turn.answer?.let(request::answer)
    }
    LaunchedEffect(request.id, step) {
        if (step != SitePermissionStep.AndroidFirst) return@LaunchedEffect
        step = SitePermissionStep.AskingAndroidFirst
        runCatching { android.launch(SitePermissionGate.needed(permission)) }.onFailure { request.dismiss() }
    }
    if (step != SitePermissionStep.AskingSite) return
    AlertDialog(
        onDismissRequest = request::dismiss,
        title = { Text(title) },
        confirmButton = {
            TextButton(onClick = {
                val turn = SitePermissionFlow.allow(SitePermissionGate.holds(context, permission))
                step = turn.step
                when (val answer = turn.answer) {
                    null -> runCatching { android.launch(SitePermissionGate.needed(permission)) }.onFailure { request.dismiss() }
                    else -> request.answer(answer)
                }
            }) { Text("Allow") }
        },
        dismissButton = { TextButton(onClick = request::dismiss) { Text("Don’t Allow") } },
    )
}
