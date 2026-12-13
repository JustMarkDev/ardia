package com.ardia.android.reading

import com.ardia.phone.OnDeviceWriter
import kotlinx.coroutines.flow.StateFlow

sealed interface ModelReadiness {
    data object Ready : ModelReadiness

    data class Missing(val reason: String, val telemetry: String?, val isMomentary: Boolean, val isDownloading: Boolean = false, val isOffered: Boolean = true) : ModelReadiness
}

interface OnDeviceModel {
    val name: String

    suspend fun readiness(): ModelReadiness

    suspend fun warmUp()

    suspend fun characterBudget(): Int

    suspend fun fit(instructions: String, characters: Int, prompt: (Int) -> String): String

    suspend fun stream(instructions: String, prompt: String, onText: (String) -> Unit)

    fun writingFailed(error: Exception?): ModelReadiness.Missing
}

class CloudFailure(message: String) : Exception(message)

interface CloudWriter {
    val isConnected: StateFlow<Boolean>

    suspend fun stream(instructions: String, prompt: String, onText: (String) -> Unit): String
}

object GeminiNano : OnDeviceModel {
    override val name: String = "Gemini Nano"

    override suspend fun readiness(): ModelReadiness = missing(OnDeviceWriter.availability()) ?: ModelReadiness.Ready

    override suspend fun warmUp() = OnDeviceWriter.prepare()

    override suspend fun characterBudget(): Int = OnDeviceWriter.characterBudget()

    override suspend fun fit(instructions: String, characters: Int, prompt: (Int) -> String): String = OnDeviceWriter.fit(instructions, characters, prompt)

    override suspend fun stream(instructions: String, prompt: String, onText: (String) -> Unit) = OnDeviceWriter.stream(instructions, prompt, onText)

    override fun writingFailed(error: Exception?): ModelReadiness.Missing =
        missing(OnDeviceWriter.Availability.ofWriting(error)) ?: ModelReadiness.Missing("$name couldn’t answer this one", "write_failed", isMomentary = true)

    private fun missing(availability: OnDeviceWriter.Availability): ModelReadiness.Missing? {
        if (availability == OnDeviceWriter.Availability.Available) return null
        return ModelReadiness.Missing(
            reason = availability.reason ?: "$name didn’t start",
            telemetry = availability.telemetry,
            isMomentary = availability.isMomentary,
            isDownloading = availability == OnDeviceWriter.Availability.Downloading,
            isOffered = availability != OnDeviceWriter.Availability.NotOffered,
        )
    }
}
