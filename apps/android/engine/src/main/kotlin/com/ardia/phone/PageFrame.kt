package com.ardia.phone

import android.content.Context
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import com.ardia.browser.Page

class PageFrame(context: Context) : FrameLayout(context) {
    private val host = FrameLayout(context)
    private val gestures: PageGestures

    init {
        addView(host, LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        gestures = PageGestures(this, host)
        gestures.install()
    }

    var page: Page?
        get() = gestures.page
        set(value) {
            if (gestures.page !== value) gestures.page = value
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
        gestures.detach()
        host.removeAllViews()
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
