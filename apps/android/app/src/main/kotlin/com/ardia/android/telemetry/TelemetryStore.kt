package com.ardia.android.telemetry

import android.content.Context
import java.time.Instant
import java.time.ZoneOffset

interface TelemetryStore {
    fun read(key: String): String?

    fun write(key: String, value: String?)

    companion object {
        const val INSTALL_ID = "installId"
        const val DAILY = "daily"
        const val SESSION = "session"
        const val SHARING_SINCE = "sharingSince"
        const val EXITS_SEEN = "exitsSeen"
    }
}

class PreferencesTelemetryStore(context: Context) : TelemetryStore {
    private val preferences = (context.applicationContext ?: context).getSharedPreferences("ardia-native-telemetry", Context.MODE_PRIVATE)

    override fun read(key: String): String? = preferences.getString(key, null)

    override fun write(key: String, value: String?) {
        val edit = preferences.edit()
        if (value == null) edit.remove(key) else edit.putString(key, value)
        edit.apply()
    }
}

data class DailyCounts(val day: String, val counts: Map<Counted, Long>) {
    fun encode(): String = buildString {
        append("day=").append(day)
        for ((field, count) in counts) if (count > 0L) append(';').append(field.wire).append('=').append(count)
    }

    fun any(): Boolean = counts.values.any { it > 0L }

    data class Step(val state: DailyCounts, val due: DailyCounts?)

    companion object {
        private val dayPattern = Regex("^\\d{4}-\\d{2}-\\d{2}$")

        fun utcDay(atMs: Long): String = Instant.ofEpochMilli(atMs).atOffset(ZoneOffset.UTC).toLocalDate().toString()

        fun empty(day: String) = DailyCounts(day, emptyMap())

        fun parse(raw: String?): DailyCounts? {
            if (raw.isNullOrEmpty()) return null
            var day: String? = null
            val counts = mutableMapOf<Counted, Long>()
            for (part in raw.split(';')) {
                val key = part.substringBefore('=', "")
                val value = part.substringAfter('=', "")
                if (key == "day") {
                    day = value
                    continue
                }
                val field = Counted.ofWire(key) ?: continue
                val count = value.toLongOrNull()?.takeIf { it > 0L } ?: continue
                counts[field] = minOf(TelemetrySchema.MAX_COUNT, count)
            }
            val shown = day?.takeIf { dayPattern.matches(it) } ?: return null
            return DailyCounts(shown, counts)
        }

        fun rollOver(state: DailyCounts?, today: String): Step = when {
            state == null -> Step(empty(today), null)
            state.day >= today -> Step(state, null)
            else -> Step(empty(today), state.takeIf { it.any() })
        }

        fun counted(state: DailyCounts?, field: Counted, today: String, by: Long = 1L): Step {
            val rolled = rollOver(state, today)
            val next = minOf(TelemetrySchema.MAX_COUNT, (rolled.state.counts[field] ?: 0L) + by.coerceIn(0L, TelemetrySchema.MAX_COUNT))
            return Step(rolled.state.copy(counts = rolled.state.counts + (field to next)), rolled.due)
        }
    }
}
