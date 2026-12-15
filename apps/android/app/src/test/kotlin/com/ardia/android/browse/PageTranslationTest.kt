package com.ardia.android.browse

import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageTranslationTest {
    @Test
    fun translatesWebPagesThroughGoogleWithTheEncodedAddress() {
        assertEquals(
            "https://translate.google.com/translate?sl=auto&tl=fr&u=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1%26c%3D2",
            PageTranslation.url("https://example.com/a?b=1&c=2", "fr"),
        )
        assertEquals("https://translate.google.com/translate?sl=auto&tl=zh-TW&u=http%3A%2F%2Fexample.com%2F", PageTranslation.url("http://example.com/", "zh-TW"))
    }

    @Test
    fun refusesPagesAndLanguagesItCannotTranslate() {
        assertNull(PageTranslation.url("ardia://settings", "fr"))
        assertNull(PageTranslation.url("file:///tmp/a.html", "fr"))
        assertNull(PageTranslation.url("https:///nohost", "fr"))
        assertNull(PageTranslation.url("https://example.com/", "auto"))
        assertNull(PageTranslation.url("https://example.com/", "f"))
        assertNull(PageTranslation.url("https://example.com/", "fr&u=evil"))
    }

    @Test
    fun readsTheChosenLanguageFromProxyAndStartPages() {
        assertEquals("de", PageTranslation.chosenLanguage("https://example-com.translate.goog/a?_x_tr_sl=auto&_x_tr_tl=de&_x_tr_hl=en"))
        assertEquals("es", PageTranslation.chosenLanguage("https://translate.google.com/translate?sl=auto&tl=fr&tl=es&u=x"))
        assertNull(PageTranslation.chosenLanguage("https://translate.google.com/other?tl=es"))
        assertNull(PageTranslation.chosenLanguage("https://example.com/?tl=es"))
        assertNull(PageTranslation.chosenLanguage("https://translate.google.com/translate?tl=auto"))
    }

    @Test
    fun recognizesTranslatedPages() {
        assertTrue(PageTranslation.isTranslated("https://example-com.translate.goog/"))
        assertTrue(PageTranslation.isTranslated("https://translate.google.com/translate?u=x"))
        assertFalse(PageTranslation.isTranslated("https://example.com/"))
        assertFalse(PageTranslation.isTranslated("not a url"))
    }

    @Test
    fun systemLanguageMapsChineseScriptsAndFallsBackToEnglish() {
        assertEquals("en", PageTranslation.systemLanguage(emptyList()))
        assertEquals("fr", PageTranslation.systemLanguage(listOf(Locale.forLanguageTag("fr-CA"))))
        assertEquals("zh-TW", PageTranslation.systemLanguage(listOf(Locale.forLanguageTag("zh-Hant-HK"))))
        assertEquals("zh-TW", PageTranslation.systemLanguage(listOf(Locale.forLanguageTag("zh-TW"))))
        assertEquals("zh-CN", PageTranslation.systemLanguage(listOf(Locale.forLanguageTag("zh-Hans-CN"))))
        assertEquals("ja", PageTranslation.systemLanguage(listOf(Locale.JAPAN, Locale.US)))
    }

    @Test
    fun namesLanguagesInTheGivenLocale() {
        assertEquals("French", PageTranslation.displayName("fr", Locale.US))
        assertEquals("allemand", PageTranslation.displayName("de", Locale.FRANCE))
        assertNull(PageTranslation.displayName("auto", Locale.US))
    }

    @Test
    fun asksInIncognitoAndUntilConfirmed() {
        assertTrue(PageTranslation.asks(isPrivate = false, confirmed = false))
        assertTrue(PageTranslation.asks(isPrivate = true, confirmed = true))
        assertFalse(PageTranslation.asks(isPrivate = false, confirmed = true))
    }

    @Test
    fun languageCodesAreShortAsciiLettersAndDashes() {
        assertTrue(PageTranslation.isLanguageCode("en"))
        assertTrue(PageTranslation.isLanguageCode("zh-TW"))
        assertTrue(PageTranslation.isLanguageCode("abcdefghijkl"))
        assertFalse(PageTranslation.isLanguageCode("abcdefghijklm"))
        assertFalse(PageTranslation.isLanguageCode("auto"))
        assertFalse(PageTranslation.isLanguageCode("e"))
        assertFalse(PageTranslation.isLanguageCode("en_US"))
        assertFalse(PageTranslation.isLanguageCode("én"))
        assertFalse(PageTranslation.isLanguageCode("e1"))
    }
}
