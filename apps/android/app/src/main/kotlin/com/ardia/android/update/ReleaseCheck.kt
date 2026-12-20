package com.ardia.android.update

import java.time.Instant
import java.time.LocalDateTime
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

data class OfferedRelease(val version: String, val downloadUrl: String, val checksumUrl: String, val sha256: String?)

data class DownloadRequest(val url: String, val checksumUrl: String, val fileName: String, val title: String, val version: AndroidRelease, val sha256: String?)

class JsonBody(val value: Any?)

sealed interface GitHubJsonAnswer {
    class Json(val body: Any?) : GitHubJsonAnswer
    data object Missing : GitHubJsonAnswer
    data class Refused(val retryAt: Long?) : GitHubJsonAnswer
    data object Unreachable : GitHubJsonAnswer
}

sealed interface ChecksumAnswer {
    data class Text(val text: String) : ChecksumAnswer
    data object Missing : ChecksumAnswer
    data object Unreachable : ChecksumAnswer
}

sealed interface ChecksumVerdict {
    data class Verified(val sha256: String) : ChecksumVerdict
    data object Refused : ChecksumVerdict
    data object Unverified : ChecksumVerdict
}

sealed interface UpdateCheckResult {
    val unpublished: List<String>

    data class Available(val offer: OfferedRelease, override val unpublished: List<String>) : UpdateCheckResult
    data class Current(override val unpublished: List<String>) : UpdateCheckResult
    data class Incomplete(override val unpublished: List<String>) : UpdateCheckResult
    data class Failed(val answered: Boolean, val retryAt: Long?, override val unpublished: List<String>) : UpdateCheckResult
}

enum class UpdateStatus { Idle, Checking, Current, Available, Incomplete, Failed }

enum class UpdateHandoff { Downloading, Verifying, Ready, NeedsPermission, Installing, Failed, Refused, Unchecked, Unprepared, InstallFailed, Browser, Unavailable }

enum class UpdateRowAction { Check, Download, Install, Permission, Copy, None }

data class UpdateRow(val title: String, val detail: String?, val actionLabel: String?, val action: UpdateRowAction)

sealed interface HandOffResult {
    data class Downloading(val id: String) : HandOffResult
    data object Browser : HandOffResult
    data object Unavailable : HandOffResult
}

enum class DownloadProgress { Downloading, Ready, Failed, Gone }

enum class InstallOutcome { Installing, NeedsPermission, Gone, Refused, Failed }

enum class VerifyOutcome { Verified, Refused, Gone, CopyFailed, Failed }

data class InstallStatus(val kind: String, val status: String, val session: String, val download: String)

data class CommittedInstall(val version: String, val session: String)

data class UpdateDownloadRecord(val version: String, val id: String, val offer: OfferedRelease)

object ReleaseCheck {
    const val RELEASE_REPO = "ardia-browser/ardia"
    const val RELEASE_TAG_PREFIX = "android-v"
    const val UPDATE_CHECK_EVERY_MS = 6 * 60 * 60 * 1000L
    const val UPDATE_RETRY_INCOMPLETE_MS = 10 * 60 * 1000L
    const val UPDATE_RETRY_FAILED_MS = 30 * 60 * 1000L
    const val UPDATE_CHECK_LONGEST_WAIT_MS = 24 * 60 * 60 * 1000L
    const val UPDATE_RETRY_SOONEST_MS = 60 * 1000L
    const val UNPUBLISHED_REMEMBERED_MS = 6 * 60 * 60 * 1000L
    const val UPDATE_CHECK_TIMEOUT_MS = 10_000L
    const val UPDATE_CHECKSUM_TIMEOUT_MS = 30_000L
    const val UPDATE_CHECKSUM_WITH_DIGEST_TIMEOUT_MS = 10_000L
    const val MAX_RELEASE_LOOKUPS = 3
    const val MAX_GITHUB_BODY_CHARS = 1_000_000
    const val MAX_CHECKSUM_CHARS = 512

