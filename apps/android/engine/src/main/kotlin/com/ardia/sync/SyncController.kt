package com.ardia.sync

import android.content.Context
import com.ardia.logins.LoginStore
import com.ardia.sync.core.SyncKeys
import java.security.PublicKey
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

interface LoginSyncLink {
    fun keys(): SyncKeys?

    fun tabProfile(tabId: String): TabProfile?

    suspend fun saveLogin(owner: String, origin: String, username: String, sealed: String, profileSyncId: String): Boolean

    suspend fun cycle()
}

class SyncController private constructor(private val app: Context, private val connection: LoginConnection, private val link: LoginSyncLink) {
    private class LoginView(val owners: List<SyncedLoginOwner>, val truncated: Boolean, val profiles: List<SyncedProfile>, val current: Boolean)

    private val work = Executors.newSingleThreadExecutor { task -> Thread(task, "ardia-native-logins").apply { isDaemon = true } }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val views = MutableStateFlow<LoginView?>(null)

    @Volatile
    private var closed = false

    val savesLogins: Boolean get() = !closed && active === this && views.value != null

    fun refreshLogins(countEvents: Boolean = true) = submit { mirror(countEvents) }

    fun viewed(owners: List<SyncedLoginOwner>, truncated: Boolean, profiles: List<SyncedProfile>, fresh: Boolean) = submit {
        val before = views.value
        views.value = LoginView(owners, truncated, profiles, fresh || before?.current == true)
        mirror(true)
    }

    fun tabProfile(tabId: String): TabProfile? = if (closed) null else runCatching { link.tabProfile(tabId) }.getOrNull()

    fun isCurrent(prepared: PreparedLogin): Boolean = !closed && active === this && prepared.engine === this && prepared.connection == connection

    fun prepareLogin(origin: String, username: String, password: CharArray, tab: () -> TabProfile?, done: (PreparedLogin?) -> Unit) {
        val task = Runnable {
            val prepared = try {
                prepare(origin, username, password, tab)
            } finally {
                password.fill('\u0000')
            }
            done(prepared)
        }
        try {
            work.execute(task)
        } catch (shutDown: RejectedExecutionException) {
            password.fill('\u0000')
            done(null)
        }
    }

    fun saveLogin(origin: String, username: String, prepared: PreparedLogin, done: (Boolean?) -> Unit) {
        if (!isCurrent(prepared)) return done(null)
        scope.launch {
            val queued = try {
                link.saveLogin(prepared.owner, origin, username, prepared.sealed, prepared.profile)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                false
            }
            if (!isCurrent(prepared)) return@launch done(null)
            if (!queued) return@launch done(false)
            launch { runCatching { link.cycle() } }
            val held = withTimeoutOrNull(CONFIRM_MS) { views.first { it.holds(prepared, origin, username) } } != null
            done(if (closed) null else held)
        }
    }

    private fun LoginView?.holds(prepared: PreparedLogin, origin: String, username: String): Boolean =
        this?.owners?.firstOrNull { it.owner == prepared.owner }?.logins?.any { it.origin == origin && it.username == username && it.sealed == prepared.sealed } == true

    private fun prepare(origin: String, username: String, password: CharArray, tab: () -> TabProfile?): PreparedLogin? {
        if (closed) return null
        val shown = views.value ?: return null
        val tabProfile = runCatching(tab).getOrNull() ?: return null
        val fallback = shown.profiles.firstOrNull { it.isDefault } ?: shown.profiles.firstOrNull()
        val profileId = tabProfile.syncId ?: fallback?.syncId ?: return null
        val profile = shown.profiles.firstOrNull { it.syncId == profileId } ?: return null
        val keys = runCatching { link.keys() }.getOrNull() ?: return null
        val sealed = runCatching { keys.sealPasswordChars(password, origin, username) }.getOrNull() ?: return null
        return PreparedLogin(sealed, profile.syncId, profile.loginsOwner ?: profile.syncId, this, connection)
    }

    private fun wrap(public: PublicKey, binding: ByteArray): ByteArray? = runCatching { link.keys()?.wrapPasswordKey(public, binding) }.getOrNull()

    private fun mirror(countEvents: Boolean) {
        if (closed || active !== this) return
        val shown = views.value ?: return
        runCatching { LoginStore.shared(app).mirror(connection, shown.owners, shown.truncated, shown.profiles, shown.current, ::wrap, countEvents) }
    }

    private fun submit(task: () -> Unit) {
        try {
            work.execute { runCatching(task) }
        } catch (shutDown: RejectedExecutionException) {
            Unit
        }
    }

    private fun close() {
        closed = true
        scope.cancel()
        work.shutdown()
    }

    companion object {
        const val CONFIRM_MS = 30_000L
        private val lifecycle = Executors.newSingleThreadExecutor { task -> Thread(task, "ardia-native-logins-connection").apply { isDaemon = true } }

        @Volatile
        var active: SyncController? = null
            private set

        fun connected(context: Context, deviceId: String, link: LoginSyncLink): SyncController {
            val app = context.applicationContext ?: context
            val store = LoginStore.shared(app)
            return synchronized(this) {
                active?.close()
                val made = SyncController(app, LoginConnection(deviceId, store.transition()), link)
                active = made
                made.submit { store.session(made.connection) }
                made
            }
        }

        fun suspended(controller: SyncController) = synchronized(this) {
            if (active === controller) active = null
            controller.close()
        }

        fun disconnected(context: Context, done: (removed: Boolean) -> Unit = {}) {
            val app = context.applicationContext ?: context
            synchronized(this) {
                active?.close()
                active = null
            }
            try {
                lifecycle.execute {
                    val store = LoginStore.shared(app)
                    runCatching { store.endConnection() }
                    done(runCatching { store.revoke() }.getOrDefault(false))
                }
            } catch (shutDown: RejectedExecutionException) {
                done(false)
            }
        }
    }
}
