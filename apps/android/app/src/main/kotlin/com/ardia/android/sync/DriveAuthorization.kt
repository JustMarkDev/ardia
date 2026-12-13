package com.ardia.android.sync

import android.app.Activity
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import com.ardia.android.BuildConfig
import com.ardia.sync.DriveAccessRequired
import com.ardia.sync.GoogleDriveClient
import com.ardia.sync.core.SyncStorageUnavailable
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.AuthorizationResult
import com.google.android.gms.auth.api.identity.ClearTokenRequest
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.api.ApiException
import com.google.android.gms.common.api.CommonStatusCodes
import com.google.android.gms.common.api.Scope
import com.google.android.gms.tasks.Task
import com.google.android.gms.tasks.Tasks
import java.util.concurrent.ExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.suspendCancellableCoroutine

internal sealed interface DriveSignIn {
    data class Resolve(val intent: PendingIntent) : DriveSignIn
    data class Ready(val result: AuthorizationResult) : DriveSignIn
    data object Failed : DriveSignIn
}

internal class DriveAuthorization private constructor(private val context: Context) {
    private class Credential(val token: String, val expiresAt: Long)

    private val credentials = mutableMapOf<String, Credential>()
    private val reconnect = hashSetOf<String>()
    private val previous401 = hashSetOf<String>()
    private var generation = 0L

    suspend fun begin(activity: Activity): DriveSignIn {
        val result = try {
            Identity.getAuthorizationClient(activity).authorize(request(selectAccount = true)).awaited()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            return DriveSignIn.Failed
        }
        val resolution = result.pendingIntent
        return when {
            result.hasResolution() && resolution != null -> DriveSignIn.Resolve(resolution)
            result.hasResolution() -> DriveSignIn.Failed
            else -> DriveSignIn.Ready(result)
        }
    }

    fun finish(activity: Activity, data: Intent): AuthorizationResult? =
        runCatching { Identity.getAuthorizationClient(activity).getAuthorizationResultFromIntent(data) }.getOrNull()

    fun verify(result: AuthorizationResult, expectedAccount: String?): String {
        val issuedAt = synchronized(this) { generation }
        val credential = credential(result)
        val actual = GoogleDriveClient({ credential.token }).accountId()
        if (expectedAccount != null && actual != expectedAccount) throw DriveAccessRequired()
        synchronized(this) {
            if (generation != issuedAt) throw DriveAccessRequired()
            credentials[actual] = credential
            reconnect.remove(actual)
            previous401.remove(actual)
            generation++
        }
        return actual
    }

    fun client(account: String): GoogleDriveClient = GoogleDriveClient(
        { token(account) },
        { status, token -> refused(account, status, token) },
        cachedToken = { cachedToken(account) },
    )

    @Synchronized
    fun hasAccess(account: String): Boolean = configured && account !in reconnect

    @Synchronized
    fun disconnect(account: String) {
        generation++
        credentials.remove(account)?.let { clear(it) }
        reconnect.remove(account)
        previous401.remove(account)
    }

    @Synchronized
    private fun cachedToken(account: String): String? =
        credentials[account]?.takeIf { it.expiresAt > SystemClock.elapsedRealtime() }?.token

    private fun token(account: String): String {
        val issuedAt = synchronized(this) {
            if (!hasAccess(account)) throw DriveAccessRequired()
            cachedToken(account)?.let { return it }
            generation
        }
        val result = try {
            Tasks.await(Identity.getAuthorizationClient(context).authorize(request(selectAccount = false)), 8, TimeUnit.SECONDS)
        } catch (error: ExecutionException) {
            if ((error.cause as? ApiException)?.statusCode == CommonStatusCodes.SIGN_IN_REQUIRED) {
                refusedSince(issuedAt, account)
                throw DriveAccessRequired()
            }
            throw unavailable()
        } catch (error: TimeoutException) {
            throw unavailable()
        } catch (error: InterruptedException) {
            Thread.currentThread().interrupt()
            throw unavailable()
        }
        val next = try {
            credential(result)
        } catch (error: DriveAccessRequired) {
            refusedSince(issuedAt, account)
            throw error
        }
        val actual = try {
            GoogleDriveClient({ next.token }).accountId()
        } catch (error: DriveAccessRequired) {
            refusedSince(issuedAt, account)
            throw error
        }
        synchronized(this) {
            if (generation != issuedAt || !hasAccess(account)) throw DriveAccessRequired()
            if (actual != account) {
                refused(account, 403)
                throw DriveAccessRequired()
            }
            credentials[account] = next
            return next.token
        }
    }

    @Synchronized
    private fun refusedSince(issuedAt: Long, account: String) {
        if (generation == issuedAt) refused(account, 403)
    }

    @Synchronized
    private fun refused(account: String, status: Int, bearer: String? = null) {
        if (bearer != null && credentials[account]?.token != bearer) return
        generation++
        credentials.remove(account)?.let { clear(it) }
        if (status == 401 && previous401.add(account)) return
        reconnect.add(account)
    }

    private fun clear(credential: Credential) {
        runCatching {
            Identity.getAuthorizationClient(context).clearToken(ClearTokenRequest.builder().setToken(credential.token).build())
        }
    }

    private fun credential(result: AuthorizationResult): Credential {
        val token = result.accessToken
        if (result.hasResolution() || SCOPE !in result.grantedScopes || token.isNullOrEmpty()) throw DriveAccessRequired()
        return Credential(token, SystemClock.elapsedRealtime() + TimeUnit.MINUTES.toMillis(45))
    }

    private fun request(selectAccount: Boolean): AuthorizationRequest = AuthorizationRequest.builder()
        .setRequestedScopes(listOf(Scope(SCOPE)))
        .setOptOutIncludingGrantedScopes(true)
        .setPrompt(if (selectAccount) AuthorizationRequest.Prompt.SELECT_ACCOUNT else AuthorizationRequest.Prompt.NOT_SET)
        .build()

    private fun unavailable() = SyncStorageUnavailable("Google Drive authorization is unavailable.")

    companion object {
        private const val SCOPE = "https://www.googleapis.com/auth/drive.appdata"

        val configured: Boolean get() = BuildConfig.ARDIA_GOOGLE_DRIVE_ANDROID_CLIENT_ID.isNotEmpty()

        private var instance: DriveAuthorization? = null

        @Synchronized
        fun forApp(context: Context): DriveAuthorization =
            instance ?: DriveAuthorization(context.applicationContext ?: context).also { instance = it }

        fun isAccount(id: String): Boolean = GoogleDriveClient.validId(id)
    }
}

private suspend fun <T> Task<T>.awaited(): T = suspendCancellableCoroutine { continuation ->
    addOnSuccessListener { continuation.resume(it) }
    addOnFailureListener { continuation.resumeWithException(it) }
    addOnCanceledListener { continuation.cancel() }
}
