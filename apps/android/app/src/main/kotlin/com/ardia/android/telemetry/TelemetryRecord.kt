package com.ardia.android.telemetry

sealed interface FieldValue {
    data class Text(val value: String) : FieldValue
    data class Count(val value: Long) : FieldValue
    data class Flag(val value: Boolean) : FieldValue
}

data class TelemetryRecord(val uuid: String, val event: String, val distinctId: String, val atMs: Long, val properties: Map<String, FieldValue>)

sealed interface PhoneEvent {
    val name: String
    val props: Map<String, FieldValue>

    data class SharingTurnedOn(val source: SharingSource) : PhoneEvent {
        override val name: String = "sharing_turned_on"
        override val props: Map<String, FieldValue> get() = mapOf("source" to FieldValue.Text(source.wire))
    }

    data class AppLaunched(val previous: PreviousSession, val legacyImport: LegacyImport = LegacyImport.None) : PhoneEvent {
        override val name: String = "app_launched"
        override val props: Map<String, FieldValue> get() = mapOf(
            "previous_session" to FieldValue.Text(previous.wire),
            "legacy_import" to FieldValue.Text(legacyImport.wire),
        )
    }

    data class PerfLaunch(val launchMs: Long) : PhoneEvent {
        override val name: String = "perf_launch"
        override val props: Map<String, FieldValue> get() = mapOf("launch_ms" to FieldValue.Count(launchMs))
    }

    data class UsageCounts(val counts: Map<Counted, Long>) : PhoneEvent {
        override val name: String = "usage_counts"
        override val props: Map<String, FieldValue> get() = Counted.entries.associate { it.wire to FieldValue.Count(counts[it] ?: 0L) }
    }

    data class AppCrashed(val report: CrashReport) : PhoneEvent {
        override val name: String = if (report.reason == CrashReason.LowMemory && report.foreground == Foreground.No) {
            "app_background_evicted"
        } else {
            "app_crashed"
        }
        override val props: Map<String, FieldValue> get() = mapOf(
            "kind" to FieldValue.Text(report.kind.wire),
            "reason" to FieldValue.Text(report.reason.wire),
            "foreground" to FieldValue.Text(report.foreground.wire),
            "ago" to FieldValue.Text(report.age.wire),
        )
    }
}

object TelemetrySchema {
    const val MAX_COUNT = 1_000_000L
    const val MAX_MS = 600_000L

    private val uuid = Regex("^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    private val version = Regex("^\\d{1,4}(\\.\\d{1,4}){0,3}(-[a-z]+\\.\\d{1,4})?$")
    private val leadingVersion = Regex("^\\d{1,4}(\\.\\d{1,4}){0,2}")

    fun isInstallId(value: String?): Boolean = value != null && uuid.matches(value)

    fun appVersionOf(raw: String?): String = raw?.trim()?.takeIf { version.matches(it) } ?: "0"

    fun osVersionOf(raw: String?): String {
        val text = raw?.trim().orEmpty()
        return if (version.matches(text)) text else leadingVersion.find(text)?.value ?: "0"
    }

    fun context(device: DeviceFacts, sessionId: String): Map<String, FieldValue> = linkedMapOf(
        "\$lib" to FieldValue.Text(PHONE_LIB),
        "\$lib_version" to FieldValue.Text("1"),
        "\$app_name" to FieldValue.Text("Ardia"),
        "app" to FieldValue.Text("phone"),
        "platform" to FieldValue.Text("android"),
        "\$app_version" to FieldValue.Text(device.appVersion),
        "\$os" to FieldValue.Text("Android"),
        "\$os_version" to FieldValue.Text(device.osVersion),
        "\$environment" to FieldValue.Text(device.environment.wire),
        "\$process_person_profile" to FieldValue.Flag(false),
        "\$geoip_disable" to FieldValue.Flag(true),
        "\$session_id" to FieldValue.Text(sessionId),
    )

    fun resource(device: DeviceFacts): Map<String, FieldValue> = linkedMapOf(
        "service.name" to FieldValue.Text(PHONE_SERVICE),
        "service.version" to FieldValue.Text(device.appVersion),
        "deployment.environment" to FieldValue.Text(if (device.environment == Environment.Production) "production" else "development"),
        "os.type" to FieldValue.Text("android"),
        "os.version" to FieldValue.Text(device.osVersion),
    )

    fun build(event: PhoneEvent, uuid: String, installId: String, sessionId: String, device: DeviceFacts, atMs: Long): TelemetryRecord =
        TelemetryRecord(uuid, event.name, installId, atMs, context(device, sessionId) + event.props)

    fun problems(record: TelemetryRecord): List<String> {
        val found = mutableListOf<String>()
        if (!uuid.matches(record.uuid)) found += "uuid"
        if (!uuid.matches(record.distinctId)) found += "distinct_id"
        if (record.atMs <= 0L) found += "timestamp"
        val session = (record.properties["\$session_id"] as? FieldValue.Text)?.value
        if (session == null || !uuid.matches(session)) found += "\$session_id"
        val appVersion = (record.properties["\$app_version"] as? FieldValue.Text)?.value
        if (appVersion == null || !version.matches(appVersion)) found += "\$app_version"
        val osVersion = (record.properties["\$os_version"] as? FieldValue.Text)?.value
        if (osVersion == null || !version.matches(osVersion)) found += "\$os_version"
        for ((key, value) in record.properties) {
            when (value) {
                is FieldValue.Count -> {
                    val most = if (key.endsWith("_ms")) MAX_MS else MAX_COUNT
                    if (value.value < 0L || value.value > most) found += "$key: out of range"
                }
                is FieldValue.Text -> if (value.value.length > 64) found += "$key: too long"
                is FieldValue.Flag -> Unit
            }
        }
        return found
    }
}
