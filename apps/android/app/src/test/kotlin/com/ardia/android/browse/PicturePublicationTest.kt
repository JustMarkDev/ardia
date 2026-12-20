package com.ardia.android.browse

import android.content.ComponentCallbacks2
import com.ardia.browser.ImageTrim
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PicturePublicationTest {
    @Test
    fun trimmedCapturePublishesOnlyAfterReplacementAndRejectsOldDecodes() = runBlocking {
        for (success in listOf(true, false)) {
            var cached: String? = null
            val images = ImageTrim { cached = null }
            val publication = PicturePublication(images)
            val started = images.generation
            images.trim(ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
            val observed = publication.revision.value
            val file = publication.save(started, { cached = "new" }, { cached = null }) {
                assertEquals(observed, publication.revision.value)
                assertNull(cached)
                publication.decoded(images.generation, observed) { cached = "old" }
                assertEquals("old", cached)
                if (success) "tab.webp" else null
            }
            assertEquals(if (success) "tab.webp" else null, file)
            assertEquals(if (success) observed + 1 else observed, publication.revision.value)
            publication.decoded(images.generation, observed) { cached = "old" }
            assertEquals(if (success) null else "old", cached)
        }
    }

    @Test
    fun retainedCapturePublishesImmediatelyAndOnlyOnceUnlessTrimmedDuringWrite() = runBlocking {
        for (trim in listOf(true, false)) {
            var cached: String? = null
            val images = ImageTrim { cached = null }
            val publication = PicturePublication(images)
            publication.save(images.generation, { cached = "new" }, { cached = null }) {
                assertEquals(1L, publication.revision.value)
                assertEquals("new", cached)
                if (trim) images.trim(ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
                "tab.webp"
            }
            assertEquals(if (trim) 2L else 1L, publication.revision.value)
            assertEquals(if (trim) null else "new", cached)
        }
    }
}
