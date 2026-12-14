package com.ardia.android.update

enum class ReleaseChannel { Stable, Nightly }

data class AndroidRelease(val text: String, val major: Int, val minor: Int, val patch: Int, val nightly: Int?, val code: Long, val channel: ReleaseChannel) : Comparable<AndroidRelease> {
    override fun compareTo(other: AndroidRelease): Int = code.compareTo(other.code)

    companion object {
        const val STABLE_SLOT = 999
        const val LAB_VERSION_CODE = 2L
        const val MAX_VERSION_CODE = 2_100_000_000L
        private const val NUMBER = "(0|[1-9][0-9]{0,8})"
        private val RELEASE = Regex("$NUMBER\\.$NUMBER\\.$NUMBER(?:-nightly\\.$NUMBER)?")

        private fun versionCode(major: Int, minor: Int, patch: Int, nightly: Int?): Long =
            major * 100_000_000L + minor * 1_000_000L + patch * 1_000L + (nightly ?: STABLE_SLOT)

        fun parse(text: Any?): AndroidRelease? {
            if (text !is String) return null
            val match = RELEASE.matchEntire(text) ?: return null
            val major = match.groupValues[1].toInt()
            val minor = match.groupValues[2].toInt()
            val patch = match.groupValues[3].toInt()
            val nightly = match.groupValues[4].takeIf { it.isNotEmpty() }?.toInt()
            if (major > 20 || minor > 99 || patch > 999) return null
            if (nightly != null && (nightly < 1 || nightly >= STABLE_SLOT)) return null
            val code = versionCode(major, minor, patch, nightly)
            if (code > MAX_VERSION_CODE || code <= LAB_VERSION_CODE) return null
            return AndroidRelease(text, major, minor, patch, nightly, code, if (nightly == null) ReleaseChannel.Stable else ReleaseChannel.Nightly)
        }
    }
}