    private const val MAX_TAG_REFS = 2_000
    private const val MAX_ASSETS = 50
    private const val MAX_REMEMBERED = 50
    private const val MAX_OFFERED = 20
    private const val MAX_SAFE_INTEGER = 9_007_199_254_740_991L
    private val TAG_REF = Regex("refs/tags/android-v([0-9A-Za-z.-]{1,40})")
    private val ISO_TIME = Regex("([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2})(?:\\.[0-9]{1,3})?Z")
    private val APK_URL = Regex("https://github\\.com/ardia-browser/ardia/releases/download/android-v([0-9A-Za-z.-]{1,40})/Ardia-([0-9A-Za-z.-]{1,40})\\.apk")
    private val SHA256 = Regex("[0-9a-f]{64}")
    private val ASSET_DIGEST = Regex("sha256:([0-9a-f]{64})")
    private val CHECKSUM_LINE = Regex("([0-9a-f]{64}) [ *]([0-9A-Za-z.-]{1,60})(?:\\r?\\n)?")
    private val DOWNLOAD_ID = Regex("[1-9][0-9]{0,18}")
    private val SESSION_ID = Regex("[0-9]{1,10}")
    private val DOWNLOAD_TAG = Regex("[0-9]{1,19}")
    private val CHECK_AT = Regex("[0-9]{1,16}")
    private val SECONDS = Regex("[0-9]{1,6}")
    private val RESET = Regex("[0-9]{1,12}")

    fun offeredOnChannel(installed: ReleaseChannel, candidate: AndroidRelease) = installed == ReleaseChannel.Nightly || candidate.channel == ReleaseChannel.Stable

    fun installedReleaseVersion(releaseVersion: String?, isDebug: Boolean, selfUpdateEnabled: Boolean = true): AndroidRelease? =
        if (isDebug || !selfUpdateEnabled) null else AndroidRelease.parse(releaseVersion)

    fun releaseTag(version: AndroidRelease) = "$RELEASE_TAG_PREFIX${version.text}"

    fun apkName(version: AndroidRelease) = "Ardia-${version.text}.apk"

    fun apkDownloadUrl(version: AndroidRelease) = "https://github.com/$RELEASE_REPO/releases/download/${releaseTag(version)}/${apkName(version)}"

    fun apkChecksumUrl(version: AndroidRelease) = "${apkDownloadUrl(version)}.sha256"

    fun releasePageUrl(version: AndroidRelease) = "https://github.com/$RELEASE_REPO/releases/tag/${releaseTag(version)}"

    fun releaseTagsUrl() = "https://api.github.com/repos/$RELEASE_REPO/git/matching-refs/tags/$RELEASE_TAG_PREFIX"

    fun releaseLookupUrl(version: AndroidRelease) = "https://api.github.com/repos/$RELEASE_REPO/releases/tags/${releaseTag(version)}"

    fun readGitHubJson(text: String?): JsonBody? {
        if (text.isNullOrEmpty() || text.length > MAX_GITHUB_BODY_CHARS) return null
        return try {
            val tokens = JSONTokener(text)
            val value = tokens.nextValue()
            if (tokens.nextClean() != 0.toChar()) return null
            JsonBody(if (value == JSONObject.NULL) null else value)
        } catch (failure: Exception) {
            null
        }
    }

    private fun JSONArray.firstItems(limit: Int): List<Any?> = (0 until minOf(length(), limit)).map { opt(it) }

    private fun JSONObject.text(key: String): String? = opt(key) as? String

    fun newerTaggedVersions(body: Any?, installed: AndroidRelease): List<AndroidRelease> {
        if (body !is JSONArray) return emptyList()
        val found = LinkedHashMap<Long, AndroidRelease>()
        for (entry in body.firstItems(MAX_TAG_REFS)) {
            if (entry !is JSONObject) continue
            val ref = entry.text("ref") ?: continue
            val version = TAG_REF.matchEntire(ref)?.let { AndroidRelease.parse(it.groupValues[1]) } ?: continue
            if (!offeredOnChannel(installed.channel, version) || version <= installed) continue
            found[version.code] = version
        }
        return found.values.sortedDescending()
    }

    fun releaseOfDownloadUrl(url: Any?): AndroidRelease? {
        if (url !is String || url.length > 300) return null
        val match = APK_URL.matchEntire(url) ?: return null
        val version = AndroidRelease.parse(match.groupValues[1]) ?: return null
        return version.takeIf { match.groupValues[2] == it.text && apkDownloadUrl(it) == url }
    }

