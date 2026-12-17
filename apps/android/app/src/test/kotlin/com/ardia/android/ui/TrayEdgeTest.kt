package com.ardia.android.ui

import com.ardia.browser.PageState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TrayEdgeTest {
    @Test
    fun trayUsesSolidPageColorsInOrderOfProximity() {
        val page = PageState(bottomBarColor = 1, backgroundColor = 2, themeColor = 3)
        assertEquals(1, page.trayBackground())
        assertEquals(2, page.copy(bottomBarColor = null).trayBackground())
        assertEquals(3, PageState(themeColor = 3).trayBackground())
        assertNull(PageState().trayBackground())
    }
}
