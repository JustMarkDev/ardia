package com.ardia.mobile.kit

import android.util.Log
import com.ardia.mobile.CoreLogger
import com.ardia.mobile.LogLevel

class LogcatCoreLogger(private val tag: String = "ArdiaCore") : CoreLogger {
    override fun log(level: LogLevel, code: String, count: Long?) {
        val message = if (count == null) code else "$code count=$count"
        when (level) {
            LogLevel.ERROR -> Log.e(tag, message)
            LogLevel.WARN -> Log.w(tag, message)
            LogLevel.INFO -> Log.i(tag, message)
            LogLevel.DEBUG -> Log.d(tag, message)
        }
    }
}