    fun isReleaseDownloadUrl(url: Any?): Boolean = releaseOfDownloadUrl(url) != null

    fun updateDownloadRequest(offer: OfferedRelease?): DownloadRequest? {
        if (offer == null) return null
        val version = releaseOfDownloadUrl(offer.downloadUrl) ?: return null
        if (offer.version != version.text || offer.checksumUrl != apkChecksumUrl(version)) return null
        val sha256 = offer.sha256?.takeIf { SHA256.matches(it) }
        return DownloadRequest(apkDownloadUrl(version), apkChecksumUrl(version), apkName(version), "Ardia ${version.text}", version, sha256)
    }

    fun assetDigest(value: Any?): String? = (value as? String)?.let { ASSET_DIGEST.matchEntire(it)?.groupValues?.get(1) }

    fun checksumVerdict(answer: ChecksumAnswer, version: AndroidRelease, apiDigest: String?): ChecksumVerdict {
        val digest = apiDigest?.takeIf { SHA256.matches(it) }
        return when (answer) {
            ChecksumAnswer.Unreachable -> if (digest != null) ChecksumVerdict.Verified(digest) else ChecksumVerdict.Unverified
            ChecksumAnswer.Missing -> ChecksumVerdict.Refused
            is ChecksumAnswer.Text -> {
                val fromFile = parseReleaseChecksum(answer.text, version)
                if (fromFile == null || (digest != null && digest != fromFile)) ChecksumVerdict.Refused else ChecksumVerdict.Verified(fromFile)
            }
        }
    }

    fun parseReleaseChecksum(text: Any?, version: AndroidRelease): String? {
        if (text !is String || text.length > MAX_CHECKSUM_CHARS) return null
        val match = CHECKSUM_LINE.matchEntire(text) ?: return null
        return match.groupValues[1].takeIf { match.groupValues[2] == apkName(version) }
    }

    fun isPublishedTime(value: Any?): Boolean {
        if (value !is String) return false
        val match = ISO_TIME.matchEntire(value) ?: return false
        return runCatching { LocalDateTime.parse(match.groupValues[1], DateTimeFormatter.ISO_LOCAL_DATE_TIME) }.isSuccess
    }

    fun publishedRelease(body: Any?, version: AndroidRelease): OfferedRelease? {
        if (body !is JSONObject) return null
        if (body.opt("draft") != false || body.opt("tag_name") != releaseTag(version) || !isPublishedTime(body.opt("published_at"))) return null
        val assets = body.opt("assets") as? JSONArray ?: return null
        val expectedUrl = apkDownloadUrl(version)
        fun uploaded(name: String, url: String): JSONObject? = assets.firstItems(MAX_ASSETS).firstOrNull { asset ->
            asset is JSONObject && asset.opt("name") == name && asset.opt("state") == "uploaded" && asset.opt("browser_download_url") == url
        } as JSONObject?
        val apk = uploaded(apkName(version), expectedUrl) ?: return null
        if (uploaded("${apkName(version)}.sha256", apkChecksumUrl(version)) == null || !isReleaseDownloadUrl(expectedUrl)) return null
        return OfferedRelease(version.text, expectedUrl, apkChecksumUrl(version), assetDigest(apk.opt("digest")))
    }

    private fun safeInteger(value: Any?): Long? = when (value) {
        is Int -> value.toLong()
        is Long -> value.takeIf { it in -MAX_SAFE_INTEGER..MAX_SAFE_INTEGER }
        is Double -> value.takeIf { it == Math.floor(it) && Math.abs(it) <= MAX_SAFE_INTEGER }?.toLong()
        else -> null
    }

    private fun keptUnpublished(entries: Map<String, Long>, now: Long): Map<String, Long> =
        entries.filter { (version, at) -> AndroidRelease.parse(version) != null && at <= now + UPDATE_RETRY_SOONEST_MS && now - at < UNPUBLISHED_REMEMBERED_MS }
            .entries.sortedByDescending { it.value }.take(MAX_REMEMBERED).associateTo(LinkedHashMap()) { it.key to it.value }

