package com.ardia.phone

import android.animation.ValueAnimator
import android.content.Context
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.os.Build
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.ardia.browser.Page
import com.ardia.browser.PageState
import com.ardia.browser.R
import com.ardia.browser.TouchScrollers
import com.ardia.browsing.PageSwipe
import com.ardia.browsing.PullToRefreshRules
import com.ardia.browsing.SwipeDirection
import com.ardia.browsing.SwipeSettle
import kotlin.math.hypot
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

enum class SwipeMode(val raw: String) {
    Anywhere("anywhere"),
    Edges("edges"),
    Off("off");

    companion object {
        fun of(raw: String?): SwipeMode = entries.firstOrNull { it.raw == raw } ?: Edges
    }
}

internal object PageDragDecision {
    enum class Drag { Swipe, Pull }

    enum class Settle { Wait, Claim, Yield }

    const val CONFIRM_DP = 12f
    const val CONFIRM_MILLIS = 80L
    const val REPORT_WAIT_MILLIS = 200L

    fun settle(contentClaimed: Boolean, scrollerTakes: Boolean?, travelledPx: Float, millisSinceSlop: Long, density: Float): Settle = when {
        contentClaimed || scrollerTakes == true -> Settle.Yield
        travelledPx < CONFIRM_DP * density || millisSinceSlop < CONFIRM_MILLIS -> Settle.Wait
        scrollerTakes == null && millisSinceSlop < REPORT_WAIT_MILLIS -> Settle.Wait
        else -> Settle.Claim
    }

    fun scrollerTakes(direction: SwipeDirection, report: TouchScrollers.Report?): Boolean? = report?.let {
        if (direction == SwipeDirection.Back) it.canScrollLeft else it.canScrollRight
    }

    fun settlePull(contentClaimed: Boolean, report: TouchScrollers.Report?, pageReports: Boolean, millisSinceSlop: Long): Settle = when {
        contentClaimed || report?.canScrollUp == true -> Settle.Yield
        report != null || !pageReports || millisSinceSlop >= REPORT_WAIT_MILLIS -> Settle.Claim
        else -> Settle.Wait
    }

    data class Decided(val drag: Drag, val direction: SwipeDirection?)

    fun decide(
        mode: SwipeMode,
        pullToRefresh: Boolean,
        dx: Float,
        dy: Float,
        startX: Float,
        width: Float,
        edge: Float,
        canGoBack: Boolean,
        canGoForward: Boolean,
        canScrollLeft: Boolean,
        canScrollRight: Boolean,
        canScrollUp: Boolean,
        isLoading: Boolean,
        closesPastBack: Boolean = false,
        reopensPastForward: Boolean = false,
        systemLeft: Float = 0f,
        systemRight: Float = 0f,
    ): Decided? {
        if (mode != SwipeMode.Off) {
            val direction = PageSwipe.direction(mode == SwipeMode.Edges, dx, dy, startX, width, edge, canGoBack, canGoForward, canScrollLeft, canScrollRight, closesPastBack, reopensPastForward, systemLeft, systemRight)
            if (direction != null) return Decided(Drag.Swipe, direction)
        }
        if (pullToRefresh && !isLoading && PullToRefreshRules.begins(dx, dy, canScrollUp)) return Decided(Drag.Pull, null)
        return null
    }
}

internal class PageGestures(private val owner: ViewGroup, private val host: View) {
    private val context: Context = owner.context
    private val density = context.resources.displayMetrics.density
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private val backTarget = Target(context)
    private val forwardTarget = Target(context)
    private val pageShade = View(context).apply { setBackgroundColor(Color.BLACK); alpha = 0f; visibility = View.GONE }
    private val indicator = RefreshIndicator(context)
    private var scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    var mode: SwipeMode = SwipeMode.Edges
    var pullToRefresh: Boolean = false
    var page: Page? = null
    var closesPastBack: Boolean = false
    var reopensPastForward: Boolean = false
    var onSwipedPastHistory: ((SwipeDirection) -> Unit)? = null
    var onSystemBackStripYielded: (() -> Unit)? = null

    val isDragging: Boolean get() = decided != null || busy

