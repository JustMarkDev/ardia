package com.ardia.android.share

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import com.ardia.android.ArdiaRustApp
import com.ardia.android.sync.PendingSend
import com.ardia.android.sync.PendingSends
import com.ardia.android.system.IncomingLinks
import com.ardia.android.system.SystemDevice
import com.ardia.android.system.SystemStore
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.appmodel.SystemLink
import com.ardia.browser.BrowserUrl
import com.ardia.design.ArdiaTheme
import java.lang.ref.WeakReference
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.withTimeoutOrNull

class ShareSession : ViewModel() {
    val key: String = UUID.randomUUID().toString().lowercase()
    var shown: WeakReference<Activity>? = null
    var model: ShareSheetModel? = null
}

class ShareActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        val session = ViewModelProvider(this)[ShareSession::class.java]
        session.shown = WeakReference(this)
        val snapshot = SystemStore.shared(this).loadSnapshot()
        val app = applicationContext
        val model = session.model ?: ShareSheetModel(
            initialPage = sharedPage(intent),
            snapshot = snapshot,
            scope = ShareSends.scope,
            open = { link -> session.shown?.get()?.let { openInMain(it, link) } ?: false },
            send = { shared, device, space -> ShareSends.send(app, session.key, shared, device, space) },
            finish = { session.shown?.get()?.finish() },
            cancel = { session.shown?.get()?.finish() },
            syncOffered = IncomingLinks.syncOffered(this),
            openInSpace = { url, space -> session.shown?.get()?.let { openInSpace(it, url, space) } ?: false },
        ).also { session.model = it }
        setContent {
            ArdiaTheme(darkTheme = isSystemInDarkTheme(), look = snapshot.look) {
                ShareSheetView(model)
            }
        }
    }

    companion object {
        private const val TEXT_LIMIT = 16 * 1024
        private const val SUBJECT_LIMIT = 1024

        internal fun openInMain(context: Context, link: SystemLink): Boolean {
            val handoff = when {
                link is SystemLink.Open && BrowserUrl.isWeb(link.url) && IncomingLinks.fits(link.url) -> IncomingLinks.openIntentFor(context, link.url)
                link !is SystemLink.Open && IncomingLinks.fits(link.uri) -> IncomingLinks.intentFor(context, link)
                else -> return false
            }
            return try {
                context.startActivity(handoff)
                true
            } catch (missing: ActivityNotFoundException) {
                false
            }
        }

        internal fun openInSpace(context: Context, url: String, spaceId: String): Boolean {
            if (!BrowserUrl.isWeb(url) || !IncomingLinks.fits(url) || !IncomingLinks.isCleanId(spaceId)) return false
            return try {
                context.startActivity(IncomingLinks.openIntentFor(context, url).putExtra(IncomingLinks.SPACE_EXTRA, spaceId))
                true
            } catch (missing: ActivityNotFoundException) {
                false
            }
        }

        fun sharedPage(intent: Intent?): SharedPage {
            if (intent?.action != Intent.ACTION_SEND || intent.type?.startsWith("text/") != true) return SharedPage.from(null, null)
            val text = runCatching { intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() }.getOrNull()?.let { IncomingLinks.clamp(it, TEXT_LIMIT) }
            val subject = runCatching { intent.getStringExtra(Intent.EXTRA_SUBJECT) ?: intent.getStringExtra(Intent.EXTRA_TITLE) }.getOrNull()?.let { IncomingLinks.clamp(it, SUBJECT_LIMIT) }
            return SharedPage.from(text, subject)
        }
    }
}

object ShareSends {
    private const val OPEN_TIMEOUT_MILLIS = 10_000L

    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    suspend fun send(context: Context, key: String, page: SharedPage, device: SystemDevice, spaceId: String?): Boolean {
        val url = page.url ?: return false
        if (!BrowserUrl.isWeb(url) || !IncomingLinks.fits(url)) return false
        val owner = context.applicationContext as? ArdiaRustApp ?: return false
        val sync = withTimeoutOrNull(OPEN_TIMEOUT_MILLIS) { owner.awaitSync() } ?: return false
        val item = PendingSend(
            key = key,
            url = url,
            title = page.displayTitle,
            deviceId = device.id,
            at = System.currentTimeMillis(),
            window = NativeTelemetry.window(),
            spaceId = spaceId,
        )
        PendingSends.record(context, item)
        val sent = PendingSends.send(context, sync, item)
        if (!sent) PendingSends.remove(context, key)
        return sent
    }
}
