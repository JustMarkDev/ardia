package com.ardia.android.sync

import android.Manifest
import android.content.Context
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.view.PreviewView
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.settings.CameraAccess
import com.ardia.settings.CameraAccessCheck
import com.ardia.settings.QrCameraSession
import com.ardia.settings.QrFrameAnalyzer
import com.ardia.settings.ScanVerdict
import com.ardia.settings.SyncCodeJudge
import com.ardia.sync.SyncJoin

fun offersSyncCodeScan(context: Context): Boolean = CameraAccessCheck.hasCamera(context)

@Composable
fun SyncCodeScanner(sync: AndroidSync, onDone: () -> Unit) {
    val context = LocalContext.current
    var access by remember { mutableStateOf(CameraAccessCheck.initial(context)) }
    var rejected by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        access = if (granted) CameraAccess.Ready else CameraAccess.Denied
    }
    LaunchedEffect(Unit) {
        if (access == CameraAccess.Checking) ask.launch(Manifest.permission.CAMERA)
    }
    LifecycleResumeEffect(access) {
        if (access == CameraAccess.Denied && CameraAccessCheck.isGranted(context)) access = CameraAccess.Ready
        onPauseOrDispose {}
    }
    Dialog(onDismissRequest = onDone, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Box(Modifier.fillMaxSize().background(Color.Black)) {
            if (access == CameraAccess.Ready) {
                CameraFeed(
                    lifecycle = LocalLifecycleOwner.current,
                    judge = { payload ->
                        when (payload) {
                            is ScanVerdict.Accept -> if (sync.usePhrase(payload.phrase)) onDone() else rejected = true
                            ScanVerdict.Reject -> rejected = true
                            ScanVerdict.Repeat -> Unit
                        }
                    },
                    isValid = { sync.checkPhrase(it).isValid },
                    onUnavailable = { access = CameraAccess.Unsupported },
                )
                Box(
                    Modifier
                        .align(Alignment.Center)
                        .size(248.dp)
                        .border(3.dp, Color.White.copy(alpha = 0.9f), Corners.panel),
                )
            }
            Column(Modifier.fillMaxSize().safeDrawingPadding()) {
                Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(
                        onClick = onDone,
                        modifier = Modifier.semantics { contentDescription = "Close" },
                    ) {
                        com.ardia.android.ui.Symbol(ArdiaSymbols.xmark, tint = Color.White)
                    }
                    Text("Scan the code on your Mac", style = MaterialType.titleMedium, color = Color.White)
                }
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    when (access) {
                        CameraAccess.Denied -> Blocked("Ardia needs the camera to scan the code. You can turn it on in Settings, or type the 24 words instead.") {
                            Button(onClick = { context.startActivity(CameraAccessCheck.appSettings(context)) }) { Text("Open Settings") }
                        }
                        CameraAccess.Unsupported -> Blocked("This phone’s camera isn’t available. Type the 24 words instead.")
                        else -> Unit
                    }
                }
                Text(
                    if (rejected) SyncJoin.SCAN_REJECTED else SyncJoin.MAC_HINT,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 24.dp),
                    style = MaterialType.bodyMedium,
                    color = Color.White,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

@Composable
private fun CameraFeed(
    lifecycle: LifecycleOwner,
    judge: (ScanVerdict) -> Unit,
    isValid: (String) -> Boolean,
    onUnavailable: () -> Unit,
) {
    val held = remember { CameraHold() }
    val verdicts = remember { SyncCodeJudge(isValid) }
    AndroidView(
        modifier = Modifier.fillMaxSize(),
        factory = { context ->
            PreviewView(context).also { view ->
                val analyzer = QrFrameAnalyzer { payload -> judge(verdicts.judge(payload)) }
                held.analyzer = analyzer
                held.session = QrCameraSession(context, lifecycle, view, analyzer, onUnavailable).also(QrCameraSession::start)
            }
        },
    )
    DisposableEffect(held) {
        onDispose { held.close() }
    }
}

@Composable
private fun Blocked(text: String, action: (@Composable () -> Unit)? = null) {
    Column(Modifier.padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Text(text, style = MaterialType.bodyLarge, color = Color.White, textAlign = TextAlign.Center)
        action?.invoke()
    }
}

private class CameraHold {
    var session: QrCameraSession? = null
    var analyzer: QrFrameAnalyzer? = null

    fun close() {
        session?.close()
        analyzer?.close()
        session = null
        analyzer = null
    }
}
