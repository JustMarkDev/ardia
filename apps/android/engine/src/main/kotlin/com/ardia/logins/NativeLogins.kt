package com.ardia.logins

import android.app.Activity
import android.app.Application
import android.content.Context
import android.os.Bundle
import com.ardia.phone.SyncOffer
import com.ardia.sync.SyncController
import java.util.concurrent.Executors
import kotlinx.coroutines.flow.StateFlow

data class PasswordsState(
    val supported: Boolean,
    val providerEnabled: Boolean,
    val count: Int,
    val offersToSave: Boolean,
    val neverSaved: Int,
    val needsScreenLock: Boolean = false,
    val lockUnavailable: Boolean = false,
    val leftOnPhone: Boolean = false,
    val offNotSaved: Boolean = false,
    val saveFailed: Boolean = false,
)

object NativeLogins {
    private val background = Executors.newSingleThreadExecutor { task -> Thread(task, "ardia-native-logins-foreground").apply { isDaemon = true } }

    @Volatile
    private var installed = false

    val changes: StateFlow<Long> get() = LoginStore.changes

    fun install(app: Application) {
        synchronized(this) {
            if (installed) return
            installed = true
        }
        SyncOffer.isOffered = true
        app.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            private var started = 0

            override fun onActivityStarted(activity: Activity) {
                started += 1
                if (started != 1) return
                PageLogins.foreground = true
                background.execute {
                    runCatching {
                        LoginStore.retryUnsavedOff(app)
                        LoginStore.shared(app).reconcile()
                        if (LoginStore.switchedOn(app)) SyncController.active?.refreshLogins()
                    }
                }
            }

            override fun onActivityStopped(activity: Activity) {
                started = (started - 1).coerceAtLeast(0)
                if (started == 0) PageLogins.foreground = false
            }

            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit

            override fun onActivityResumed(activity: Activity) = Unit

            override fun onActivityPaused(activity: Activity) = Unit

            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit

            override fun onActivityDestroyed(activity: Activity) = Unit
        })
    }

    fun state(context: Context): PasswordsState {
        val app = context.applicationContext ?: context
        val store = LoginStore.shared(app)
        val supported = LoginStore.supported(app)
        val on = supported && LoginStore.switchedOn(app)
        LoginStore.retryUnsavedOff(app)
        val ready = store.reconcile() && on
        val saves = LoginSaveSettings.shared(app)
        val lock = if (on) LoginStore.lock(app) else Readiness.READY
        return PasswordsState(
            supported = supported,
            providerEnabled = on,
            count = if (ready) store.count else 0,
            offersToSave = saves.offers(),
            neverSaved = saves.never().size,
            needsScreenLock = lock == Readiness.NOT_READY,
            lockUnavailable = lock == Readiness.UNKNOWN,
            leftOnPhone = store.revokeFailed,
            offNotSaved = LoginStore.offUnsaved(app),
        )
    }

    fun setEnabled(context: Context, on: Boolean): PasswordsState {
        val app = context.applicationContext ?: context
        if (!LoginStore.supported(app)) return state(app)
        if (on) {
            when (LoginStore.lock(app)) {
                Readiness.NOT_READY -> return state(app).copy(needsScreenLock = true)
                Readiness.UNKNOWN -> return state(app).copy(lockUnavailable = true)
                Readiness.READY -> Unit
            }
            if (!LoginStore.switchOn(app, true)) return state(app).copy(saveFailed = true)
            SyncController.active?.refreshLogins()
        } else {
            LoginStore.switchOn(app, false)
            LoginStore.shared(app).revoke()
            PageLogins.eligibilityChangedSoon()
        }
        return state(app)
    }

    fun removeFromPhone(context: Context): PasswordsState {
        val app = context.applicationContext ?: context
        LoginStore.switchOn(app, false)
        LoginStore.shared(app).revoke()
        PageLogins.eligibilityChangedSoon()
        return state(app)
    }

    fun setOffersToSave(context: Context, on: Boolean): PasswordsState {
        val app = context.applicationContext ?: context
        LoginSaveSettings.serially { LoginSaveSettings.shared(app).setOffers(on) }
        LoginStore.changed()
        PageLogins.eligibilityChangedSoon()
        return state(app)
    }

    fun clearNeverSaved(context: Context): PasswordsState {
        val app = context.applicationContext ?: context
        LoginSaveSettings.serially { LoginSaveSettings.shared(app).clearNever() }
        LoginStore.changed()
        return state(app)
    }
}
