package com.ardia.android

import android.content.ComponentCallbacks2
import com.ardia.browser.ImageTrim
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ImageTrimGuardTest {
    @Test
    fun everyDecodedImageCacheParticipatesInApplicationTrimming() {
        val root = File("src/main/kotlin/com/ardia/android")
        val app = root.resolve("ArdiaRustApp.kt").readText()
        val callback = app.substringAfter("override fun onTrimMemory(").substringBefore("\n    }")
        assertTrue("trimMemory(level)" in callback)
        val trim = app.substringAfter("private fun trimMemory(").substringBefore("\n    }")
        val receivers = mapOf("browse/TabPictures.kt" to "pictures", "ui/Pieces.kt" to "FaviconCache")
        val cache = Regex("""LruCache\s*<[^,>]+,\s*(?:ImageBitmap|Bitmap)\s*>""")
        val sources = root.walkTopDown().filter { it.extension == "kt" && cache.containsMatchIn(it.readText()) }
            .associate { it.relativeTo(root).invariantSeparatorsPath to it.readText() }
        assertEquals(receivers.keys, sources.keys)
        for ((path, receiver) in receivers) {
            val source = sources.getValue(path)
            assertTrue("$path must evict decoded images", "ImageTrim(memory::evictAll)" in source)
            assertTrue("$path must forward trims", "fun trimImages(level: Int) = images.trim(level)" in source)
            assertTrue("$receiver must receive application trims", "$receiver.trimImages(level)" in trim)
        }
    }

    @Test
    @Suppress("DEPRECATION")
    fun aTrimReleasesExistingImagesAndRejectsLateCompletions() {
        val levels = listOf(
            ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE to false,
            ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW to true,
            ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL to true,
            ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN to true,
            ComponentCallbacks2.TRIM_MEMORY_BACKGROUND to true,
            ComponentCallbacks2.TRIM_MEMORY_MODERATE to true,
            ComponentCallbacks2.TRIM_MEMORY_COMPLETE to true,
        )
        for ((first, clearsFirst) in levels) for ((second, clearsSecond) in levels) {
            val retained = mutableSetOf("initial")
            val images = ImageTrim(retained::clear)
            val before = images.generation
            images.trim(first)
            assertEquals(clearsFirst, retained.isEmpty())
            val during = images.generation
            images.trim(second)
            images.retain(before) { retained.add("before") }
            images.retain(during) { retained.add("during") }
            images.retain(images.generation) { retained.add("after") }
            val expected = mutableSetOf("after")
            if (!clearsFirst && !clearsSecond) expected.addAll(listOf("initial", "before"))
            if (!clearsSecond) expected.add("during")
            assertEquals("trim levels $first, $second", expected, retained)
        }
    }
}