    fun parseUnpublished(text: String?, now: Long): Map<String, Long> {
        val body = readGitHubJson(text)?.value as? JSONObject ?: return emptyMap()
        val entries = LinkedHashMap<String, Long>()
        for (key in body.keys()) entries[key] = safeInteger(body.opt(key)) ?: continue
        return keptUnpublished(entries, now)
    }

    fun rememberUnpublished(memo: Map<String, Long>, versions: List<String>, now: Long): Map<String, Long> {
        val next = LinkedHashMap(memo)
        for (version in versions) if (AndroidRelease.parse(version) != null) next[version] = now
        return keptUnpublished(next, now)
    }

    fun unpublishedText(memo: Map<String, Long>): String = JSONObject().apply { memo.forEach { (version, at) -> put(version, at) } }.toString()

    fun parseOfferedVersions(text: String?): List<String> {
        val body = readGitHubJson(text)?.value as? JSONArray ?: return emptyList()
        return body.firstItems(body.length()).filterIsInstance<String>().filter { AndroidRelease.parse(it) != null }.distinct().takeLast(MAX_OFFERED)
    }

    fun offeredText(offered: List<String>): String = JSONArray(offered).toString()

    fun withOfferedVersion(offered: List<String>, version: String): List<String> = (offered.filter { it != version } + version).takeLast(MAX_OFFERED)

    suspend fun findUpdate(installed: AndroidRelease, fetchJson: suspend (String) -> GitHubJsonAnswer, known: Map<String, Long> = emptyMap()): UpdateCheckResult {
        val unpublished = mutableListOf<String>()
        val tags = fetchJson(releaseTagsUrl())
        if (tags !is GitHubJsonAnswer.Json) return UpdateCheckResult.Failed(tags != GitHubJsonAnswer.Unreachable, (tags as? GitHubJsonAnswer.Refused)?.retryAt, unpublished)
        if (tags.body !is JSONArray) return UpdateCheckResult.Failed(true, null, unpublished)
        val candidates = newerTaggedVersions(tags.body, installed).filter { !known.containsKey(it.text) }
        var lookups = 0
        for (candidate in candidates) {
            if (lookups == MAX_RELEASE_LOOKUPS) return UpdateCheckResult.Incomplete(unpublished)
            lookups += 1
            val release = fetchJson(releaseLookupUrl(candidate))
            if (release == GitHubJsonAnswer.Missing) {
                unpublished += candidate.text
                continue
            }
            if (release !is GitHubJsonAnswer.Json) return UpdateCheckResult.Failed(release != GitHubJsonAnswer.Unreachable, (release as? GitHubJsonAnswer.Refused)?.retryAt, unpublished)
            val offer = publishedRelease(release.body, candidate)
            if (offer != null) return UpdateCheckResult.Available(offer, unpublished)
            unpublished += candidate.text
        }
        return UpdateCheckResult.Current(unpublished)
    }

