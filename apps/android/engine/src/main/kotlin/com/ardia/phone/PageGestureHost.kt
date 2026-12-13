package com.ardia.phone

import android.content.Context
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
    const val AUTOFILL_FILLS_SUGGESTION = "autofill_fills_suggestion"
    const val AUTOFILL_FILLS_LIST = "autofill_fills_list"
    const val AUTOFILL_AUTH_CANCELLED = "autofill_auth_cancelled"
    const val AUTOFILL_AUTH_FAILED = "autofill_auth_failed"
    const val PASSWORDS_OPEN_FAILED = "passwords_open_failed"
    const val PASSWORDS_STORE_FAILED = "passwords_store_failed"
    const val PASSWORDS_SAVE_OFFERED = "passwords_save_offered"
    const val PASSWORDS_SAVED = "passwords_saved"
    const val PASSWORDS_UPDATED = "passwords_updated"
    const val PASSWORDS_SAVE_NEVER = "passwords_save_never"
    const val PASSWORDS_SAVE_FAILED = "passwords_save_failed"

    @Volatile
    var sink: ((field: String, by: Int, window: Long) -> Unit)? = null

    fun counter(app: Context, field: String): () -> Unit = { add(app, field, UsageConsent.window(app)) }

    fun add(context: Context, field: String, window: Long?, by: Int = 1) {
        if (window == null || by <= 0) return
        runCatching { sink?.invoke(field, by, window) }
    }
}
