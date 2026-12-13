package com.ardia.android.sync

import android.Manifest
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

interface SyncOwner {
    suspend fun awaitSync(): AndroidSync?
}

class SyncProcessWatch(private val sync: AndroidSync) : DefaultLifecycleObserver {
    private var attached = false

    fun attach() {
        if (attached) return
        attached = true
        ProcessLifecycleOwner.get().lifecycle.addObserver(this)
    }

    fun detach() {
        if (!attached) return
        attached = false
        ProcessLifecycleOwner.get().lifecycle.removeObserver(this)
    }

    override fun onStart(owner: LifecycleOwner) = sync.foregrounded()

    override fun onStop(owner: LifecycleOwner) = sync.backgrounded()
}

object SyncJobs {
    const val PERIODIC_JOB = 0x5a11c
    const val FLUSH_JOB = 0x5a11d
    private val PERIOD_MS = TimeUnit.MINUTES.toMillis(15)
    private val FLEX_MS = TimeUnit.MINUTES.toMillis(5)
    private val FLUSH_DEADLINE_MS = TimeUnit.MINUTES.toMillis(10)

    fun update(context: Context, wanted: Boolean, flush: Boolean) {
        val scheduler = context.getSystemService(JobScheduler::class.java) ?: return
        val service = ComponentName(context, SyncJobService::class.java)
        try {
            if (!wanted) {
                scheduler.cancel(PERIODIC_JOB)
                scheduler.cancel(FLUSH_JOB)
                return
            }
            if (scheduler.getPendingJob(PERIODIC_JOB) == null) {
                val periodic = JobInfo.Builder(PERIODIC_JOB, service)
                    .setPeriodic(PERIOD_MS, FLEX_MS)
                    .setRequiresBatteryNotLow(true)
                    .setPersisted(survivesReboot(context))
                    .build()
                scheduler.schedule(periodic)
            }
            if (flush) {
                val once = JobInfo.Builder(FLUSH_JOB, service)
                    .setOverrideDeadline(FLUSH_DEADLINE_MS)
                    .build()
                scheduler.schedule(once)
            }
        } catch (error: RuntimeException) {
            Log.w("ArdiaSync", "sync.jobs ${error.javaClass.simpleName}")
        }
    }

    private fun survivesReboot(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.RECEIVE_BOOT_COMPLETED) == PackageManager.PERMISSION_GRANTED
}

class SyncJobService : JobService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val running = HashMap<Int, Job>()
    private var sync: AndroidSync? = null

    override fun onStartJob(params: JobParameters): Boolean {
        val owner = application as? SyncOwner ?: return false
        running[params.jobId]?.cancel()
        running[params.jobId] = scope.launch {
            val opened = withTimeoutOrNull(OPEN_TIMEOUT_MS) { owner.awaitSync() }
            sync = opened
            val updated = opened?.backgroundRefresh(BACKGROUND_DEADLINE_MS) ?: false
            running.remove(params.jobId)
            val retry = !updated && params.jobId == SyncJobs.FLUSH_JOB && opened?.state?.value?.isEnabled == true
            jobFinished(params, retry)
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        val foreground = ProcessLifecycleOwner.get().lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.STARTED)
        if (!foreground) sync?.cancelCycle()
        running.remove(params.jobId)?.cancel()
        return params.jobId == SyncJobs.FLUSH_JOB
    }

    override fun onDestroy() {
        scope.coroutineContext[Job]?.cancel()
        super.onDestroy()
    }

    companion object {
        private const val OPEN_TIMEOUT_MS = 30_000L
        private const val BACKGROUND_DEADLINE_MS = 90_000u
    }
}