    fun retryAtFrom(status: Int, header: (String) -> String?, now: Long): Long? {
        val retryAfter = header("retry-after")?.trim().orEmpty()
        if (SECONDS.matches(retryAfter)) return now + retryAfter.toLong() * 1000
        if (retryAfter.isNotEmpty()) {
            runCatching { ZonedDateTime.parse(retryAfter, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli() }.getOrNull()?.let { return it }
            runCatching { Instant.parse(retryAfter).toEpochMilli() }.getOrNull()?.let { return it }
        }
        val reset = header("x-ratelimit-reset")?.trim().orEmpty()
        if ((status == 403 || status == 429) && header("x-ratelimit-remaining")?.trim() == "0" && RESET.matches(reset)) return reset.toLong() * 1000
        return null
    }

    fun nextCheckAt(result: UpdateCheckResult, now: Long): Long? = when (result) {
        is UpdateCheckResult.Available, is UpdateCheckResult.Current -> now + UPDATE_CHECK_EVERY_MS
        is UpdateCheckResult.Incomplete -> now + UPDATE_RETRY_INCOMPLETE_MS
        is UpdateCheckResult.Failed -> when {
            !result.answered -> null
            result.retryAt == null -> now + UPDATE_RETRY_FAILED_MS
            else -> minOf(now + UPDATE_CHECK_LONGEST_WAIT_MS, maxOf(now + UPDATE_RETRY_SOONEST_MS, result.retryAt))
        }
    }

    fun parseCheckAt(text: String?): Long? {
        if (text == null || !CHECK_AT.matches(text)) return null
        return text.toLong().takeIf { it in 1..MAX_SAFE_INTEGER }
    }

    fun dueForUpdateCheck(now: Long, nextAt: Long?): Boolean {
        if (nextAt == null) return true
        if (nextAt - now > UPDATE_CHECK_LONGEST_WAIT_MS) return true
        return now >= nextAt
    }

    fun updateReadyMessage(offer: OfferedRelease) = "Ardia ${offer.version} is ready to install"

    private const val TRY_AGAIN = "Try again"

    fun progressDetail(progress: Double?): String? = progress?.takeIf { it.isFinite() && it >= 0.0 && it <= 1.0 }?.let { "${Math.floor(it * 100).toInt()}%" }

    fun updateRow(status: UpdateStatus, offer: OfferedRelease?, handoff: UpdateHandoff?, progress: Double? = null): UpdateRow {
        if (offer != null && status != UpdateStatus.Current) {
            val v = offer.version
            return when (handoff) {
                UpdateHandoff.Downloading -> UpdateRow("Downloading Ardia $v…", progressDetail(progress), null, UpdateRowAction.None)
                UpdateHandoff.Verifying -> UpdateRow("Checking Ardia $v…", null, null, UpdateRowAction.None)
                UpdateHandoff.Ready -> UpdateRow(updateReadyMessage(offer), null, "Install", UpdateRowAction.Install)
                UpdateHandoff.Installing -> UpdateRow(updateReadyMessage(offer), "Confirm in Android’s installer.", null, UpdateRowAction.None)
                UpdateHandoff.NeedsPermission -> UpdateRow("Allow Ardia to install apps", null, "Open settings", UpdateRowAction.Permission)
                UpdateHandoff.Failed -> UpdateRow("The download didn’t finish", null, TRY_AGAIN, UpdateRowAction.Download)
                UpdateHandoff.Refused -> UpdateRow("The download didn’t match the release", null, TRY_AGAIN, UpdateRowAction.Download)
                UpdateHandoff.Unchecked -> UpdateRow("Couldn’t check the download", null, TRY_AGAIN, UpdateRowAction.Install)
                UpdateHandoff.Unprepared -> UpdateRow("Couldn’t prepare the update", null, TRY_AGAIN, UpdateRowAction.Install)
                UpdateHandoff.InstallFailed -> UpdateRow("Couldn’t install the update", null, TRY_AGAIN, UpdateRowAction.Install)
                UpdateHandoff.Unavailable -> UpdateRow("Couldn’t start the download", null, "Copy link", UpdateRowAction.Copy)
                else -> UpdateRow("Ardia $v is available", null, "Download", UpdateRowAction.Download)
            }
        }
        return when (status) {
            UpdateStatus.Checking -> UpdateRow("Checking for updates…", null, null, UpdateRowAction.None)
            UpdateStatus.Current -> UpdateRow("Ardia is up to date", null, "Check", UpdateRowAction.Check)
            UpdateStatus.Incomplete, UpdateStatus.Failed -> UpdateRow("Couldn’t check for updates", null, TRY_AGAIN, UpdateRowAction.Check)
            else -> UpdateRow("Check for updates", null, null, UpdateRowAction.Check)
        }
    }

    fun updateDotShown(status: UpdateStatus, offer: OfferedRelease?, seenVersion: String?) = offer != null && status != UpdateStatus.Current && offer.version != seenVersion

    fun handOffResultOf(value: Map<String, Any?>?): HandOffResult {
        val id = value?.get("id")
        if (value?.get("handoff") == "notifications" && id is String && DOWNLOAD_ID.matches(id)) return HandOffResult.Downloading(id)
        if (value?.get("handoff") == "browser") return HandOffResult.Browser
        return HandOffResult.Unavailable
    }

    fun downloadProgressOf(value: Any?): DownloadProgress = when (value) {
        "pending", "running", "paused" -> DownloadProgress.Downloading
        "successful" -> DownloadProgress.Ready
        "failed" -> DownloadProgress.Failed
        else -> DownloadProgress.Gone
    }

    fun installOutcomeOf(value: Any?): InstallOutcome = when ((value as? Map<*, *>)?.get("result") ?: value) {
        "committed" -> InstallOutcome.Installing
        "needs_permission" -> InstallOutcome.NeedsPermission
        "gone" -> InstallOutcome.Gone
        "refused", "mismatch" -> InstallOutcome.Refused
        else -> InstallOutcome.Failed
    }

    fun installSessionOf(value: Any?): String? {
        val map = value as? Map<*, *> ?: return null
        val session = map["session"]
        return session.takeIf { map["result"] == "committed" && it is String && SESSION_ID.matches(it) } as String?
    }

    fun installStatusOf(value: Any?): InstallStatus? {
        val map = value as? Map<*, *> ?: return null
        val kind = (map["kind"] as? String)?.takeIf { it == "update" || it == "file" }
        val status = (map["status"] as? String)?.takeIf { it in setOf("confirming", "needs_confirmation", "success", "aborted", "failure") }
        val session = (map["session"] as? String)?.takeIf { SESSION_ID.matches(it) }
        val download = (map["download"] as? String)?.takeIf { DOWNLOAD_TAG.matches(it) }
        return if (kind != null && status != null && session != null && download != null) InstallStatus(kind, status, session, download) else null
    }

    fun isStaleDownloading(downloadId: String, handoff: UpdateHandoff?, verifyingId: String?, verifiedId: String?, installingDownloadId: String?): Boolean {
        if (verifyingId == downloadId || verifiedId == downloadId || installingDownloadId == downloadId) return true
        return handoff in setOf(
            UpdateHandoff.Verifying,
            UpdateHandoff.Ready,
            UpdateHandoff.Installing,
            UpdateHandoff.NeedsPermission,
            UpdateHandoff.Unchecked,
            UpdateHandoff.Unprepared,
            UpdateHandoff.InstallFailed,
        )
    }

    fun parseCommittedInstall(text: String?): CommittedInstall? {
        val body = readGitHubJson(text)?.value as? JSONObject ?: return null
        val session = body.opt("session") as? String ?: return null
        val version = body.opt("version") as? String ?: return null
        if (!SESSION_ID.matches(session) || AndroidRelease.parse(version) == null) return null
        return CommittedInstall(version, session)
    }

    fun committedInstallText(version: String, session: String): String = JSONObject().put("version", version).put("session", session).toString()

    fun verifyOutcomeOf(value: Any?): VerifyOutcome = when (value) {
        "verified" -> VerifyOutcome.Verified
        "gone" -> VerifyOutcome.Gone
        "copy_failed" -> VerifyOutcome.CopyFailed
        "mismatch" -> VerifyOutcome.Refused
        else -> VerifyOutcome.Failed
    }

    fun parseDownloadRecord(text: String?): UpdateDownloadRecord? {
        val body = readGitHubJson(text)?.value as? JSONObject ?: return null
        val id = body.opt("id") as? String ?: return null
        val offer = body.opt("offer") as? JSONObject ?: return null
        if (!DOWNLOAD_ID.matches(id)) return null
        val stored = OfferedRelease(offer.opt("version") as? String ?: return null, offer.opt("downloadUrl") as? String ?: return null, offer.opt("checksumUrl") as? String ?: return null, offer.opt("sha256") as? String)
        val request = updateDownloadRequest(stored) ?: return null
        return UpdateDownloadRecord(request.version.text, id, OfferedRelease(request.version.text, request.url, request.checksumUrl, request.sha256))
    }

    fun downloadRecordText(offer: OfferedRelease, id: String): String = JSONObject()
        .put("id", id)
        .put("offer", JSONObject().put("version", offer.version).put("downloadUrl", offer.downloadUrl).put("checksumUrl", offer.checksumUrl).put("sha256", offer.sha256 ?: JSONObject.NULL))
        .toString()

    fun downloadOutlivedBy(record: UpdateDownloadRecord, installed: AndroidRelease): Boolean {
        val version = AndroidRelease.parse(record.version) ?: return true
        return version <= installed
    }
}
