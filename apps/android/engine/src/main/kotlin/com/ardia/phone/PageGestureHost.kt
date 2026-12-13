package com.ardia.phone

import android.content.Context
import android.util.Log
import android.view.HapticFeedbackConstants

object PhoneLab {
    val isOn: Boolean = false
}

object HapticChoices {
    private const val GESTURE_THRESHOLD_LEVEL = 34
    private const val CONFIRM_LEVEL = 30

    fun constantFor(event: String, sdk: Int): Int? = when (event) {
        "thresholdArm" -> when {
            sdk >= GESTURE_THRESHOLD_LEVEL -> HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE
            sdk >= CONFIRM_LEVEL -> HapticFeedbackConstants.CONTEXT_CLICK
            else -> HapticFeedbackConstants.VIRTUAL_KEY
        }
        "thresholdDisarm" -> if (sdk >= GESTURE_THRESHOLD_LEVEL) HapticFeedbackConstants.GESTURE_THRESHOLD_DEACTIVATE else HapticFeedbackConstants.CLOCK_TICK
        "land" -> if (sdk >= CONFIRM_LEVEL) HapticFeedbackConstants.GESTURE_END else HapticFeedbackConstants.VIRTUAL_KEY
        "lift" -> HapticFeedbackConstants.LONG_PRESS
        else -> null
    }
}

object PendingCounts {
    fun counter(app: Context, field: String): () -> Unit = { Log.i("ArdiaGestures", field) }
}
