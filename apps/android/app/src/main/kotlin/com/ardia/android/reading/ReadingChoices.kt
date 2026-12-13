package com.ardia.android.reading

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class SummaryWriterChoice(val raw: String) {
    OnDevice("on_device"),
    ChatGPT("chatgpt"),
    ;

    companion object {
        fun of(raw: String?): SummaryWriterChoice = entries.firstOrNull { it.raw == raw } ?: OnDevice
    }
}

interface ChoiceStore {
    fun flag(key: String, fallback: Boolean): Boolean
    fun text(key: String): String?
    fun number(key: String, fallback: Float): Float
    fun putFlag(key: String, value: Boolean)
    fun putText(key: String, value: String)
    fun putNumber(key: String, value: Float)
}

class SharedChoiceStore(context: Context, file: String = ReadingChoices.FILE) : ChoiceStore {
    private val preferences = context.applicationContext.getSharedPreferences(file, Context.MODE_PRIVATE)

    override fun flag(key: String, fallback: Boolean): Boolean = preferences.getBoolean(key, fallback)
    override fun text(key: String): String? = preferences.getString(key, null)
    override fun number(key: String, fallback: Float): Float = preferences.getFloat(key, fallback)
    override fun putFlag(key: String, value: Boolean) = preferences.edit().putBoolean(key, value).apply()
    override fun putText(key: String, value: String) = preferences.edit().putString(key, value).apply()
    override fun putNumber(key: String, value: Float) = preferences.edit().putFloat(key, value).apply()
}

class ReadingChoices(private val store: ChoiceStore) {
    constructor(context: Context) : this(SharedChoiceStore(context))

    private val summariesState = MutableStateFlow(store.flag(SUMMARIES, false))
    val summariesOn: StateFlow<Boolean> = summariesState.asStateFlow()

    private val writerState = MutableStateFlow(SummaryWriterChoice.of(store.text(WRITER)))
    val writer: StateFlow<SummaryWriterChoice> = writerState.asStateFlow()

    private val readerScaleState = MutableStateFlow(store.number(READER_SCALE, 1f).coerceIn(READER_SCALE_SMALLEST, READER_SCALE_LARGEST))
    val readerScale: StateFlow<Float> = readerScaleState.asStateFlow()

    var revision: Long = 0L
        private set

    fun turnSummaries(on: Boolean) {
        if (summariesState.value == on) return
        revision++
        summariesState.value = on
        store.putFlag(SUMMARIES, on)
    }

    fun chooseWriter(choice: SummaryWriterChoice) {
        if (writerState.value == choice) return
        revision++
        writerState.value = choice
        store.putText(WRITER, choice.raw)
    }

    fun stepReaderScale(larger: Boolean) {
        val next = (readerScaleState.value + if (larger) READER_SCALE_STEP else -READER_SCALE_STEP).coerceIn(READER_SCALE_SMALLEST, READER_SCALE_LARGEST)
        if (next == readerScaleState.value) return
        readerScaleState.value = next
        store.putNumber(READER_SCALE, next)
    }

    companion object {
        const val FILE = "ardia-page-summary"
        const val SUMMARIES = "enabled"
        const val WRITER = "provider"
        const val READER_SCALE = "readerScale"
        const val READER_SCALE_SMALLEST = 0.8f
        const val READER_SCALE_LARGEST = 1.8f
        const val READER_SCALE_STEP = 0.1f
    }
}
