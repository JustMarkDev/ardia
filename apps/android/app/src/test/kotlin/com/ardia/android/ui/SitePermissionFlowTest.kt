package com.ardia.android.ui

import com.ardia.browser.PageRequest
import com.ardia.phone.SiteCapability
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SitePermissionFlowTest {
    @Test
    fun androidIsAskedBeforeTheSiteWhenArdiaLacksThePermission() {
        assertEquals(SitePermissionStep.AndroidFirst, SitePermissionFlow.start(androidHolds = false))
        assertEquals(SitePermissionStep.AskingSite, SitePermissionFlow.start(androidHolds = true))
    }

    @Test
    fun androidGrantingFirstShowsTheSitePromptWithoutAnswering() {
        assertEquals(SitePermissionTurn(SitePermissionStep.AskingSite), SitePermissionFlow.afterAndroid(SitePermissionStep.AskingAndroidFirst, granted = true))
    }

    @Test
    fun androidRefusingFirstEndsTheSiteRequestWithoutADialog() {
        val turn = SitePermissionFlow.afterAndroid(SitePermissionStep.AskingAndroidFirst, granted = false)
        assertEquals(PageRequest.Answer.Dismissed, turn.answer)
        assertEquals(SitePermissionStep.AskingAndroidFirst, turn.step)
    }

    @Test
    fun allowNeverGrantsTheSiteWhileAndroidWithholdsThePermission() {
        val allow = SitePermissionFlow.allow(androidHolds = false)
        assertNull("Allow alone must not grant the site", allow.answer)
        assertEquals(SitePermissionStep.AskingAndroidOnAllow, allow.step)
        assertEquals(PageRequest.Answer.Accepted, SitePermissionFlow.afterAndroid(allow.step, granted = true).answer)
        assertEquals(PageRequest.Answer.Dismissed, SitePermissionFlow.afterAndroid(allow.step, granted = false).answer)
    }

    @Test
    fun allowGrantsAtOnceWhenAndroidHoldsThePermission() {
        assertEquals(PageRequest.Answer.Accepted, SitePermissionFlow.allow(androidHolds = true).answer)
    }

    @Test
    fun aLateAndroidResultNeverAnswersASitePromptOnScreen() {
        assertNull(SitePermissionFlow.afterAndroid(SitePermissionStep.AskingSite, granted = true).answer)
        assertNull(SitePermissionFlow.afterAndroid(SitePermissionStep.AndroidFirst, granted = true).answer)
    }

    @Test
    fun permissionWordsMatchThePhoneApp() {
        assertEquals("Camera", SitePermissionWords.summary(listOf(SiteCapability.Camera)))
        assertEquals("Camera and Microphone", SitePermissionWords.summary(listOf(SiteCapability.Microphone, SiteCapability.Camera)))
        assertEquals("Camera, Microphone, and Location", SitePermissionWords.summary(SiteCapability.entries))
        assertEquals("Revoke Location", SitePermissionWords.revoke(listOf(SiteCapability.Location)))
        assertEquals("Revoke All", SitePermissionWords.revoke(listOf(SiteCapability.Camera, SiteCapability.Location)))
        assertEquals("Allowed: Camera and Microphone", SitePermissionWords.allowed(listOf(SiteCapability.Camera, SiteCapability.Microphone)))
    }
}