    private var downX = 0f
    private var downWindowX = 0f
    private var downY = 0f
    private var downAt = 0L
    private var claimedAt = -1L
    private var deciding = false
    private var decided: PageDragDecision.Decided? = null
    private var pending: PageDragDecision.Decided? = null
    private var pendingAt = 0L
    private var pendingX = 0f
    private var contentClaimed = false
    private var activationX = 0f
    private var activationY = 0f
    private var tracker: VelocityTracker? = null
    private var direction: SwipeDirection? = null
    private var progress = 0f
    private var pull = 0f
    private var crossed = false
    private var busy = false
    private var settling: SwipeSettle? = null
    private var settle: Job? = null
    private var animation: ValueAnimator? = null

    fun install() {
        val match = FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        owner.addView(backTarget, 0, match)
        owner.addView(pageShade, FrameLayout.LayoutParams(match))
        owner.addView(forwardTarget, FrameLayout.LayoutParams(match))
        val side = (INDICATOR_DP * density).toInt()
        owner.addView(indicator, FrameLayout.LayoutParams(side, side))
        forwardTarget.elevation = 12 * density
        reset()
    }

    fun layout(width: Int, height: Int, pageTop: Int = 0) {
        for (view in listOf(backTarget, pageShade, forwardTarget)) {
            view.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY))
            view.layout(0, 0, width, height)
        }
        val side = (INDICATOR_DP * density).toInt()
        indicator.measure(View.MeasureSpec.makeMeasureSpec(side, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(side, View.MeasureSpec.EXACTLY))
        val left = (width - side) / 2
        indicator.layout(left, pageTop, left + side, pageTop + side)
    }

    fun intercepts(event: MotionEvent): Boolean {
        val current = page ?: return false
        if (mode == SwipeMode.Off && !pullToRefresh) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                deciding = PageSwipe.takesTouch(busy, settling)
                decided = null
                pending = null
                contentClaimed = false
                claimedAt = -1L
                downX = event.x
                downWindowX = event.rawX - IntArray(2).also(owner.rootView::getLocationOnScreen)[0]
                downY = event.y
                downAt = event.downTime
                tracker?.recycle()
                tracker = VelocityTracker.obtain().also { it.addMovement(event) }
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                deciding = false
                pending = null
            }
            MotionEvent.ACTION_MOVE -> {
                val waiting = pending
                if (waiting != null && waiting.drag == PageDragDecision.Drag.Pull) {
                    tracker?.addMovement(event)
                    return settlePendingPull(current, event)
                }
                if (waiting != null) {
                    tracker?.addMovement(event)
                    val dx = event.x - downX
                    val dy = event.y - downY
                    val report = scrollerReport(current)
                    val scroller = if (mode == SwipeMode.Anywhere) PageDragDecision.scrollerTakes(waiting.direction!!, report) else false
                    val travelled = kotlin.math.abs(dx - pendingX)
                    val waited = event.eventTime - pendingAt
                    when (PageDragDecision.settle(contentClaimed, scroller, travelled, waited, density)) {
                        PageDragDecision.Settle.Wait -> return false
                        PageDragDecision.Settle.Yield -> {
                            pending = null
                            lab {
                                val why = if (contentClaimed) "the page asked to keep it ${claimedAt - downAt} ms after touch down" else "the scroller under the finger can scroll ${waiting.direction!!.name.lowercase()}"
                                "swipe left to the page after $waited ms and ${dp(travelled)} dp: $why (scroller ${describe(report)})"
                            }
                            return false
                        }
                        PageDragDecision.Settle.Claim -> {
                            pending = null
                            lab { "swipe ${waiting.direction!!.name.lowercase()} claimed after $waited ms and ${dp(travelled)} dp: the page kept quiet, scroller ${describe(report)}" }
                            decided = waiting
                            activationX = dx
                            activationY = dy
                            beginSwipe(waiting.direction!!, current.state.value.backgroundColor)
                            return true
                        }
                    }
                }
                if (!deciding) return false
                tracker?.addMovement(event)
                val dx = event.x - downX
                val dy = event.y - downY
                if (hypot(dx, dy) < slop) return false
                deciding = false
                val state = current.state.value
                val web = current.view.value
                val (canGoBack, canGoForward) = history(current)
                val strips = systemGestureStrips()
                if (mode != SwipeMode.Off && kotlin.math.abs(dx) > kotlin.math.abs(dy) * PageSwipe.DOMINANCE &&
                    PageSwipe.startsInSystemStrip(downWindowX, owner.rootView.width.toFloat(), strips.first, strips.second)) {
                    onSystemBackStripYielded?.invoke()
                }
                val choice = PageDragDecision.decide(
                    mode = mode,
                    pullToRefresh = pullToRefresh && settling == null,
                    dx = dx,
                    dy = dy,
                    startX = downWindowX,
                    width = owner.rootView.width.toFloat(),
                    edge = PageSwipe.EDGE_DP * density,
                    canGoBack = canGoBack,
                    canGoForward = canGoForward,
                    canScrollLeft = web?.canScrollHorizontally(-1) == true,
                    canScrollRight = web?.canScrollHorizontally(1) == true,
                    canScrollUp = web?.canScrollVertically(-1) == true || !state.isScrolledToTop,
                    isLoading = state.isLoading,
                    closesPastBack = closesPastBack,
                    reopensPastForward = reopensPastForward,
                    systemLeft = strips.first,
                    systemRight = strips.second,
                )
                lab {
                    val canScroll = "page scroll ${if (web?.canScrollHorizontally(-1) == true) "L" else "-"}${if (web?.canScrollHorizontally(1) == true) "R" else "-"}"
                    val history = "history ${if (canGoBack) "B" else "-"}${if (canGoForward) "F" else "-"}${if (settling != null) ", chained while settling" else ""}"
                    val chosen = choice?.let { if (it.drag == PageDragDecision.Drag.Swipe) "swipe ${it.direction!!.name.lowercase()}, waiting" else "pull, checking the scroller" } ?: "left to the page"
                    "swipe decide dx ${dp(dx)} dy ${dp(dy)} dp from window x ${dp(downWindowX)} dp, system strips ${dp(strips.first)}/${dp(strips.second)} dp, $canScroll, $history, scroller ${describe(scrollerReport(current))}, ${mode.raw} -> $chosen"
                }
                choice ?: return false
                if (choice.drag == PageDragDecision.Drag.Swipe) {
                    pending = choice
                    pendingAt = event.eventTime
                    pendingX = dx
                    return false
                }
                pending = choice
                pendingAt = event.eventTime
                return settlePendingPull(current, event)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                deciding = false
                pending = null
            }
        }
        return false
    }

    private fun settlePendingPull(current: Page, event: MotionEvent): Boolean {
        val report = scrollerReport(current)
        val waited = event.eventTime - pendingAt
        when (PageDragDecision.settlePull(contentClaimed, report, TouchScrollers.everReported(current.view.value), waited)) {
            PageDragDecision.Settle.Wait -> return false
            PageDragDecision.Settle.Yield -> {
                pending = null
                lab { "pull left to the page after $waited ms: ${if (contentClaimed) "the page asked to keep it" else "a scroller under the finger can scroll up"}" }
                return false
            }
            PageDragDecision.Settle.Claim -> {
                pending = null
                decided = PageDragDecision.Decided(PageDragDecision.Drag.Pull, null)
                activationX = event.x - downX
                activationY = event.y - downY
                beginPull()
                return true
            }
        }
    }

    fun contentTookTheDrag() {
        if (!contentClaimed) claimedAt = android.os.SystemClock.uptimeMillis()
        contentClaimed = true
    }

    private fun systemGestureStrips(): Pair<Float, Float> {
        val insets = ViewCompat.getRootWindowInsets(owner)?.getInsets(WindowInsetsCompat.Type.systemGestures()) ?: return 0f to 0f
        return insets.left.toFloat() to insets.right.toFloat()
    }

    private fun history(current: Page): Pair<Boolean, Boolean> {
        val web = current.view.value as? WebView ?: return current.state.value.let { it.canGoBack to it.canGoForward }
        return web.canGoBack() to web.canGoForward()
    }

    private fun scrollerReport(current: Page): TouchScrollers.Report? = TouchScrollers.since(current.view.value, downAt)

    private fun describe(report: TouchScrollers.Report?): String = report?.let {
        "${if (it.canScrollLeft) "L" else "-"}${if (it.canScrollRight) "R" else "-"}${if (it.canScrollUp) "U" else "-"} ${it.atMillis - downAt} ms after down"
    } ?: "not reported"

    private fun dp(px: Float): Int = (px / density).toInt()

    private inline fun lab(line: () -> String) {
        if (PhoneLab.isOn) android.util.Log.i("PAGELAB", "PAGELAB ${line()}")
    }

    fun touch(event: MotionEvent): Boolean {
        val choice = decided ?: return false
        val current = page
        tracker?.addMovement(event)
        val dx = event.x - downX - activationX
        val dy = event.y - downY - activationY
        when (event.actionMasked) {
            MotionEvent.ACTION_MOVE -> if (choice.drag == PageDragDecision.Drag.Swipe) followSwipe(dx) else followPull(dy / density)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                decided = null
                val ended = event.actionMasked == MotionEvent.ACTION_UP
                if (choice.drag == PageDragDecision.Drag.Swipe) {
                    tracker?.computeCurrentVelocity(1000)
                    val velocity = tracker?.xVelocity ?: 0f
                    val swiped = direction
                    val commits = ended && swiped != null && current != null &&
                        PageSwipe.commits(PageSwipe.signed(dx, swiped), PageSwipe.signed(velocity, swiped), PageSwipe.COMMIT_DP * density, PageSwipe.FLICK_COMMIT_DP * density)
                    finishSwipe(commits, current)
                } else {
                    finishPull(current.takeIf { ended })
                }
                tracker?.recycle()
                tracker = null
            }
        }
        return true
    }

    fun detach() {
        scope.cancel()
        stopAnimation()
        deciding = false
        decided = null
        pending = null
        tracker?.recycle()
        tracker = null
        scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
        reset()
    }

    private fun beginSwipe(swiped: SwipeDirection, background: Int?) {
        settle?.cancel()
        stopAnimation()
        settling = null
        busy = true
        direction = swiped
        val color = background ?: surface()
        backTarget.setColor(color)
        forwardTarget.setColor(color)
        backTarget.alpha = 1f
        forwardTarget.alpha = 1f
        backTarget.visibility = if (swiped == SwipeDirection.Back) View.VISIBLE else View.GONE
        forwardTarget.visibility = if (swiped == SwipeDirection.Forward) View.VISIBLE else View.GONE
        pageShade.visibility = if (swiped == SwipeDirection.Forward) View.VISIBLE else View.GONE
        pose(0f)
    }

    private fun followSwipe(translation: Float) {
        val swiped = direction ?: return
        pose(PageSwipe.progress(translation, swiped, owner.width.toFloat()))
    }

    private fun pose(value: Float) {
        progress = value
        val width = owner.width.toFloat()
        when (direction) {
            SwipeDirection.Back -> {
                host.translationX = width * value
                backTarget.translationX = -width * PageSwipe.PARALLAX * (1f - value)
                backTarget.shade(PageSwipe.SHADE * (1f - value))
            }
            SwipeDirection.Forward -> {
                host.translationX = -width * PageSwipe.PARALLAX * value
                pageShade.translationX = host.translationX
                pageShade.alpha = PageSwipe.SHADE * value
                forwardTarget.translationX = width * (1f - value)
            }
            null -> host.translationX = 0f
        }
    }

    private fun finishSwipe(commit: Boolean, current: Page?) {
        val swiped = direction ?: return
        animate(progress, if (commit) 1f else 0f, PageSettle.swipe.durationMillis, ::pose, PageSettle.swipe.interpolator) {
            if (!commit || current == null) {
                reset()
                return@animate
            }
            HapticChoices.constantFor("land", Build.VERSION.SDK_INT)?.let(owner::performHapticFeedback)
            val (canGoBack, canGoForward) = history(current)
            if (PageSwipe.isPastHistory(swiped, canGoBack, canGoForward)) {
                settling = SwipeSettle.PastHistory
                onSwipedPastHistory?.invoke(swiped)
                settle = scope.launch {
                    delay(PAST_HISTORY_HOLD_MILLIS)
                    reset()
                }
                return@animate
            }
            if (swiped == SwipeDirection.Back) current.goBack() else current.goForward()
            host.translationX = 0f
            pageShade.visibility = View.GONE
            val target = if (swiped == SwipeDirection.Back) backTarget else forwardTarget
            target.translationX = 0f
            target.shade(0f)
            settling = SwipeSettle.InHistory
            settle = scope.launch {
                delay(SETTLE_DELAY_MILLIS)
                animate(1f, 0f, FADE_MILLIS, { target.alpha = it }) { reset() }
            }
        }
    }

    private fun beginPull() {
        busy = true
        crossed = false
        indicator.visibility = View.VISIBLE
        indicator.refreshing = false
        showPull(0f)
    }

    private fun followPull(pulledDp: Float) {
        showPull(PullToRefreshRules.distance(pulledDp))
        val past = PullToRefreshRules.triggers(pull)
        if (past && !crossed) HapticChoices.constantFor("thresholdArm", Build.VERSION.SDK_INT)?.let(owner::performHapticFeedback)
        crossed = past
    }

    private fun showPull(distance: Float) {
        pull = distance
        host.translationY = distance * density
        indicator.translationY = (distance - PullToRefreshRules.HOLD_DP) / 2f * density + 8 * density
        indicator.turn = (distance / PullToRefreshRules.TRIGGER_DP).coerceIn(0f, 1f)
        indicator.alpha = if (indicator.refreshing) 1f else (distance / PullToRefreshRules.TRIGGER_DP).coerceIn(0.2f, 1f)
        if (distance <= 0.5f && !indicator.refreshing) indicator.visibility = View.INVISIBLE else indicator.visibility = View.VISIBLE
    }

    private fun finishPull(current: Page?) {
        val state = current?.state?.value
        if (current == null || state == null || state.isLoading || !PullToRefreshRules.triggers(pull)) {
            animate(pull, 0f, PageSettle.pull.durationMillis, ::showPull, PageSettle.pull.interpolator) { reset() }
            return
        }
        indicator.refreshing = true
        current.reload()
        animate(pull, PullToRefreshRules.HOLD_DP, PageSettle.pull.durationMillis, ::showPull, PageSettle.pull.interpolator) {}
        settle = scope.launch {
            val ended = current.state.awaitPullReload(state)
            if (ended == PullEnd.TimedOut && !current.isPrivate) {
                PendingCounts.counter(context.applicationContext, "pull_refresh_timeouts")()
            }
            indicator.refreshing = false
            animate(pull, 0f, PageSettle.pull.durationMillis, ::showPull, PageSettle.pull.interpolator) { reset() }
        }
    }

    private fun stopAnimation() {
        animation?.apply {
            removeAllListeners()
            removeAllUpdateListeners()
            cancel()
        }
        animation = null
    }

    private fun animate(from: Float, to: Float, millis: Long, step: (Float) -> Unit, curve: android.animation.TimeInterpolator? = null, done: () -> Unit) {
        stopAnimation()
        ValueAnimator.ofFloat(from, to).apply {
            duration = millis
            if (curve != null) interpolator = curve
            addUpdateListener { step(it.animatedValue as Float) }
            addListener(object : android.animation.AnimatorListenerAdapter() {
                override fun onAnimationEnd(animation: android.animation.Animator) {
                    this@PageGestures.animation = null
                    done()
                }
            })
            animation = this
            start()
        }
    }

    private fun reset() {
        busy = false
        settling = null
        direction = null
        progress = 0f
        pull = 0f
        host.translationX = 0f
        host.translationY = 0f
        backTarget.visibility = View.GONE
        forwardTarget.visibility = View.GONE
        pageShade.visibility = View.GONE
        indicator.refreshing = false
        indicator.visibility = View.INVISIBLE
    }

    var surfaceColor: Int? = null

    private fun surface(): Int = surfaceColor ?: if (isDark()) Color.BLACK else Color.WHITE

    private fun isDark(): Boolean = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES

    private class Target(context: Context) : FrameLayout(context) {
        private val shadeView = View(context).apply { setBackgroundColor(Color.BLACK); alpha = 0f }

        init {
            visibility = GONE
            importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            addView(shadeView, LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        }

        fun setColor(color: Int) = setBackgroundColor(color)

        fun shade(amount: Float) {
            shadeView.alpha = amount
        }
    }

    private class RefreshIndicator(context: Context) : View(context) {
        private val density = context.resources.displayMetrics.density
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 2 * density
            strokeCap = Paint.Cap.ROUND
        }
        private val refreshIcon = checkNotNull(context.getDrawable(R.drawable.phone_refresh)).mutate()
        private val bounds = RectF()
        private var spin: ValueAnimator? = null
        private var spinAngle = 0f

        var turn: Float = 0f
            set(value) {
                field = value
                invalidate()
            }

        var refreshing: Boolean = false
            set(value) {
                if (field == value) return
                field = value
                spin?.cancel()
                spin = if (value) {
                    ValueAnimator.ofFloat(0f, 360f).apply {
                        duration = 900
                        repeatCount = ValueAnimator.INFINITE
                        interpolator = android.view.animation.LinearInterpolator()
                        addUpdateListener {
                            spinAngle = it.animatedValue as Float
                            invalidate()
                        }
                        start()
                    }
                } else {
                    null
                }
                invalidate()
            }

        init {
            visibility = INVISIBLE
            contentDescription = context.getString(R.string.phone_reloading)
        }

        internal val isSpinning: Boolean get() = spin?.isRunning == true

        override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
            super.onSizeChanged(w, h, oldw, oldh)
            val left = (w - refreshIcon.intrinsicWidth) / 2
            val top = (h - refreshIcon.intrinsicHeight) / 2
            refreshIcon.setBounds(left, top, left + refreshIcon.intrinsicWidth, top + refreshIcon.intrinsicHeight)
        }

        override fun onVisibilityChanged(changedView: View, visibility: Int) {
            super.onVisibilityChanged(changedView, visibility)
            if (refreshing && !isShown) spin?.pause() else if (refreshing) spin?.resume()
        }

        override fun onDraw(canvas: Canvas) {
            val color = SYSTEM_GREY
            if (refreshing) {
                paint.color = color
                val inset = 6 * density
                bounds.set(inset, inset, width - inset, height - inset)
                canvas.drawArc(bounds, spinAngle, 270f, false, paint)
                return
            }
            refreshIcon.setTint(color)
            canvas.save()
            canvas.rotate(turn * 360f, refreshIcon.bounds.exactCenterX(), refreshIcon.bounds.exactCenterY())
            refreshIcon.draw(canvas)
            canvas.restore()
        }

        override fun onDetachedFromWindow() {
            spin?.cancel()
            super.onDetachedFromWindow()
        }
    }

    private companion object {
        const val INDICATOR_DP = 28f
        const val SETTLE_DELAY_MILLIS = 250L
        const val FADE_MILLIS = 200L
        const val PAST_HISTORY_HOLD_MILLIS = 700L
        val SYSTEM_GREY = 0xFF8E8E93.toInt()
    }
}

internal enum class PullEnd { Committed, Unstarted, TimedOut }

internal suspend fun StateFlow<PageState>.awaitPullReload(pulled: PageState): PullEnd {
    val ended = { now: PageState -> PullToRefreshRules.ends(pulled.visibleCommits, now.visibleCommits, pulled.loadCompletions, now.loadCompletions) }
    return withTimeoutOrNull(PullToRefreshRules.TIMEOUT_MILLIS) {
        withTimeoutOrNull(PullToRefreshRules.START_GRACE_MILLIS) { first { it.isLoading || ended(it) } } ?: return@withTimeoutOrNull PullEnd.Unstarted
        first(ended)
        PullEnd.Committed
    } ?: PullEnd.TimedOut
}

internal object PageSettle {
    const val SWIPE_RESPONSE_SECONDS = 0.15
    const val PULL_RESPONSE_SECONDS = 0.3

    val swipe = MotionCurve.Spring(SWIPE_RESPONSE_SECONDS, 1.0)
    val pull = MotionCurve.Spring(PULL_RESPONSE_SECONDS, 1.0)
}
