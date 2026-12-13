package com.ardia.android.talk

import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import android.view.textclassifier.TextClassificationManager
import android.view.textclassifier.TextLanguage
import androidx.core.content.ContextCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.ardia.research.ListeningOutput
import com.ardia.talk.Phonon
import com.ardia.talk.TalkAudioRoute
import com.ardia.talk.TalkSpeaker
import com.ardia.talk.TalkToMe
import com.ardia.talk.TalkToMeVoice
import com.ardia.talk.TalkVoiceDownload
import com.ardia.talk.TalkVoiceFolder
import com.ardia.talk.TalkVoiceHttp
import com.ardia.talk.TalkVoicePack
import java.io.File
import java.util.concurrent.Executors

class TalkToMeHost(context: Context, private val report: (name: String, fields: Map<String, Any?>) -> Unit) : TalkToMe.Seams {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "talk-to-me").apply { isDaemon = true } }
    private val prefs = app.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)
    private val audio = app.getSystemService(AudioManager::class.java)
    private val sensors = app.getSystemService(SensorManager::class.java)
    private val power = app.getSystemService(PowerManager::class.java)
    private val store = File(app.filesDir, STORE)
    private val downloads = File(app.filesDir, DOWNLOADS)
    private var focus: AudioFocusRequest? = null
    private var setMode = false
    private var noisy: BroadcastReceiver? = null
    private var sensorListener: SensorEventListener? = null
    private var screenOff: PowerManager.WakeLock? = null

    val voice = TalkToMeVoice(store, { TalkVoiceDownload(store, downloads, TalkVoiceHttp, TalkVoicePack.PINNED) }, object : TalkToMeVoice.Seams {
        override fun work(task: () -> Unit) = worker.execute(task)
        override fun main(task: () -> Unit) {
            main.post(task)
        }
        override fun now(): Long = SystemClock.elapsedRealtime()
        override fun count(name: String) = this@TalkToMeHost.count(name)
        override fun log(line: String) = this@TalkToMeHost.log(line)
    }, scratch = downloads)

    val talk = TalkToMe(this, voice)

    private val foreground = object : DefaultLifecycleObserver {
        override fun onStart(owner: LifecycleOwner) = talk.cameToForeground()
        override fun onStop(owner: LifecycleOwner) = talk.wentToBackground()
    }

    init {
        ProcessLifecycleOwner.get().lifecycle.addObserver(foreground)
        talk.refresh()
    }

    fun setOn(on: Boolean) {
        if (on == talk.isOn) return
        talk.setOn(on)
        report(ENABLED_EVENT, mapOf("on" to on))
    }

    override fun flag(key: String) = prefs.getBoolean(key, false)
    override fun text(key: String): String? = runCatching { prefs.getString(key, null) }.getOrNull()
    override fun save(key: String, value: Any) {
        prefs.edit().apply { if (value is Boolean) putBoolean(key, value) else putString(key, value.toString()) }.apply()
    }

    override fun loadSpeaker(voice: String, done: (Result<TalkToMe.Speaker>) -> Unit) {
        worker.execute {
            val lease = runCatching { TalkVoiceFolder.use(store) }.getOrNull()
            main.post {
                if (lease == null) return@post done(Result.failure(IllegalStateException("the voice isn't staged")))
                runCatching {
                    TalkSpeaker.load(lease.folder, voice) { result ->
                        lease.close()
                        done(result.map { SpeakerAdapter(it) })
                    }
                }.onFailure {
                    lease.close()
                    done(Result.failure(it))
                }
            }
        }
    }

    private val audioRoute = TalkAudioRoute(object : TalkAudioRoute.Port {
        override fun requestFocus(output: ListeningOutput, onChange: (TalkAudioRoute.FocusChange) -> Unit): Boolean {
            val manager = audio ?: return false
            val attributes = AudioAttributes.Builder()
                .setUsage(if (output == ListeningOutput.Earpiece) AudioAttributes.USAGE_VOICE_COMMUNICATION else AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .build()
            val request = AudioFocusRequest.Builder(if (output == ListeningOutput.Earpiece) AudioManager.AUDIOFOCUS_GAIN_TRANSIENT else AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
                .setAudioAttributes(attributes)
                .setOnAudioFocusChangeListener({ change -> onChange(focusChange(change)) }, main)
                .build()
            if (manager.requestAudioFocus(request) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
                log("TALKTOME audio route ${name(output)}: focus refused")
                count(ROUTE_FAILED)
                return false
            }
            focus = request
            return true
        }

        override fun abandonFocus() {
            focus?.let { audio?.abandonAudioFocusRequest(it) }
            focus = null
        }

        override fun toEarpiece(): Boolean {
            val manager = audio ?: return false
            val reached = earpiece(manager)
            if (!reached) {
                log("TALKTOME audio route earpiece: no earpiece")
                count(ROUTE_FAILED)
            }
            return reached
        }

        override fun leaveCommunication() {
            audio?.let { leaveCommunication(it) }
        }

        override fun watchUnplugging(on: Boolean) {
            if (on) listenForUnplugging() else stopListeningForUnplugging()
        }
    }) { talk.interrupted() }

    override fun route(output: ListeningOutput): Boolean = audioRoute.route(output)

    override fun releaseAudio() = audioRoute.release()

    private fun focusChange(change: Int): TalkAudioRoute.FocusChange = when (change) {
        AudioManager.AUDIOFOCUS_LOSS -> TalkAudioRoute.FocusChange.Loss
        AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> TalkAudioRoute.FocusChange.LossTransient
        AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> TalkAudioRoute.FocusChange.LossTransientCanDuck
        else -> TalkAudioRoute.FocusChange.Gain
    }

    @Suppress("DEPRECATION")
    private fun earpiece(manager: AudioManager): Boolean {
        manager.mode = AudioManager.MODE_IN_COMMUNICATION
        setMode = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val earpiece = manager.availableCommunicationDevices.firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE } ?: return false
            return manager.setCommunicationDevice(earpiece)
        }
        manager.isSpeakerphoneOn = false
        return manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS).any { it.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE }
    }

    private fun leaveCommunication(manager: AudioManager) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) manager.clearCommunicationDevice()
        if (setMode) manager.mode = AudioManager.MODE_NORMAL
        setMode = false
    }

    private fun stopListeningForUnplugging() {
        noisy?.let { runCatching { app.unregisterReceiver(it) } }
        noisy = null
    }

    private fun listenForUnplugging() {
        if (noisy != null) return
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                if (intent.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) talk.interrupted()
            }
        }
        noisy = receiver
        ContextCompat.registerReceiver(app, receiver, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), ContextCompat.RECEIVER_NOT_EXPORTED)
    }

    @SuppressLint("WakelockTimeout")
    override fun proximity(on: Boolean) {
        sensorListener?.let { sensors?.unregisterListener(it) }
        sensorListener = null
        screenOff?.let { if (it.isHeld) it.release(PowerManager.RELEASE_FLAG_WAIT_FOR_NO_PROXIMITY) }
        screenOff = null
        if (!on) return
        val manager = sensors ?: return
        val sensor = manager.getDefaultSensor(Sensor.TYPE_PROXIMITY) ?: return
        val listener = object : SensorEventListener {
            override fun onSensorChanged(event: SensorEvent) {
                val value = event.values.firstOrNull() ?: return
                talk.proximityChanged(value < sensor.maximumRange)
            }
            override fun onAccuracyChanged(sensor: Sensor, accuracy: Int) = Unit
        }
        manager.registerListener(listener, sensor, SensorManager.SENSOR_DELAY_NORMAL, main)
        sensorListener = listener
        if (power?.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK) == true) {
            screenOff = power.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "ardia:talk-to-me").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
    }

    override fun dominantLanguage(text: String, done: (String?) -> Unit) {
        worker.execute {
            val language = runCatching {
                val classifier = app.getSystemService(TextClassificationManager::class.java)?.textClassifier
                val result = classifier?.detectLanguage(TextLanguage.Request.Builder(text.take(LANGUAGE_SAMPLE)).build())
                if (result == null || result.localeHypothesisCount == 0) {
                    null
                } else {
                    val top = result.getLocale(0)
                    top.language.takeIf { result.getConfidenceScore(top) >= LANGUAGE_CONFIDENCE }
                }
            }.getOrNull()
            main.post { done(language) }
        }
    }

    override fun count(name: String) {
        if (name in COUNTS) report(COUNT_EVENT, mapOf("count" to name))
    }

    override fun log(line: String) {
        Log.i(TAG, line)
    }

    private fun name(output: ListeningOutput) = if (output == ListeningOutput.Earpiece) "earpiece" else "speaker"

    private class SpeakerAdapter(private val speaker: TalkSpeaker) : TalkToMe.Speaker {
        override var rate: Float
            get() = speaker.rate
            set(value) {
                speaker.rate = value
            }
        override val voice: String get() = speaker.voice
        override val isSpeaking: Boolean get() = speaker.isSpeaking
        override var onFinished: (() -> Unit)?
            get() = speaker.onFinished
            set(value) {
                speaker.onFinished = value
            }
        override var onProgress: ((Double) -> Unit)?
            get() = speaker.onProgress
            set(value) {
                speaker.onProgress = value
            }
        override var onFirstAudio: ((Long) -> Unit)?
            get() = speaker.onFirstAudio
            set(value) {
                speaker.onFirstAudio = value
            }
        override var onFailure: ((String) -> Unit)?
            get() = speaker.onFailure
            set(value) {
                speaker.onFailure = value
            }
        override fun play(blocks: List<String>) = speaker.play(blocks)
        override fun pause() = speaker.pause()
        override fun resume() = speaker.resume()
        override fun stop() = speaker.stop()
        override fun close() = speaker.close()
        override fun route(output: ListeningOutput) = speaker.route(if (output == ListeningOutput.Earpiece) TalkSpeaker.Output.Earpiece else TalkSpeaker.Output.Speaker)
        override fun setVoice(name: String, done: (Result<Unit>) -> Unit) = speaker.setVoice(name, done)
    }

    companion object {
        const val COUNT_EVENT = "talkToMe.count"
        const val ENABLED_EVENT = "talkToMe.enabled"
        private const val ROUTE_FAILED = "route_failed"
        private const val TAG = "TALKTOME"
        private const val PREFERENCES = "talk_to_me"
        private const val STORE = "talk-to-me"
        private const val DOWNLOADS = "talk-to-me-download"
        private const val LANGUAGE_SAMPLE = 4000
        private const val LANGUAGE_CONFIDENCE = 0.5f
        private val COUNTS = setOf("answers_read", "ear_listens", "voice_downloads", "download_failed", "failed", ROUTE_FAILED)

        fun engineProblem(): String? = runCatching { Phonon.problem }.getOrElse { it.message ?: "Phonon didn’t load" }
    }
}
