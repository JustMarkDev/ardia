package com.ardia.android.update

import com.ardia.phone.AppUpdateHandoff
import kotlinx.coroutines.test.runTest
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ReleaseCheckTest {
    private val now = 1_800_000_000_000L
    private val sha = "9f1eca24627f7475f34591c3738ca6b6418f08dec4929774d72158e7dfc1a5ca"
    private val hostile = listOf("", " ", "\n", "../", "javascript:alert(1)", "<script>", "\u0000", "%2e%2e", "１.0.3", "1.0.3‮", "x".repeat(400), "__proto__")

    private fun v(text: String) = requireNotNull(AndroidRelease.parse(text)) { text }

    private fun tags(vararg versions: String) = JSONArray(versions.map { JSONObject().put("ref", "refs/tags/android-v$it").put("object", JSONObject().put("type", "commit")) })

    private fun apkUrl(version: String) = "https://github.com/ardia-browser/ardia/releases/download/android-v$version/Ardia-$version.apk"

    private fun apk(version: String) = JSONObject().put("name", "Ardia-$version.apk").put("state", "uploaded").put("browser_download_url", apkUrl(version))

    private fun checksumAsset(version: String) = JSONObject().put("name", "Ardia-$version.apk.sha256").put("state", "uploaded").put("browser_download_url", "${apkUrl(version)}.sha256")

    private fun release(version: String, change: JSONObject.() -> Unit = {}) = JSONObject()
        .put("tag_name", "android-v$version")
        .put("draft", false)
        .put("prerelease", true)
        .put("published_at", "2026-11-26T01:00:00Z")
        .put("assets", JSONArray(listOf(checksumAsset(version), apk(version))))
        .apply(change)

    private fun offerOf(version: String) = OfferedRelease(version, apkUrl(version), "${apkUrl(version)}.sha256", null)

    @Test
    fun versionCodesMatchTheReleaseFormula() {
        assertEquals(2_047_999L, v("0.2.47").code)
        assertEquals(2_047_004L, v("0.2.47-nightly.4").code)
        assertEquals(100_000_999L, v("1.0.0").code)
        assertTrue(v("20.99.999").code <= AndroidRelease.MAX_VERSION_CODE)
        assertEquals(999L, v("0.0.0").code)
        val ordered = listOf("1.0.2", "1.0.3-nightly.1", "1.0.3-nightly.2", "1.0.3-nightly.10", "1.0.3", "1.0.4-nightly.1", "1.0.4", "1.1.0", "2.0.0")
        for ((i, a) in ordered.withIndex()) for ((j, b) in ordered.withIndex()) assertEquals("$a vs $b", Integer.signum(i - j), Integer.signum(v(a).compareTo(v(b))))
    }

    @Test
    fun onlyReleaseShapedVersionsParse() {
        for (good in listOf("0.2.47", "1.0.3", "1.0.3-nightly.2", "20.99.999-nightly.998")) assertNotNull(good, AndroidRelease.parse(good))
        val bad = listOf("", "1.0", "1.0.3.4", "v1.0.3", "1.0.3-beta.1", "1.0.3-nightly.0", "1.0.3-nightly.", "1.0.3-nightly.01", "1.0.1000", "1.0.4-nightly.1000", " 1.0.3", "1.0.3\n", "1.0.3-nightly.2-x", "1e3.0.0", "-1.0.0", "0.0.0-nightly.1", "0.0.0-nightly.2", "21.0.0", "1.100.0", "01.0.0", "1.0.04", "0.2.47-nightly.999")
        for (text in bad + hostile) assertNull(text, AndroidRelease.parse(text))
        assertNull(AndroidRelease.parse(7))
        assertNull(AndroidRelease.parse(null))
    }

    @Test
    fun onlyReleaseBuildsWithAStampedVersionCheck() {
        assertEquals("1.0.3", ReleaseCheck.installedReleaseVersion("1.0.3", false)?.text)
        assertEquals(2, ReleaseCheck.installedReleaseVersion("1.0.3-nightly.2", false)?.nightly)
        assertNull(ReleaseCheck.installedReleaseVersion("1.0.3", true))
        assertNull(ReleaseCheck.installedReleaseVersion("1.0.3", false, selfUpdateEnabled = false))
        for (text in listOf(null, "", "dev", "0.1.0-dev")) assertNull(ReleaseCheck.installedReleaseVersion(text, false))
    }

    @Test
    fun aStableSeesOnlyNewerStablesAndANightlySeesBoth() {
        val listed = tags("1.0.2", "1.0.3-nightly.1", "1.0.3-nightly.2", "1.0.3", "1.0.4-nightly.1", "0.2.47")
        assertEquals(listOf("1.0.3"), ReleaseCheck.newerTaggedVersions(listed, v("1.0.2")).map { it.text })
        assertEquals(emptyList<String>(), ReleaseCheck.newerTaggedVersions(listed, v("1.0.3")).map { it.text })
        assertEquals(listOf("1.0.4-nightly.1", "1.0.3", "1.0.3-nightly.2"), ReleaseCheck.newerTaggedVersions(listed, v("1.0.3-nightly.1")).map { it.text })
    }

    @Test
    fun tagListingsThatArentAndroidReleaseTagsOfferNothing() {
        val installed = v("1.0.2")
        val bodies = listOf(null, JSONObject(), "refs/tags/android-v9.9.9", 7, JSONArray(listOf(JSONObject.NULL)), JSONArray(listOf(JSONObject().put("ref", 9))))
        for (body in bodies) assertEquals(body.toString(), emptyList<AndroidRelease>(), ReleaseCheck.newerTaggedVersions(body, installed))
        for (ref in listOf("refs/tags/v9.9.9", "refs/tags/android-v9.9.9-beta.1", "refs/heads/android-v9.9.9", "refs/tags/android-v9.9.9/../x", " refs/tags/android-v9.9.9") + hostile.map { "refs/tags/android-v$it" }) {
            assertEquals(ref, emptyList<AndroidRelease>(), ReleaseCheck.newerTaggedVersions(JSONArray(listOf(JSONObject().put("ref", ref))), installed))
        }
        assertEquals(listOf("9.9.9"), ReleaseCheck.newerTaggedVersions(tags("9.9.9"), installed).map { it.text })
    }

    @Test
    fun aReleaseIsOfferedOnlyWhenPublishedWithBothUploadedAssets() {
        val version = v("1.0.3")
        assertEquals(OfferedRelease("1.0.3", apkUrl("1.0.3"), "${apkUrl("1.0.3")}.sha256", null), ReleaseCheck.publishedRelease(release("1.0.3"), version))
        val refused = listOf<JSONObject.() -> Unit>(
            { put("assets", JSONArray(listOf(apk("1.0.3")))) },
            { put("assets", JSONArray(listOf(apk("1.0.3"), checksumAsset("1.0.3").put("browser_download_url", "https://example.com/Ardia-1.0.3.apk.sha256")))) },
            { put("assets", JSONArray(listOf(apk("1.0.3"), checksumAsset("1.0.3").put("state", "new")))) },
            { put("assets", JSONArray(listOf(apk("1.0.3").apply { remove("state") }, checksumAsset("1.0.3")))) },
            { put("draft", true) },
            { remove("draft") },
            { put("draft", "false") },
            { put("published_at", JSONObject.NULL) },
            { put("tag_name", "android-v1.0.4") },
            { put("assets", JSONArray()) },
            { put("assets", "Ardia-1.0.3.apk") },
        )
        for ((index, change) in refused.withIndex()) assertNull("case $index", ReleaseCheck.publishedRelease(release("1.0.3", change), version))
        for (url in listOf("http://github.com/ardia-browser/ardia/releases/download/android-v1.0.3/Ardia-1.0.3.apk", "https://evil.example/ardia-browser/ardia/releases/download/android-v1.0.3/Ardia-1.0.3.apk", "https://objects.githubusercontent.com/Ardia-1.0.3.apk")) {
            assertNull(url, ReleaseCheck.publishedRelease(release("1.0.3") { put("assets", JSONArray(listOf(apk("1.0.3").put("browser_download_url", url), checksumAsset("1.0.3")))) }, version))
        }
        assertNull(ReleaseCheck.publishedRelease(JSONArray(listOf(release("1.0.3"))), version))
        val withDigest = release("1.0.3") { put("assets", JSONArray(listOf(apk("1.0.3").put("digest", "sha256:$sha"), checksumAsset("1.0.3").put("digest", "sha256:" + "0".repeat(64))))) }
        assertEquals(sha, ReleaseCheck.publishedRelease(withDigest, version)?.sha256)
    }

    @Test
    fun publishTimesMustBeRealUtcTimes() {
        for (at in listOf("2026-99-99T99:99:99Z", "2026-02-30T00:00:00Z", "2026-11-26T24:00:00Z", "2026-11-26T01:00:00", "2026-11-26T01:00:00+01:00", "2026-11-26")) assertFalse(at, ReleaseCheck.isPublishedTime(at))
        for (at in listOf("2026-11-26T01:00:00Z", "2026-11-26T01:00:00.123Z", "2024-02-29T23:59:59Z")) assertTrue(at, ReleaseCheck.isPublishedTime(at))
    }

    @Test
    fun onlyThisReposExactApkDownloadOpensAndTheSharedInstallerAgrees() {
        val good = apkUrl("1.0.3-nightly.2")
        assertEquals("1.0.3-nightly.2", ReleaseCheck.releaseOfDownloadUrl(good)?.text)
        assertEquals("Ardia-1.0.3-nightly.2.apk", AppUpdateHandoff.releaseApkName(good))
        val refused = listOf(
            "https://github.com/ardia-browser/ardia/releases/download/android-v1.0.3/Ardia-1.0.4.apk",
            "${apkUrl("1.0.3")}?x=1",
            "${apkUrl("1.0.3")}#x",
            "https://user@github.com/ardia-browser/ardia/releases/download/android-v1.0.3/Ardia-1.0.3.apk",
            "https://github.com:444/ardia-browser/ardia/releases/download/android-v1.0.3/Ardia-1.0.3.apk",
            "https://GITHUB.com/ardia-browser/ardia/releases/download/android-v1.0.3/Ardia-1.0.3.apk",
            "https://github.com/ardia-browser/ardia/releases/download/android-v1.0.3/../android-v1.0.3/Ardia-1.0.3.apk",
            "https://github.com.evil.example/ardia-browser/ardia/releases/download/android-v1.0.3/Ardia-1.0.3.apk",
            "https://github.com/ardia-browser/ardia/releases/download/android-v1.0.03/Ardia-1.0.03.apk",
            "https://github.com/someone/ardia/releases/download/android-v1.0.3/Ardia-1.0.3.apk",
            "${apkUrl("1.0.3")}\n",
        ) + hostile + hostile.map { apkUrl("1.0.3") + it }.filter { it != apkUrl("1.0.3") }
        for (url in refused) {
            assertFalse(url, ReleaseCheck.isReleaseDownloadUrl(url))
            assertNull(url, AppUpdateHandoff.releaseApkName(url))
        }
    }

    @Test
    fun theDownloadRequestIsBuiltOnlyFromTheReleasesOwnAddresses() {
        val request = ReleaseCheck.updateDownloadRequest(offerOf("1.0.4"))
        assertEquals(apkUrl("1.0.4"), request?.url)
        assertEquals("${apkUrl("1.0.4")}.sha256", request?.checksumUrl)
        assertEquals("Ardia-1.0.4.apk", request?.fileName)
        assertEquals("Ardia 1.0.4", request?.title)
        assertNull(ReleaseCheck.updateDownloadRequest(null))
        assertNull(ReleaseCheck.updateDownloadRequest(offerOf("1.0.4").copy(version = "1.0.5")))
        assertNull(ReleaseCheck.updateDownloadRequest(offerOf("1.0.4").copy(checksumUrl = "https://example.com/x.sha256")))
        assertNull(ReleaseCheck.updateDownloadRequest(offerOf("1.0.4").copy(checksumUrl = "${apkUrl("1.0.5")}.sha256")))
        assertEquals(sha, ReleaseCheck.updateDownloadRequest(offerOf("1.0.4").copy(sha256 = sha))?.sha256)
        for (value in hostile + sha.uppercase()) {
            assertNull(value, ReleaseCheck.updateDownloadRequest(offerOf("1.0.4").copy(downloadUrl = value)))
            assertNull(value, ReleaseCheck.updateDownloadRequest(offerOf("1.0.4").copy(sha256 = value))?.sha256)
        }
    }

    @Test
    fun theChecksumFileIsReadOnlyInSha256sumFormForThisApk() {
        val version = v("1.0.4")
        assertEquals(sha, ReleaseCheck.parseReleaseChecksum("$sha  Ardia-1.0.4.apk\n", version))
        assertEquals(sha, ReleaseCheck.parseReleaseChecksum("$sha *Ardia-1.0.4.apk", version))
        assertEquals(sha, ReleaseCheck.parseReleaseChecksum("$sha  Ardia-1.0.4.apk\r\n", version))
        for (text in listOf("$sha  Ardia-1.0.5.apk\n", "${sha.uppercase()}  Ardia-1.0.4.apk\n", "${sha.drop(1)}  Ardia-1.0.4.apk\n", "$sha  Ardia-1.0.4.apk\n$sha  Ardia-1.0.4.apk\n", "${sha}Ardia-1.0.4.apk", "$sha  ../Ardia-1.0.4.apk", "", "<html>Not Found</html>", "$sha  Ardia-1.0.4.apk\n".repeat(20))) {
            assertNull(text, ReleaseCheck.parseReleaseChecksum(text, version))
        }
    }

    @Test
    fun theChecksumFileDecidesAndGitHubsDigestMustAgree() {
        val version = v("1.0.4")
        val file = ChecksumAnswer.Text("$sha  Ardia-1.0.4.apk\n")
        val other = "0".repeat(64)
        assertEquals(ChecksumVerdict.Verified(sha), ReleaseCheck.checksumVerdict(file, version, null))
        assertEquals(ChecksumVerdict.Verified(sha), ReleaseCheck.checksumVerdict(file, version, sha))
        assertEquals(ChecksumVerdict.Refused, ReleaseCheck.checksumVerdict(file, version, other))
        assertEquals(ChecksumVerdict.Refused, ReleaseCheck.checksumVerdict(ChecksumAnswer.Missing, version, sha))
        assertEquals(ChecksumVerdict.Refused, ReleaseCheck.checksumVerdict(ChecksumAnswer.Text("<html>"), version, sha))
        assertEquals(ChecksumVerdict.Verified(sha), ReleaseCheck.checksumVerdict(ChecksumAnswer.Unreachable, version, sha))
        assertEquals(ChecksumVerdict.Unverified, ReleaseCheck.checksumVerdict(ChecksumAnswer.Unreachable, version, null))
        for (value in hostile) assertEquals(value, ChecksumVerdict.Unverified, ReleaseCheck.checksumVerdict(ChecksumAnswer.Unreachable, version, value))
        assertEquals(sha, ReleaseCheck.assetDigest("sha256:$sha"))
        for (value in listOf(sha, "sha256:${sha.uppercase()}", "sha256:$sha\n", "SHA256:$sha", "sha256:${sha.drop(2)}")) assertNull(value, ReleaseCheck.assetDigest(value))
    }

    @Test
    fun gitHubBodiesParseOnlyAsBoundedJson() {
        assertEquals("x", ((ReleaseCheck.readGitHubJson("""[{"ref":"x"}]""")?.value as JSONArray).get(0) as JSONObject).getString("ref"))
        for (text in listOf(null, "", "<html>rate limited</html>", """{"truncated":""", "[1] [2]", "\"" + "x".repeat(ReleaseCheck.MAX_GITHUB_BODY_CHARS) + "\"")) assertNull(text?.take(40), ReleaseCheck.readGitHubJson(text))
        assertNull(ReleaseCheck.readGitHubJson("null")?.value)
        assertNotNull(ReleaseCheck.readGitHubJson("null"))
    }

    private fun answering(answers: Map<String, GitHubJsonAnswer>): Pair<MutableList<String>, suspend (String) -> GitHubJsonAnswer> {
        val asked = mutableListOf<String>()
        val fetch: suspend (String) -> GitHubJsonAnswer = { url ->
            asked += url
            answers[url] ?: GitHubJsonAnswer.Missing
        }
        return asked to fetch
    }

    @Test
    fun theCheckSkipsUnpublishedTagsAndOffersTheNewestPublishedOne() = runTest {
        val (asked, fetch) = answering(
            mapOf(
                ReleaseCheck.releaseTagsUrl() to GitHubJsonAnswer.Json(tags("1.0.2", "1.0.3", "1.0.4", "1.0.5")),
                ReleaseCheck.releaseLookupUrl(v("1.0.4")) to GitHubJsonAnswer.Json(release("1.0.4")),
                ReleaseCheck.releaseLookupUrl(v("1.0.3")) to GitHubJsonAnswer.Json(release("1.0.3")),
            ),
        )
        assertEquals(UpdateCheckResult.Available(offerOf("1.0.4"), listOf("1.0.5")), ReleaseCheck.findUpdate(v("1.0.2"), fetch))
        assertEquals(listOf(ReleaseCheck.releaseTagsUrl(), ReleaseCheck.releaseLookupUrl(v("1.0.5")), ReleaseCheck.releaseLookupUrl(v("1.0.4"))), asked)
    }

    @Test
    fun threeUnpublishedTagsDontHideAPublishedOne() = runTest {
        val answers = mapOf(
            ReleaseCheck.releaseTagsUrl() to GitHubJsonAnswer.Json(tags("1.0.2", "1.0.3", "1.0.4", "1.0.5", "1.0.6")),
            ReleaseCheck.releaseLookupUrl(v("1.0.3")) to GitHubJsonAnswer.Json(release("1.0.3")),
        )
        val (firstAsked, first) = answering(answers)
        val firstResult = ReleaseCheck.findUpdate(v("1.0.2"), first, emptyMap())
        assertEquals(UpdateCheckResult.Incomplete(listOf("1.0.6", "1.0.5", "1.0.4")), firstResult)
        assertEquals(4, firstAsked.size)
        val known = ReleaseCheck.rememberUnpublished(emptyMap(), firstResult.unpublished, now)
        val (secondAsked, second) = answering(answers)
        val remembered = ReleaseCheck.parseUnpublished(ReleaseCheck.unpublishedText(known), now + ReleaseCheck.UPDATE_RETRY_INCOMPLETE_MS)
        assertEquals(UpdateCheckResult.Available(offerOf("1.0.3"), emptyList()), ReleaseCheck.findUpdate(v("1.0.2"), second, remembered))
        assertEquals(listOf(ReleaseCheck.releaseTagsUrl(), ReleaseCheck.releaseLookupUrl(v("1.0.3"))), secondAsked)
        assertEquals(emptyMap<String, Long>(), ReleaseCheck.parseUnpublished(ReleaseCheck.unpublishedText(known), now + ReleaseCheck.UNPUBLISHED_REMEMBERED_MS))
    }

    @Test
    fun theUnpublishedMemoryKeepsOnlyReleaseVersionsWithPlausibleTimes() {
        val text = JSONObject().put("1.0.4", now - 1000).put("1.0.5", now + 10 * 60_000).put("nope", now).put("1.0.6", "x").put("1.0.7", now - ReleaseCheck.UNPUBLISHED_REMEMBERED_MS).toString()
        assertEquals(mapOf("1.0.4" to now - 1000), ReleaseCheck.parseUnpublished(text, now))
        for (bad in listOf(null, "", "[]", "[", "\"x\"")) assertEquals(emptyMap<String, Long>(), ReleaseCheck.parseUnpublished(bad, now))
    }

    @Test
    fun theCheckFailsQuietlyOfflineOnARateLimitOrOnMalformedAnswers() = runTest {
        val (_, current) = answering(mapOf(ReleaseCheck.releaseTagsUrl() to GitHubJsonAnswer.Json(tags("1.0.2", "1.0.3")), ReleaseCheck.releaseLookupUrl(v("1.0.3")) to GitHubJsonAnswer.Json(release("1.0.3") { put("draft", true) })))
        assertEquals(UpdateCheckResult.Current(listOf("1.0.3")), ReleaseCheck.findUpdate(v("1.0.2"), current))
        assertEquals(UpdateCheckResult.Failed(false, null, emptyList()), ReleaseCheck.findUpdate(v("1.0.2"), { GitHubJsonAnswer.Unreachable }))
        assertEquals(UpdateCheckResult.Failed(true, now + 5, emptyList()), ReleaseCheck.findUpdate(v("1.0.2"), { GitHubJsonAnswer.Refused(now + 5) }))
        assertEquals(UpdateCheckResult.Failed(true, null, emptyList()), ReleaseCheck.findUpdate(v("1.0.2"), { GitHubJsonAnswer.Missing }))
        assertEquals(UpdateCheckResult.Failed(true, null, emptyList()), ReleaseCheck.findUpdate(v("1.0.2"), { GitHubJsonAnswer.Json(JSONObject().put("message", "API rate limit exceeded")) }))
        val (_, limited) = answering(mapOf(ReleaseCheck.releaseTagsUrl() to GitHubJsonAnswer.Json(tags("1.0.4", "1.0.3")), ReleaseCheck.releaseLookupUrl(v("1.0.3")) to GitHubJsonAnswer.Refused(null)))
        assertEquals(UpdateCheckResult.Failed(true, null, listOf("1.0.4")), ReleaseCheck.findUpdate(v("1.0.2"), limited))
    }

    @Test
    fun theScheduleWaitsSixHoursAfterAnAnswerAndRetriesWithinBounds() {
        assertTrue(ReleaseCheck.dueForUpdateCheck(now, null))
        assertFalse(ReleaseCheck.dueForUpdateCheck(now, now + ReleaseCheck.UPDATE_CHECK_EVERY_MS))
        assertTrue(ReleaseCheck.dueForUpdateCheck(now, now))
        assertTrue(ReleaseCheck.dueForUpdateCheck(now, now + ReleaseCheck.UPDATE_CHECK_LONGEST_WAIT_MS + 1))
        assertEquals(now + ReleaseCheck.UPDATE_CHECK_EVERY_MS, ReleaseCheck.nextCheckAt(UpdateCheckResult.Current(emptyList()), now))
        assertEquals(now + ReleaseCheck.UPDATE_RETRY_INCOMPLETE_MS, ReleaseCheck.nextCheckAt(UpdateCheckResult.Incomplete(emptyList()), now))
        assertNull(ReleaseCheck.nextCheckAt(UpdateCheckResult.Failed(false, null, emptyList()), now))
        assertEquals(now + ReleaseCheck.UPDATE_RETRY_FAILED_MS, ReleaseCheck.nextCheckAt(UpdateCheckResult.Failed(true, null, emptyList()), now))
        val limited = { retryAt: Long -> ReleaseCheck.nextCheckAt(UpdateCheckResult.Failed(true, retryAt, emptyList()), now) }
        assertEquals(now + 900_000, limited(now + 900_000))
        assertEquals(now + 60_000, limited(now - 5_000))
        assertEquals(now + ReleaseCheck.UPDATE_CHECK_LONGEST_WAIT_MS, limited(now + 10 * ReleaseCheck.UPDATE_CHECK_LONGEST_WAIT_MS))
        assertEquals(now, ReleaseCheck.parseCheckAt(now.toString()))
        for (text in listOf(null, "", "-1", "0", "1e12", "12.5", "abc", " 1", "99999999999999999")) assertNull(text, ReleaseCheck.parseCheckAt(text))
    }

    @Test
    fun aRateLimitWaitsForGitHubsOwnRetryTime() {
        val headers = { values: Map<String, String> -> { name: String -> values[name] } }
        assertEquals(now + 120_000, ReleaseCheck.retryAtFrom(429, headers(mapOf("retry-after" to "120")), now))
        assertEquals(1_795_662_000_000L, ReleaseCheck.retryAtFrom(503, headers(mapOf("retry-after" to "Thu, 26 Nov 2026 03:00:00 GMT")), now))
        assertEquals(1_800_000_900_000L, ReleaseCheck.retryAtFrom(403, headers(mapOf("x-ratelimit-remaining" to "0", "x-ratelimit-reset" to "1800000900")), now))
        assertNull(ReleaseCheck.retryAtFrom(403, headers(mapOf("x-ratelimit-remaining" to "12", "x-ratelimit-reset" to "1800000900")), now))
        assertNull(ReleaseCheck.retryAtFrom(500, headers(emptyMap()), now))
        assertNull(ReleaseCheck.retryAtFrom(429, headers(mapOf("retry-after" to "soon")), now))
    }

    @Test
    fun eachVersionIsAnnouncedOnce() {
        var offered = emptyList<String>()
        offered = ReleaseCheck.withOfferedVersion(offered, "1.0.4")
        offered = ReleaseCheck.withOfferedVersion(offered, "1.0.3")
        assertEquals(listOf("1.0.4", "1.0.3"), ReleaseCheck.parseOfferedVersions(ReleaseCheck.offeredText(offered)))
        assertEquals(listOf("1.0.4"), ReleaseCheck.parseOfferedVersions("""["1.0.4", 7, "nope", "1.0.4", "__proto__"]"""))
        for (text in listOf(null, "", "{}", "[", "\"1.0.4\"")) assertEquals(emptyList<String>(), ReleaseCheck.parseOfferedVersions(text))
        var many = emptyList<String>()
        for (i in 0 until 30) many = ReleaseCheck.withOfferedVersion(many, "1.0.$i")
        assertEquals(20, many.size)
        assertTrue(many.contains("1.0.29") && !many.contains("1.0.0"))
    }

    @Test
    fun theAboutRowShowsEachStateAsOneLineWithOneAction() {
        val offer = offerOf("1.0.4")
        fun row(status: UpdateStatus, handoff: UpdateHandoff?) = ReleaseCheck.updateRow(status, if (status == UpdateStatus.Idle || status == UpdateStatus.Checking) null else offer, handoff).let { Triple(it.title, it.actionLabel, it.action) }
        assertEquals(Triple("Check for updates", null, UpdateRowAction.Check), row(UpdateStatus.Idle, null))
        assertEquals(Triple("Checking for updates…", null, UpdateRowAction.None), row(UpdateStatus.Checking, null))
        assertEquals(Triple("Ardia is up to date", "Check", UpdateRowAction.Check), row(UpdateStatus.Current, UpdateHandoff.Ready))
        assertEquals("Couldn’t check for updates", ReleaseCheck.updateRow(UpdateStatus.Failed, null, null).title)
        assertEquals(UpdateRowAction.Check, ReleaseCheck.updateRow(UpdateStatus.Incomplete, null, null).action)
        assertEquals(Triple("Ardia 1.0.4 is available", "Download", UpdateRowAction.Download), row(UpdateStatus.Available, null))
        assertEquals(Triple("Ardia 1.0.4 is available", "Download", UpdateRowAction.Download), row(UpdateStatus.Failed, null))
        assertEquals(Triple("Downloading Ardia 1.0.4…", null, UpdateRowAction.None), row(UpdateStatus.Available, UpdateHandoff.Downloading))
        assertEquals("42%", ReleaseCheck.updateRow(UpdateStatus.Available, offer, UpdateHandoff.Downloading, 0.426).detail)
        assertEquals(Triple("Checking Ardia 1.0.4…", null, UpdateRowAction.None), row(UpdateStatus.Available, UpdateHandoff.Verifying))
        assertEquals(Triple("Ardia 1.0.4 is ready to install", "Install", UpdateRowAction.Install), row(UpdateStatus.Available, UpdateHandoff.Ready))
        assertEquals("Confirm in Android’s installer.", ReleaseCheck.updateRow(UpdateStatus.Available, offer, UpdateHandoff.Installing).detail)
        assertEquals(Triple("Allow Ardia to install apps", "Open settings", UpdateRowAction.Permission), row(UpdateStatus.Available, UpdateHandoff.NeedsPermission))
        assertEquals(Triple("The download didn’t finish", "Try again", UpdateRowAction.Download), row(UpdateStatus.Available, UpdateHandoff.Failed))
        assertEquals(Triple("The download didn’t match the release", "Try again", UpdateRowAction.Download), row(UpdateStatus.Available, UpdateHandoff.Refused))
        assertEquals(Triple("Couldn’t check the download", "Try again", UpdateRowAction.Install), row(UpdateStatus.Available, UpdateHandoff.Unchecked))
        assertEquals(Triple("Couldn’t prepare the update", "Try again", UpdateRowAction.Install), row(UpdateStatus.Available, UpdateHandoff.Unprepared))
        assertEquals(Triple("Couldn’t install the update", "Try again", UpdateRowAction.Install), row(UpdateStatus.Available, UpdateHandoff.InstallFailed))
        assertEquals(Triple("Couldn’t start the download", "Copy link", UpdateRowAction.Copy), row(UpdateStatus.Available, UpdateHandoff.Unavailable))
        assertEquals("0%", ReleaseCheck.progressDetail(0.0))
        assertEquals("100%", ReleaseCheck.progressDetail(1.0))
        for (value in listOf(-1.0, 1.2, Double.NaN, Double.POSITIVE_INFINITY, null)) assertNull(ReleaseCheck.progressDetail(value))
    }

    @Test
    fun theDotShowsUntilTheAboutRowIsSeenAndNeverOnceCurrent() {
        val offer = offerOf("1.0.4")
        assertTrue(ReleaseCheck.updateDotShown(UpdateStatus.Available, offer, null))
        assertTrue(ReleaseCheck.updateDotShown(UpdateStatus.Available, offer, "1.0.3"))
        assertFalse(ReleaseCheck.updateDotShown(UpdateStatus.Available, offer, "1.0.4"))
        assertFalse(ReleaseCheck.updateDotShown(UpdateStatus.Current, offer, null))
        assertFalse(ReleaseCheck.updateDotShown(UpdateStatus.Available, null, null))
    }

    @Test
    fun nativeAnswersMapOntoKnownStatesAndAnythingElseOntoTheSafeOne() {
        assertEquals(HandOffResult.Downloading("41"), ReleaseCheck.handOffResultOf(mapOf("handoff" to "notifications", "id" to "41")))
        assertEquals(HandOffResult.Browser, ReleaseCheck.handOffResultOf(mapOf("handoff" to "browser")))
        for (value in listOf(mapOf("handoff" to "notifications"), mapOf("handoff" to "notifications", "id" to "0"), mapOf("handoff" to "notifications", "id" to "-4"), mapOf("handoff" to "notifications", "id" to 41), null)) {
            assertEquals(value.toString(), HandOffResult.Unavailable, ReleaseCheck.handOffResultOf(value))
        }
        assertEquals(DownloadProgress.Downloading, ReleaseCheck.downloadProgressOf("paused"))
        assertEquals(DownloadProgress.Ready, ReleaseCheck.downloadProgressOf("successful"))
        assertEquals(DownloadProgress.Failed, ReleaseCheck.downloadProgressOf("failed"))
        assertEquals(DownloadProgress.Gone, ReleaseCheck.downloadProgressOf("other"))
        assertEquals(InstallOutcome.Installing, ReleaseCheck.installOutcomeOf(mapOf("result" to "committed", "session" to "7")))
        assertEquals(InstallOutcome.Refused, ReleaseCheck.installOutcomeOf(mapOf("result" to "mismatch", "session" to null)))
        assertEquals(InstallOutcome.NeedsPermission, ReleaseCheck.installOutcomeOf(mapOf("result" to "needs_permission")))
        assertEquals(InstallOutcome.Failed, ReleaseCheck.installOutcomeOf("launched"))
        assertEquals("7", ReleaseCheck.installSessionOf(mapOf("result" to "committed", "session" to "7")))
        for (value in listOf(mapOf("result" to "committed"), mapOf("result" to "committed", "session" to 7), mapOf("result" to "failed", "session" to "7"), "committed")) assertNull(ReleaseCheck.installSessionOf(value))
        assertEquals(InstallStatus("update", "aborted", "7", "41"), ReleaseCheck.installStatusOf(mapOf("kind" to "update", "status" to "aborted", "session" to "7", "download" to "41")))
        for (value in listOf(null, emptyMap<String, Any?>(), mapOf("kind" to "update", "status" to "aborted", "session" to 7, "download" to "41"), mapOf("kind" to "other", "status" to "success", "session" to "7", "download" to "41"), mapOf("kind" to "update", "status" to "installed", "session" to "7", "download" to "41"))) {
            assertNull(value.toString(), ReleaseCheck.installStatusOf(value))
        }
        assertEquals(VerifyOutcome.Refused, ReleaseCheck.verifyOutcomeOf("mismatch"))
        assertEquals(VerifyOutcome.CopyFailed, ReleaseCheck.verifyOutcomeOf("copy_failed"))
        assertEquals(VerifyOutcome.Failed, ReleaseCheck.verifyOutcomeOf(null))
    }

    @Test
    fun storedRecordsRoundTripAndRefuseAnythingElse() {
        val kept = ReleaseCheck.downloadRecordText(offerOf("1.0.4").copy(sha256 = sha), "41")
        assertEquals(UpdateDownloadRecord("1.0.4", "41", offerOf("1.0.4").copy(sha256 = sha)), ReleaseCheck.parseDownloadRecord(kept))
        val offer = JSONObject().put("version", "1.0.4").put("downloadUrl", apkUrl("1.0.4")).put("checksumUrl", "${apkUrl("1.0.4")}.sha256")
        for (text in listOf("", "{}", """{"version":"1.0.4","id":"41"}""", JSONObject().put("id", 41).put("offer", offer).toString(), JSONObject().put("id", "0").put("offer", offer).toString(), JSONObject().put("id", "41").put("offer", JSONObject(offer.toString()).put("downloadUrl", "https://example.com/Ardia-1.0.4.apk")).toString())) {
            assertNull(text, ReleaseCheck.parseDownloadRecord(text))
        }
        assertNull(ReleaseCheck.parseDownloadRecord(JSONObject().put("id", "41").put("offer", JSONObject(offer.toString()).put("sha256", "<script>")).toString())?.offer?.sha256)
        val record = ReleaseCheck.parseDownloadRecord(kept)!!
        assertFalse(ReleaseCheck.downloadOutlivedBy(record, v("1.0.3")))
        assertTrue(ReleaseCheck.downloadOutlivedBy(record, v("1.0.4")))
        assertTrue(ReleaseCheck.downloadOutlivedBy(record, v("1.0.5-nightly.1")))
        assertEquals(CommittedInstall("1.0.4", "9"), ReleaseCheck.parseCommittedInstall(ReleaseCheck.committedInstallText("1.0.4", "9")))
        for (text in listOf("", "{}", """{"version":"1.0.04","session":"9"}""", """{"version":"1.0.4","session":9}""")) assertNull(text, ReleaseCheck.parseCommittedInstall(text))
    }

    @Test
    fun backgroundConfirmationStatusAndStaleDownloadingSamplesAreHandled() {
        assertEquals(
            InstallStatus("update", "needs_confirmation", "7", "41"),
            ReleaseCheck.installStatusOf(mapOf("kind" to "update", "status" to "needs_confirmation", "session" to "7", "download" to "41")),
        )
        assertFalse(ReleaseCheck.isStaleDownloading("41", null, null, null, null))
        assertFalse(ReleaseCheck.isStaleDownloading("41", UpdateHandoff.Downloading, null, null, null))
        assertFalse(ReleaseCheck.isStaleDownloading("41", UpdateHandoff.Failed, "40", "40", "40"))
        assertTrue(ReleaseCheck.isStaleDownloading("41", UpdateHandoff.Downloading, "41", null, null))
        assertTrue(ReleaseCheck.isStaleDownloading("41", UpdateHandoff.Downloading, null, "41", null))
        assertTrue(ReleaseCheck.isStaleDownloading("41", UpdateHandoff.Downloading, null, null, "41"))
        for (advanced in listOf(
            UpdateHandoff.Verifying,
            UpdateHandoff.Ready,
            UpdateHandoff.Installing,
            UpdateHandoff.NeedsPermission,
            UpdateHandoff.Unchecked,
            UpdateHandoff.Unprepared,
            UpdateHandoff.InstallFailed,
        )) {
            assertTrue(advanced.name, ReleaseCheck.isStaleDownloading("41", advanced, null, null, null))
        }
    }
}
