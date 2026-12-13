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

enum class ReaderTheme(val raw: String) {
    Light("light"),
    Sepia("sepia"),
    Dark("dark"),
    ;

    companion object {
        fun of(raw: String?): ReaderTheme? = entries.firstOrNull { it.raw == raw }
    }
}

data class ReaderLook(val step: Int, val serif: Boolean, val theme: ReaderTheme?) {
    val bodySize: Float get() = BASE_SIZE * STEPS[clamp(step)]

    val isSmallest: Boolean get() = step <= 0

    val isLargest: Boolean get() = step >= STEPS.lastIndex

    fun shownTheme(systemDark: Boolean): ReaderTheme = theme ?: if (systemDark) ReaderTheme.Dark else ReaderTheme.Light

    companion object {
        val STEPS = listOf(0.8f, 0.9f, 1f, 1.12f, 1.25f, 1.4f, 1.6f)
        const val DEFAULT_STEP = 2
        const val BASE_SIZE = 19f
        const val WORDS_PER_MINUTE = 230.0
        const val TALLEST_LEAD = 0.75f

        fun clamp(step: Int): Int = step.coerceIn(0, STEPS.lastIndex)

        fun readingMinutes(wordCount: Int): Int = maxOf(1, Math.round(wordCount / WORDS_PER_MINUTE).toInt())

        fun source(siteName: String, byline: String?): String? = listOf(siteName, byline.orEmpty()).filter { it.isNotEmpty() }.joinToString(" · ").ifEmpty { null }

        fun leadAspect(width: Int, height: Int): Float? = if (width > 1 && height > 1) maxOf(width.toFloat() / height, TALLEST_LEAD) else null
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

    private val readerLookState = MutableStateFlow(
        ReaderLook(
            step = ReaderLook.clamp(store.number(READER_STEP, ReaderLook.DEFAULT_STEP.toFloat()).toInt()),
            serif = store.flag(READER_SERIF, true),
            theme = ReaderTheme.of(store.text(READER_THEME)),
        ),
    )
    val readerLook: StateFlow<ReaderLook> = readerLookState.asStateFlow()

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

    fun stepReader(larger: Boolean): Boolean {
        val current = readerLookState.value
        val next = ReaderLook.clamp(current.step + if (larger) 1 else -1)
        if (next == current.step) return false
        readerLookState.value = current.copy(step = next)
        store.putNumber(READER_STEP, next.toFloat())
        return true
    }

    fun chooseReaderSerif(serif: Boolean): Boolean {
        val current = readerLookState.value
        if (current.serif == serif) return false
        readerLookState.value = current.copy(serif = serif)
        store.putFlag(READER_SERIF, serif)
        return true
    }

    fun chooseReaderTheme(theme: ReaderTheme): Boolean {
        val current = readerLookState.value
        if (current.theme == theme) return false
        readerLookState.value = current.copy(theme = theme)
        store.putText(READER_THEME, theme.raw)
        return true
    }

    companion object {
        const val FILE = "ardia-page-summary"
        const val SUMMARIES = "enabled"
        const val WRITER = "provider"
        const val READER_STEP = "readerStep"
        const val READER_SERIF = "readerSerif"
        const val READER_THEME = "readerTheme"
    }
}
