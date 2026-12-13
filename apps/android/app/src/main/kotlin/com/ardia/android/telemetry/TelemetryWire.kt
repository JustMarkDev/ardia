package com.ardia.android.telemetry

enum class PostOutcome { Sent, Drop, Retry }

object TelemetryWire {
    fun outcome(status: Int): PostOutcome = when {
        status in 200..299 -> PostOutcome.Sent
        status == 400 || status == 413 -> PostOutcome.Drop
        else -> PostOutcome.Retry
    }

    fun logsRequest(resource: Map<String, FieldValue>, records: List<TelemetryRecord>): String = buildString {
        append("{\"resourceLogs\":[{\"resource\":{\"attributes\":")
        attributes(resource)
        append("},\"scopeLogs\":[{\"scope\":{\"name\":")
        string(EVENTS_SCOPE)
        append("},\"logRecords\":[")
        records.forEachIndexed { index, record ->
            if (index > 0) append(',')
            eventRecord(record)
        }
        append("]}]}]}")
    }

    private fun StringBuilder.eventRecord(record: TelemetryRecord) {
        append("{\"timeUnixNano\":")
        string("${record.atMs}000000")
        append(",\"severityNumber\":9,\"severityText\":\"INFO\",\"body\":{\"stringValue\":")
        string(record.event)
        append("},\"attributes\":")
        val ids = linkedMapOf<String, FieldValue>(
            "event" to FieldValue.Text(record.event),
            "uuid" to FieldValue.Text(record.uuid),
            "distinct_id" to FieldValue.Text(record.distinctId),
        )
        attributes(ids + record.properties)
        append('}')
    }

    private fun StringBuilder.attributes(values: Map<String, FieldValue>) {
        append('[')
        values.entries.forEachIndexed { index, (key, value) ->
            if (index > 0) append(',')
            append("{\"key\":")
            string(key)
            append(",\"value\":")
            when (value) {
                is FieldValue.Text -> {
                    append("{\"stringValue\":")
                    string(value.value)
                    append('}')
                }
                is FieldValue.Count -> {
                    append("{\"intValue\":")
                    string(value.value.toString())
                    append('}')
                }
                is FieldValue.Flag -> append("{\"boolValue\":${value.value}}")
            }
            append('}')
        }
        append(']')
    }

    private fun StringBuilder.string(text: String) {
        append('"')
        for (char in text) {
            when {
                char == '"' -> append("\\\"")
                char == '\\' -> append("\\\\")
                char == '\n' -> append("\\n")
                char == '\r' -> append("\\r")
                char == '\t' -> append("\\t")
                char < ' ' -> append("\\u").append(String.format("%04x", char.code))
                else -> append(char)
            }
        }
        append('"')
    }
}
