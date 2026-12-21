package com.ardia.phone

import android.app.Activity
import android.app.AppOpsManager
import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Process
import android.util.Log
import android.util.Rational
import androidx.core.content.ContextCompat
import com.ardia.browser.DevelopmentWebViewEngine
import com.ardia.browser.PageMediaFloat
import com.ardia.browser.PageMediaFloatParams
import com.ardia.browser.PageMediaFloatTarget
import com.ardia.browser.PageMediaPublisher
import com.ardia.browser.PageMediaSettingsStore
import com.ardia.browser.floatChanged
import com.ardia.browser.floatControl
import com.ardia.browser.mediaSettingsNow

object PictureInPicture {
    private const val TAG = "ArdiaFloat"
    private const val ACTION = "com.ardia.phone.PICTURE_IN_PICTURE_ACTION"
    private const val COMMAND = "command"
    private const val GENERATION = "generation"
    private var engine: () -> DevelopmentWebViewEngine? = { null }
    private var activity: () -> Activity? = { null }
    private var sink: (Map<String, Any?>) -> Unit = { }
    private var fullscreen: FullscreenHost? = null
    private var listening: Context? = null
    private val payloads = HashMap<String, Map<String, Any?>>()
    private val target = PageMediaFloatTarget()
    private var sentParams: PageMediaFloatParams? = null
    private var sentRect: android.graphics.Rect? = null

