package com.ardia.phone

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import com.ardia.browser.Page
import com.ardia.browser.WebViewPage
import com.ardia.logins.LoginFillChip
import com.ardia.logins.LoginSavePrompt
import com.ardia.logins.PageLogins
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class PageFrame(context: Context) : FrameLayout(context) {
    private val host = FrameLayout(context)
    private val gestures: PageGestures
    private val fillChip = LoginFillChip(context)
    private val savePrompt = LoginSavePrompt()
    private var logins: PageLogins? = null
    private var loginWatch: CoroutineScope? = null

    init {
        addView(host, LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        gestures = PageGestures(this, host)
        gestures.install()
        addView(fillChip.view, fillChip.layoutParams())
    }

    var page: Page?
        get() = gestures.page
        set(value) {
            if (gestures.page !== value) {
                if (gestures.page != null) gestures.detach()
                gestures.page = value
            }
            watchLogins()
        }

    var swipeMode: String
        get() = gestures.mode.raw
        set(value) {
            gestures.mode = SwipeMode.of(value)
        }

    var pullToRefresh: Boolean
        get() = gestures.pullToRefresh
        set(value) {
            gestures.pullToRefresh = value
        }

    var loginChipBottomRoomDp: Int
        get() = fillChip.bottomRoomDp
        set(value) {
            fillChip.bottomRoomDp = value
        }

    var onSwipedPastBack: (() -> Unit)? = null
        set(value) {
            field = value
            gestures.closesPastBack = value != null
            gestures.onSwipedPastHistory = { direction -> if (direction == com.ardia.browsing.SwipeDirection.Back) onSwipedPastBack?.invoke() }
        }

    fun show(view: View?) {
        if (view == null) {
            host.removeAllViews()
            return
        }
        if (view.parent === host && host.childCount == 1) return
        host.removeAllViews()
        (view.parent as? ViewGroup)?.removeView(view)
        host.addView(view, LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    }

    fun release() {
        stopWatchingLogins()
        gestures.detach()
        host.removeAllViews()
    }

    private fun watchLogins() {
        val wanted = if (isAttachedToWindow) (gestures.page as? WebViewPage)?.logins else null
        if (wanted === logins && (wanted == null || loginWatch != null)) return
        stopWatchingLogins()
        if (wanted == null) return
        logins = wanted
        wanted.show(this)
        val watch = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
        loginWatch = watch
        watch.launch { wanted.offer.collect { offer -> fillChip.offer(offer) { fill(wanted) } } }
        watch.launch { wanted.saveAsk.collect { ask -> savePrompt.update(activity(), wanted, ask) } }
    }

    private fun stopWatchingLogins() {
        loginWatch?.cancel()
        loginWatch = null
        logins?.hide(this)
        logins = null
        fillChip.offer(null) {}
        savePrompt.update(null, null, null)
    }

    private fun fill(target: PageLogins) {
        val activity = activity() ?: return
        if (logins !== target) return
        target.fill(activity, (gestures.page as? WebViewPage)?.webViewOrNull)
    }

    private fun activity(): Activity? {
        var at: Context? = context
        while (at is ContextWrapper) {
            if (at is Activity) return at.takeUnless { it.isFinishing || it.isDestroyed }
            at = at.baseContext
        }
        return null
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        watchLogins()
    }

    override fun onDetachedFromWindow() {
        stopWatchingLogins()
        super.onDetachedFromWindow()
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        gestures.layout(width, height, 0)
    }

    override fun onInterceptTouchEvent(event: MotionEvent): Boolean = gestures.intercepts(event) || super.onInterceptTouchEvent(event)

    override fun onTouchEvent(event: MotionEvent): Boolean = gestures.touch(event) || super.onTouchEvent(event)

    override fun requestDisallowInterceptTouchEvent(disallow: Boolean) {
        super.requestDisallowInterceptTouchEvent(disallow)
        if (disallow) gestures.contentTookTheDrag()
    }
}
