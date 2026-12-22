package com.ardia.android.update

import android.os.SystemClock
import com.ardia.browser.SystemTrust
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.ResponseBody

internal class ReleaseFetch {
    private val client: OkHttpClient by lazy { SystemTrust.client().build() }

    private fun remaining(deadline: Long): Long = deadline - SystemClock.elapsedRealtime()

    private fun limitedText(body: ResponseBody, maxBytes: Long): String? {
        val source = body.source()
        if (source.request(maxBytes + 1)) return null
        return source.buffer.readUtf8()
    }

    suspend fun gitHubJson(url: String, deadline: Long): GitHubJsonAnswer = withContext(Dispatchers.IO) {
        val left = remaining(deadline)
        if (left <= 0) return@withContext GitHubJsonAnswer.Unreachable
        val request = Request.Builder().url(url).get()
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .build()
        val call = client.newCall(request).apply { timeout().timeout(left, TimeUnit.MILLISECONDS) }
        val response = try {
            call.execute()
        } catch (failure: IOException) {
            return@withContext GitHubJsonAnswer.Unreachable
        }
        response.use {
            if (it.code == 404) return@withContext GitHubJsonAnswer.Missing
            if (it.code != 200) return@withContext GitHubJsonAnswer.Refused(ReleaseCheck.retryAtFrom(it.code, { name -> it.header(name) }, System.currentTimeMillis()))
            val text = try {
                limitedText(it.body ?: return@withContext GitHubJsonAnswer.Unreachable, MAX_JSON_BYTES)
            } catch (failure: IOException) {
                return@withContext GitHubJsonAnswer.Unreachable
            }
            val body = ReleaseCheck.readGitHubJson(text) ?: return@withContext GitHubJsonAnswer.Refused(null)
            GitHubJsonAnswer.Json(body.value)
        }
    }

    suspend fun releaseChecksum(url: String, deadline: Long): ChecksumAnswer = withContext(Dispatchers.IO) {
        val left = remaining(deadline)
        if (left <= 0) return@withContext ChecksumAnswer.Unreachable
        val call = client.newCall(Request.Builder().url(url).get().build()).apply { timeout().timeout(left, TimeUnit.MILLISECONDS) }
        val response = try {
            call.execute()
        } catch (failure: IOException) {
            return@withContext ChecksumAnswer.Unreachable
        }
        response.use {
            if (it.code == 404) return@withContext ChecksumAnswer.Missing
            if (it.code != 200) return@withContext ChecksumAnswer.Unreachable
            val text = try {
                limitedText(it.body ?: return@withContext ChecksumAnswer.Unreachable, MAX_CHECKSUM_BYTES)
            } catch (failure: IOException) {
                return@withContext ChecksumAnswer.Unreachable
            }
            if (text == null || text.length > ReleaseCheck.MAX_CHECKSUM_CHARS) ChecksumAnswer.Missing else ChecksumAnswer.Text(text)
        }
    }

    private companion object {
        const val MAX_JSON_BYTES = ReleaseCheck.MAX_GITHUB_BODY_CHARS * 3L
        const val MAX_CHECKSUM_BYTES = ReleaseCheck.MAX_CHECKSUM_CHARS * 3L
    }
}
