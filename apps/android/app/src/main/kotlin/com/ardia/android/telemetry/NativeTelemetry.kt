package com.ardia.android.telemetry

import android.app.Application
import android.os.Build
import android.os.Process
import android.os.SystemClock
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.ardia.android.BuildConfig
import com.ardia.android.core.CoreStore
import com.ardia.android.core.ExpoDatabase
import com.ardia.android.core.ExpoUpgradeReport
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.phone.PendingCounts
import com.ardia.phone.UsageConsent
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

class HttpPoster(private val client: OkHttpClient) : Poster {
    override fun start(body: String): PostCall {
        val request = Request.Builder()
            .url(LOGS_URL)
            .header(INGEST_KEY_HEADER, APP_INGEST_KEY)
            .post(body.toRequestBody(JSON))
            .build()
        val call = client.newCall(request)
        return object : PostCall {
            override fun await(): Int = call.execute().use { it.code }

            override fun cancel() = call.cancel()
        }
    }

    private companion object {
        val JSON = "application/json".toMediaType()
    }
}

class ExecutorScheduler : TelemetryScheduler {
    private val executor = Executors.newSingleThreadScheduledExecutor { run -> Thread(run, "ardia-telemetry").apply { isDaemon = true } }

    override fun schedule(delayMs: Long, run: () -> Unit): Cancellable {
        val future = executor.schedule(Runnable { run() }, delayMs, TimeUnit.MILLISECONDS)
        return Cancellable { future.cancel(false) }
    }

    override fun execute(run: () -> Unit) = executor.execute(Runnable { run() })
}

object NativeTelemetry {
    private const val STORE_APPLICATION_ID = "com.ardia.browser.android"
    private const val DAILY_CHECK_MS = 60 * 60_000L
    private const val POST_TIMEOUT_S = 30L

    @Volatile
    private var gate: TelemetryGate? = null
    private val sharingState = MutableStateFlow(false)
    val sharing: StateFlow<Boolean> = sharingState.asStateFlow()
    private val firstFrameReported = AtomicBoolean(false)
    private val crashesLeft = AtomicInteger(ExitReports.MOST_PER_LAUNCH)

    fun device(): DeviceFacts = DeviceFacts(
        appVersion = TelemetrySchema.appVersionOf(BuildConfig.VERSION_NAME),
        osVersion = TelemetrySchema.osVersionOf(Build.VERSION.RELEASE),
        environment = when {
            BuildConfig.DEBUG -> Environment.Dev
            BuildConfig.APPLICATION_ID == STORE_APPLICATION_ID -> Environment.Production
            else -> Environment.Test
        },
    )

    fun sharingOf(values: Map<SettingKey, SettingValue>): Boolean = (values[SettingKey.TELEMETRY_SHARING] as? SettingValue.Text)?.v1 == "on"

    fun sourceOf(store: CoreStore): SharingSource = if (store.flag(SettingKey.FINISHED_ONBOARDING)) SharingSource.Settings else SharingSource.Onboarding

    fun setSharing(store: CoreStore, on: Boolean) = store.setText(SettingKey.TELEMETRY_SHARING, if (on) "on" else "off")

    fun legacyImportOf(report: ExpoUpgradeReport): LegacyImport = when (report.database) {
        is ExpoDatabase.Imported -> LegacyImport.Imported
        ExpoDatabase.Unreadable, ExpoDatabase.OlderAppPending -> LegacyImport.StartedFresh
        ExpoDatabase.AlreadyImported, ExpoDatabase.NoExpoData -> LegacyImport.None
    }

    fun start(app: Application, store: CoreStore, scope: CoroutineScope) {
        if (gate != null) return
        val saved = PreferencesTelemetryStore(app)
        val client = OkHttpClient.Builder().callTimeout(POST_TIMEOUT_S, TimeUnit.SECONDS).build()
        val started = TelemetryGate(
            store = saved,
            poster = HttpPoster(client),
            scheduler = ExecutorScheduler(),
            canPost = { !BuildConfig.DEBUG && BuildConfig.APPLICATION_ID == STORE_APPLICATION_ID },
            newId = { UUID.randomUUID().toString() },
            device = ::device,
            now = System::currentTimeMillis,
            onChange = { sharingState.value = it },
        )
        gate = started
        UsageConsent.windowOf = { started.window() }
        PendingCounts.sink = { field, by, opened -> countWire(field, by, opened) }
        val previous = started.previousSession()
        started.load(sharingOf(store.settingValues.value))
        val lifecycle = ProcessLifecycleOwner.get().lifecycle
        started.markSession(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
        started.rollDaily()
        started.capture(PhoneEvent.AppLaunched(previous, legacyImportOf(store.expoUpgrade)))
        scope.launch {
            store.settingValues.map(::sharingOf).distinctUntilChanged().collect { on ->
                if (started.setSharing(on, sourceOf(store))) {
                    started.markSession(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
                }
            }
        }
        lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) {
                started.markSession(true)
                started.rollDaily()
                reportExits(app, saved, started, scope)
            }

            override fun onStop(owner: LifecycleOwner) {
                started.markSession(false)
                started.flushNow()
            }
        })
        scope.launch {
            while (isActive) {
                delay(DAILY_CHECK_MS)
                started.rollDaily()
            }
        }
    }

    fun count(field: Counted) {
        gate?.count(field)
    }

    fun countPublic(field: Counted?, isPrivate: Boolean) {
        if (field != null && !isPrivate) count(field)
    }

    fun countAll(fields: List<Counted>, isPrivate: Boolean) {
        if (!isPrivate) fields.forEach { count(it) }
    }

    fun countingWindow(excluded: () -> Boolean = { false }): (Counted) -> Unit = gate?.countingWindow(excluded) ?: { _: Counted -> }

    fun window(): Long? = gate?.window()

    fun countIn(field: Counted, opened: Long?) {
        gate?.countIn(opened, field)
    }

    fun countWire(field: String, by: Int, opened: Long? = window()) {
        val known = Counted.ofWire(field) ?: return
        gate?.countIn(opened, known, by.toLong())
    }

    fun reportFirstFrame(atUptimeMs: Long = SystemClock.uptimeMillis()) {
        val current = gate ?: return
        if (!firstFrameReported.compareAndSet(false, true) || !current.isSharing()) return
        val launchMs = atUptimeMs - Process.getStartUptimeMillis()
        if (launchMs in 0..TelemetrySchema.MAX_MS) current.capture(PhoneEvent.PerfLaunch(launchMs))
    }

    private fun reportExits(app: Application, saved: TelemetryStore, started: TelemetryGate, scope: CoroutineScope) {
        if (!started.isSharing() || crashesLeft.get() <= 0) return
        val send = started.capturingWindow()
        val since = started.sharingSince()
        scope.launch(Dispatchers.IO) {
            val reports = ExitReports.take(app, saved, since, System.currentTimeMillis())
            for (report in reports) {
                if (crashesLeft.getAndDecrement() <= 0) break
                send(PhoneEvent.AppCrashed(report))
            }
        }
    }
}
