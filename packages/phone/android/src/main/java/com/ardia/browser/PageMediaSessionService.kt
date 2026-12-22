package com.ardia.browser

import android.app.PendingIntent
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.util.Log
import androidx.media3.session.CacheBitmapLoader
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService

class PageMediaSessionService : MediaSessionService() {
    private var session: MediaSession? = null
    private val artwork = PageMediaArtwork { url -> PageMediaSessionHub.artwork(url) }
    private val main = Handler(Looper.getMainLooper())
    private val tell = Runnable { PageMediaSessionHub.serviceChanged() }

    override fun onCreate() {
        super.onCreate()
        setMediaNotificationProvider(PageMediaNotificationProvider(this, ::triggerNotificationUpdate))
        val builder = MediaSession.Builder(this, PageMediaPlayer(mainLooper)).setId(SESSION_ID).setCallback(ownAndTrustedOnly).setBitmapLoader(CacheBitmapLoader(artwork))
        packageManager.getLaunchIntentForPackage(packageName)?.let { launch ->
            builder.setSessionActivity(PendingIntent.getActivity(this, 0, launch, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        }
        session = builder.build().also(::addSession)
        setListener(object : Listener {
            override fun onForegroundServiceStartNotAllowedException() {
                main.post(tell)
            }
        })
        PageMediaSessionHub.serviceUp(foreground = ::isPlaybackOngoing, promote = ::triggerNotificationUpdate)
        Log.i(TAG, "media session up, hub watchers ${PageMediaSessionHub.watching}")
    }

    override fun onUpdateNotification(session: MediaSession, startInForegroundRequired: Boolean) {
        super.onUpdateNotification(session, startInForegroundRequired && PageMediaSessionHub.foregroundAllowed && (PageMediaSessionHub.item?.playing == true || isPlaybackOngoing))
        main.post(tell)
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? =
        session.takeIf { PageMediaControllers.accepts(controllerInfo.uid, Process.myUid(), controllerInfo.isTrusted) }

    private val ownAndTrustedOnly = object : MediaSession.Callback {
        override fun onConnect(session: MediaSession, controller: MediaSession.ControllerInfo): MediaSession.ConnectionResult =
            if (PageMediaControllers.accepts(controller.uid, Process.myUid(), controller.isTrusted)) super.onConnect(session, controller) else MediaSession.ConnectionResult.reject()
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        PageMediaSessionHub.stopEverywhere(PageMediaSessionHub.shown())
        pauseAllPlayersAndStopSelf()
    }

    override fun onDestroy() {
        clearListener()
        main.removeCallbacks(tell)
        PageMediaSessionHub.serviceDown()
        session?.let { held ->
            held.player.release()
            held.release()
        }
        session = null
        artwork.close()
        super.onDestroy()
    }

    companion object {
        const val SESSION_ID = "ardia-page-media"
        private const val TAG = "ArdiaMedia"
    }
}
