package com.ardia.logins

import android.content.Context
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.FrameLayout
import android.widget.TextView
import androidx.core.view.AccessibilityDelegateCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.accessibility.AccessibilityNodeInfoCompat
import com.ardia.browser.R
import kotlin.math.roundToInt

class LoginFillChip(private val context: Context) {
    private val density = context.resources.displayMetrics.density
    private var navigationBottom = 0

    var bottomRoomDp: Int = DEFAULT_BOTTOM_ROOM_DP
        set(value) {
            field = value
            place()
        }

    val view: TextView = TextView(context).apply {
        isClickable = true
        isFocusable = true
        isFocusableInTouchMode = false
        minWidth = px(MIN_WIDTH_DP)
        minHeight = px(HEIGHT_DP)
        setTextColor(Color.WHITE)
        textSize = 15f
        gravity = Gravity.CENTER
        setPadding(px(18f), 0, px(18f), 0)
        background = GradientDrawable().apply {
            cornerRadius = HEIGHT_DP * density / 2
            setColor(0xE6202124.toInt())
        }
        elevation = ELEVATION_DP * density
        visibility = View.GONE
        ViewCompat.setAccessibilityDelegate(this, object : AccessibilityDelegateCompat() {
            override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfoCompat) {
                super.onInitializeAccessibilityNodeInfo(host, info)
                info.className = Button::class.java.name
            }
        })
        ViewCompat.setOnApplyWindowInsetsListener(this) { _, insets ->
            navigationBottom = insets.getInsets(WindowInsetsCompat.Type.navigationBars() or WindowInsetsCompat.Type.ime()).bottom
            place()
            insets
        }
    }

    fun layoutParams(): FrameLayout.LayoutParams =
        FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, px(HEIGHT_DP), Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL).apply { bottomMargin = margin() }

    fun offer(offer: PageLogins.Offer?, onTap: () -> Unit) {
        if (offer == null) {
            view.setOnClickListener(null)
            view.visibility = View.GONE
            return
        }
        val label = context.getString(if (offer.usernameOnly) R.string.ardia_logins_fill_username else R.string.ardia_logins_fill)
        view.text = label
        view.contentDescription = label
        view.setOnClickListener { onTap() }
        place()
        view.visibility = View.VISIBLE
        view.bringToFront()
    }

    private fun place() {
        val params = view.layoutParams as? FrameLayout.LayoutParams ?: return
        val wanted = margin()
        if (params.bottomMargin == wanted) return
        params.bottomMargin = wanted
        view.layoutParams = params
    }

    private fun margin(): Int = navigationBottom + px(bottomRoomDp.toFloat()) + px(MARGIN_DP)

    private fun px(dp: Float): Int = (dp * density).roundToInt()

    companion object {
        const val DEFAULT_BOTTOM_ROOM_DP = 72
        private const val HEIGHT_DP = 48f
        private const val MIN_WIDTH_DP = 48f
        private const val MARGIN_DP = 12f
        private const val ELEVATION_DP = 16f
    }
}
