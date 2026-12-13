package com.ardia.android.reading

import android.annotation.SuppressLint
import android.content.Context
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import com.ardia.phone.PageFrame
import com.ardia.browser.BrowserUrl
import com.ardia.browser.Page
import com.ardia.browsing.PagePinch
import com.ardia.phone.PagePinchWatcher

@SuppressLint("ViewConstructor")
class PinchFrame(context: Context, private val reading: Reading) : FrameLayout(context) {
    val gestures = PageFrame(context).also { addView(it, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)) }
    var page: Page? = null
        set(value) {
            if (field?.id != value?.id) watcher.reset()
            field = value
        }

    private val watcher = PagePinchWatcher(
        density = context.resources.displayMetrics.density,
        isOn = { page?.let(reading::mayPinch) == true },
        moment = ::moment,
        measureRest = ::measureRest,
        later = { millis, run -> postDelayed({ run() }, millis) },
    ) {
        page?.let { pinched ->
            if (reading.summarize(pinched, PageSummary.Trigger.Pinch)) performHapticFeedback(HapticFeedbackConstants.CONTEXT_CLICK)
        }
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        watcher.observe(event)
        return super.dispatchTouchEvent(event)
    }

    private fun webView(): WebView? {
        val opened = page ?: return null
        val web = opened.view.value as? WebView ?: return null
        return if (web.parent?.parent === gestures) web else null
    }

    private fun moment(): PagePinch.Moment? {
        val opened = page ?: return null
        val web = webView() ?: return null
        val state = opened.state.value
        val visible = isAttachedToWindow && isShown && width > 0 && height > 0 && web.isShown && state.failure == null && BrowserUrl.isWeb(state.url)
        @Suppress("DEPRECATION")
        val scale = web.scale
        return PagePinch.Moment(opened.id, reading.document(opened.id), scale, visible, state.isLoading, false)
    }

    private fun measureRest(done: (Boolean, Float) -> Unit) {
        val web = webView() ?: return done(false, Float.NaN)
        web.evaluateJavascript(PagePinch.VIEWPORT_SCRIPT) { result ->
            @Suppress("DEPRECATION")
            val scale = web.scale
            done(PagePinch.restsAtMinimum(result) && webView() === web, scale)
        }
    }
}

@Composable
fun PinchPageHost(page: Page, reading: Reading, swipeMode: String, onSwipedPastBack: () -> Unit, modifier: Modifier = Modifier.fillMaxSize()) {
    val view by page.view.collectAsState()
    LaunchedEffect(page, reading) {
        page.state.collect { reading.sawPage(page.id, it.url, it.isLoading) }
    }
    AndroidView(
        factory = { context -> PinchFrame(context, reading) },
        update = { frame ->
            frame.page = page
            frame.gestures.apply {
                this.page = page
                this.swipeMode = swipeMode
                this.onSwipedPastBack = onSwipedPastBack
                pullToRefresh = true
                show(view)
            }
        },
        onRelease = { frame ->
            frame.page = null
            frame.gestures.release()
        },
        modifier = modifier,
    )
}
