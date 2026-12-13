package com.ardia.phone

import android.app.Activity
import android.content.Context
import com.ardia.browser.DevelopmentWebViewEngine
import com.ardia.browser.FullscreenVideo
import com.ardia.browser.PageMediaFloat

object NativePictureInPicture {
    val fullscreen: FullscreenHost = FullscreenHost()

    val isFullscreenShowing: Boolean
        get() = fullscreen.isShowing

    fun bind(
        engine: () -> DevelopmentWebViewEngine?,
        activity: () -> Activity?,
        sink: (Map<String, Any?>) -> Unit,
        onUsage: ((String, String) -> Unit)? = null,
    ) {
        fullscreen.onUsage = onUsage
        PictureInPicture.bind(engine, activity, sink, fullscreen)
    }

    fun media(payload: Map<String, Any?>): Map<String, Any?> = PictureInPicture.media(payload)

    fun command(pageId: String, command: String): Boolean? = PictureInPicture.command(pageId, command)

    fun forget(pageId: String) = PictureInPicture.forget(pageId)

    fun settingsChanged() = PictureInPicture.settingsChanged()

    fun detached(activity: Activity) = PictureInPicture.detached(activity)

    fun supported(context: Context): Boolean = PictureInPicture.supported(context)

    fun created(activity: Activity) = PictureInPicture.created(activity)

    fun userLeaving() = PictureInPicture.userLeaving()

    fun resumed(activity: Activity) = PictureInPicture.resumed(activity)

    fun stopped(inPictureInPicture: Boolean) = PictureInPicture.stopped(inPictureInPicture)

    fun modeChanged(activity: Activity, inPictureInPicture: Boolean, stage: PageMediaFloat.Stage) =
        PictureInPicture.modeChanged(activity, inPictureInPicture, stage)

    fun showFullscreen(activity: Activity?, video: FullscreenVideo, pageId: String) = fullscreen.show(activity, video, pageId)

    fun endFullscreen(video: FullscreenVideo?, reason: String) = fullscreen.ended(video, reason)

    fun exitFullscreen(pageId: String) = fullscreen.exitShown(pageId)

    fun hideFullscreen(reason: String) = fullscreen.hide(reason)
}