    private val actions = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val pageId = rule.floatingPage ?: return
            val skip = engine()?.mediaSettingsNow?.skipSeconds?.toDouble() ?: return
            if (target.command(pageId, intent.getIntExtra(GENERATION, 0)) == null) return
            when (intent.getStringExtra(COMMAND)) {
                "back" -> floatingCommand(pageId, "skip", -skip)
                "play" -> floatingCommand(pageId, "play", null)
                "pause" -> floatingCommand(pageId, "pause", null)
                "forward" -> floatingCommand(pageId, "skip", skip)
            }
        }
    }

    private val io: PageMediaFloat.Io = object : PageMediaFloat.Io {
        override fun enter(params: PageMediaFloatParams): Boolean {
            val shown = activity() ?: return false
            val entered = runCatching { shown.enterPictureInPictureMode(build(shown, params)) }
                .onFailure { Log.w(TAG, "entering Picture in Picture refused: ${it.javaClass.simpleName}") }
                .getOrDefault(false)
            lab("enter asked: ${if (entered) "entered" else "refused"}")
            return entered
        }

        override fun params(params: PageMediaFloatParams): Boolean {
            val shown = activity() ?: return false
            val rect = fullscreen?.contentRect(params.aspectWidth.toDouble() / params.aspectHeight)
            if (params == sentParams && rect == sentRect) return true
            val sent = runCatching { shown.setPictureInPictureParams(build(shown, params)) }
                .onFailure { Log.w(TAG, "Picture in Picture params refused: ${it.javaClass.simpleName}") }
                .isSuccess
            sentParams = if (sent) params else null
            lab("params ${params.aspectWidth}:${params.aspectHeight} autoEnter ${params.autoEnter} playing ${params.playing}: ${if (sent) "set" else "refused"}")
            sentRect = if (sent) rect else null
            return sent
        }

        override fun exitFullscreen(pageId: String) {
            fullscreen?.exitShown(pageId)
        }

        override fun pause(pageId: String) {
            val selected = target.consumeClose(pageId) ?: target.command(pageId, target.generation)?.takeIf { rule.floatingPage == null } ?: return
            engine()?.floatControl(selected, "close")
            target.retire(selected)
        }

        override fun closeWindow() {
            val shown = activity() ?: return
            if (shown.isInPictureInPictureMode) shown.moveTaskToBack(false)
        }

        override fun returned(pageId: String) {
            val selected = target.consumeClose(pageId) ?: target.command(pageId, target.generation)
            selected?.let { engine()?.floatControl(it, "unbind"); target.retire(it) }
            if (rule.floatingPage == null) engine()?.floatChanged(null)
        }

        override fun outcome(outcome: PageMediaFloat.Outcome, isPrivate: Boolean) {
            sink(mapOf("name" to PageMediaPublisher.WEB_VIDEO_EVENT, "outcome" to outcome.wire, "isPrivate" to isPrivate))
        }

        override fun floatingChanged(pageIds: Set<String>) {
            for (pageId in pageIds) payloads[pageId]?.let { sink(marked(it)) }
        }
    }

    private val rule: PageMediaFloat = PageMediaFloat(
        supported = { activity()?.let(::supported) ?: false },
        automatic = { engine()?.mediaSettingsNow?.automaticPictureInPicture ?: true },
        skipSeconds = { engine()?.mediaSettingsNow?.skipSeconds ?: PageMediaSettingsStore.STANDARD_SKIP },
        systemEntersByItself = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S,
        io = io,
    )

    internal fun bind(engine: () -> DevelopmentWebViewEngine?, activity: () -> Activity?, sink: (Map<String, Any?>) -> Unit, fullscreen: FullscreenHost) {
        this.engine = engine
        this.activity = activity
        this.sink = sink
        this.fullscreen = fullscreen
        fullscreen.onLayout = rule::layoutChanged
        fullscreen.onFloat = { pageId -> rule.request(pageId) }
        fullscreen.onChanged = { pageId, shown ->
            lab("full screen ${if (shown) "shown" else "ended"}, floatable ${rule.canFloat(pageId)}")
            if (shown) rule.fullscreenShown(pageId) else rule.fullscreenEnded(pageId)
            payloads[pageId]?.let { sink(marked(it)) }
        }
    }

    internal fun media(payload: Map<String, Any?>): Map<String, Any?> {
        if (payload["name"] != PageMediaPublisher.EVENT) return payload
        val pageId = payload["pageId"] as? String ?: return payload
        val state = payload["state"]
        target.update(payload)
        lab("record $state, video ${payload["hasVideo"]}, full screen ${payload["isFullscreen"]}")
        if (payload["hasVideo"] == true && payload["isFullscreen"] == true && (state == "playing" || state == "paused")) {
            payloads[pageId] = payload
            rule.media(pageId, PageMediaFloat.Video(state == "playing", (payload["aspect"] as? Number)?.toDouble() ?: 0.0, payload["isPrivate"] != false))
        } else {
            payloads.remove(pageId)
            rule.media(pageId, null)
        }
        return marked(payload)
    }

    private fun floatingCommand(pageId: String, command: String, seconds: Double?): Boolean {
        val selected = target.command(pageId, target.generation) ?: return false
        val sent = engine()?.floatControl(selected, command, seconds) == true
        lab("$command to the floating video: ${if (sent) "sent" else "not sent"}")
        return sent
    }

    private fun lab(line: String) {
        if (PhoneLab.isOn) Log.i("PAGELAB", "PAGELAB pip $line")
    }

    internal fun command(pageId: String, command: String): Boolean? = when (command) {
        "pictureInPicture" -> rule.request(pageId)
        "leavePictureInPicture" -> rule.leave(pageId)
        else -> null
    }

    internal fun forget(pageId: String) {
        payloads.remove(pageId)
        target.clear(pageId)
        rule.forget(pageId)
    }

    internal fun settingsChanged() = rule.settingsChanged()

    internal fun detached(activity: Activity, stillHosted: Boolean = false) {
        val host = fullscreen
        host?.leaveBehind(activity)
        if (listening === activity) {
            runCatching { activity.unregisterReceiver(actions) }
            listening = null
        }
        if (stillHosted || listening != null || host?.isShowing == true) return
        sentParams = null
        sentRect = null
        target.clear()
        rule.detached()
    }

    fun created(activity: Activity) {
        if (activity.isInPictureInPictureMode) activity.moveTaskToBack(false)
    }

    fun userLeaving() {
        lab("user leaving, floating ${rule.floatingPage != null}")
        rule.leaving()
    }

    fun resumed(activity: Activity) {
        fullscreen?.showLeftBehind(activity)
        rule.resumed()
    }

    fun stopped(inPictureInPicture: Boolean) = rule.stopped(inPictureInPicture)

    fun modeChanged(activity: Activity, inPictureInPicture: Boolean, stage: PageMediaFloat.Stage) {
        val before = rule.floatingPage
        if (!inPictureInPicture && before != null) {
            target.command(before, target.generation)?.let { engine()?.floatControl(it, "defer") }
            target.deferClose(before)
        }
        if (inPictureInPicture) listen(activity)
        rule.modeChanged(inPictureInPicture, stage)
        val after = rule.floatingPage
        lab("mode ${if (inPictureInPicture) "pinned" else "left"} in $stage, floating ${after != null}")
        if (after != null && before == null) {
            target.enter(payloads[after])
            target.command(after, target.generation)?.let { engine()?.floatControl(it, "bind") }
            sentParams = null
            rule.layoutChanged()
            engine()?.floatChanged(after)
        }
    }

    internal fun supported(context: Context): Boolean {
        if (!context.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return false
        val appOps = context.getSystemService(AppOpsManager::class.java) ?: return false
        return runCatching { appOps.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_PICTURE_IN_PICTURE, Process.myUid(), context.packageName) == AppOpsManager.MODE_ALLOWED }.getOrDefault(false)
    }

    private fun listen(activity: Activity) {
        if (listening === activity) return
        listening?.let { runCatching { it.unregisterReceiver(actions) } }
        ContextCompat.registerReceiver(activity, actions, IntentFilter(ACTION), ContextCompat.RECEIVER_NOT_EXPORTED)
        listening = activity
    }

    private fun marked(payload: Map<String, Any?>): Map<String, Any?> {
        val pageId = payload["pageId"] as? String ?: return payload
        return payload + mapOf("canPictureInPicture" to rule.canFloat(pageId), "inPictureInPicture" to (rule.floatingPage == pageId))
    }

    private fun action(context: Context, command: String, icon: Int, title: String, code: Int): RemoteAction {
        val intent = Intent(ACTION).setPackage(context.packageName).putExtra(COMMAND, command).putExtra(GENERATION, target.generation)
        val pending = PendingIntent.getBroadcast(context, (target.generation % (Int.MAX_VALUE / 8)) * 8 + code, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        return RemoteAction(Icon.createWithResource("android", icon), title, title, pending)
    }

    private fun build(context: Context, params: PageMediaFloatParams): PictureInPictureParams {
        val skip = params.skipSeconds
        val toggle = if (params.playing) action(context, "pause", android.R.drawable.ic_media_pause, "Pause", 2) else action(context, "play", android.R.drawable.ic_media_play, "Play", 1)
        val back = action(context, "back", android.R.drawable.ic_media_rew, "Back $skip seconds", 3)
        val forward = action(context, "forward", android.R.drawable.ic_media_ff, "Forward $skip seconds", 4)
        val builder = PictureInPictureParams.Builder().setAspectRatio(Rational(params.aspectWidth, params.aspectHeight)).setActions(listOf(back, toggle, forward))
        fullscreen?.contentRect(params.aspectWidth.toDouble() / params.aspectHeight)?.let(builder::setSourceRectHint)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) builder.setAutoEnterEnabled(params.autoEnter).setSeamlessResizeEnabled(false)
        return builder.build()
    }
}
