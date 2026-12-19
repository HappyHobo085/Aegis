// Design notes: src-tauri/DESIGN-NOTES.md § gen/android/app/src/main/java/com/aegis/browser/GestureContainer.kt
package com.aegis.browser

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.os.Build
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.widget.FrameLayout
import kotlin.math.abs
import kotlin.math.min

class GestureContainer(context: Context, private val host: GestureHost) : FrameLayout(context) {

  interface GestureHost {
    fun gestureCanGoBack(): Boolean
    fun gestureCanGoForward(): Boolean
    fun gestureAtTop(): Boolean
    fun gestureActiveTabId(): Int
    fun gestureBack()
    fun gestureForward()
    fun gestureReload()
  }

  private enum class Mode { NONE, BACK, FORWARD, REFRESH }

  private val density = resources.displayMetrics.density
  private val edgePx = 20f * density
  private val slop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()
  private val pullMaxPx = 140f * density
  private val exclusionBudgetPx = 200f * density

  private var mode = Mode.NONE
  private var startX = 0f
  private var startY = 0f
  private var curX = 0f
  private var curY = 0f
  private var refreshing = false
  private var refreshTabId = -1
  private val refreshTimeout = Runnable { stopRefresh(refreshTabId) }
  private var spin = 0f

  private val disc = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.parseColor("#1f6feb") }
  private val glyph = Paint(Paint.ANTI_ALIAS_FLAG).apply {
    color = Color.WHITE; style = Paint.Style.STROKE; strokeWidth = 2.5f * density
    strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND
  }
  private val arc = Paint(Paint.ANTI_ALIAS_FLAG).apply {
    color = Color.WHITE; style = Paint.Style.STROKE; strokeWidth = 3f * density; strokeCap = Paint.Cap.ROUND
  }

  private fun hDistance() = min(0.25f * width, 96f * density)
  private fun pullThreshold() = 96f * density

  override fun onSizeChanged(w: Int, h: Int, ow: Int, oh: Int) {
    super.onSizeChanged(w, h, ow, oh)
    updateGestureExclusion()
  }

  fun updateGestureExclusion() {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
    val h = height
    val e = edgePx.toInt()
    val cap = min(h, exclusionBudgetPx.toInt())
    val rects = ArrayList<Rect>(2)
    if (host.gestureCanGoBack()) rects.add(Rect(0, h - cap, e, h))
    if (host.gestureCanGoForward()) rects.add(Rect(width - e, h - cap, width, h))
    systemGestureExclusionRects = rects
  }

  override fun onInterceptTouchEvent(ev: MotionEvent): Boolean {
    when (ev.actionMasked) {
      MotionEvent.ACTION_DOWN -> {
        if (!refreshing) mode = Mode.NONE
        startX = ev.x; startY = ev.y; curX = ev.x; curY = ev.y
      }
      MotionEvent.ACTION_MOVE -> {
        if (ev.pointerCount > 1 || refreshing) return false
        val dx = ev.x - startX
        val dy = ev.y - startY
        if (startX <= edgePx && dx > slop && dx > abs(dy) && host.gestureCanGoBack()) {
          mode = Mode.BACK; curX = ev.x; curY = ev.y; return true
        }
        if (startX >= width - edgePx && -dx > slop && abs(dx) > abs(dy) && host.gestureCanGoForward()) {
          mode = Mode.FORWARD; curX = ev.x; curY = ev.y; return true
        }
        if (dy > slop && dy > abs(dx) && host.gestureAtTop()) {
          mode = Mode.REFRESH; curX = ev.x; curY = ev.y; return true
        }
      }
      MotionEvent.ACTION_CANCEL -> { mode = Mode.NONE }
    }
    return false
  }

  override fun onTouchEvent(ev: MotionEvent): Boolean {
    if (mode == Mode.NONE) return false
    when (ev.actionMasked) {
      MotionEvent.ACTION_MOVE -> { curX = ev.x; curY = ev.y; invalidate() }
      MotionEvent.ACTION_UP -> finishGesture()
      MotionEvent.ACTION_CANCEL -> { mode = Mode.NONE; invalidate() }
    }
    return true
  }

  private fun finishGesture() {
    when (mode) {
      Mode.BACK -> { if (curX - startX >= hDistance()) host.gestureBack(); mode = Mode.NONE }
      Mode.FORWARD -> { if (startX - curX >= hDistance()) host.gestureForward(); mode = Mode.NONE }
      Mode.REFRESH -> {
        if (curY - startY >= pullThreshold()) {
          startRefresh(host.gestureActiveTabId())
        } else {
          mode = Mode.NONE
        }
      }
      else -> mode = Mode.NONE
    }
    invalidate()
  }

  private fun startRefresh(tabId: Int) {
    refreshing = true
    refreshTabId = tabId
    spin = 0f
    postInvalidateOnAnimation()
    removeCallbacks(refreshTimeout)
    postDelayed(refreshTimeout, REFRESH_TIMEOUT_MS)
  }

  fun stopRefresh(tabId: Int) {
    if (refreshTabId == tabId) clearRefresh()
  }

  fun cancelRefresh() = clearRefresh()

  private fun clearRefresh() {
    removeCallbacks(refreshTimeout)
    refreshTabId = -1
    if (!refreshing) return
    refreshing = false
    mode = Mode.NONE
    invalidate()
  }

  override fun dispatchDraw(canvas: Canvas) {
    super.dispatchDraw(canvas)
    when (mode) {
      Mode.BACK, Mode.FORWARD -> drawArrow(canvas)
      Mode.REFRESH -> drawSpinner(canvas)
      else -> {}
    }
  }

  private fun drawSpinner(canvas: Canvas) {
    val r = 16f * density
    val cx = width / 2f
    val cy: Float
    if (refreshing) {
      disc.alpha = 255
      cy = pullThreshold() * 0.5f
      spin = (spin + 9f) % 360f
      canvas.drawCircle(cx, cy, r + 3f * density, disc)
      canvas.drawArc(RectF(cx - r, cy - r, cx + r, cy + r), spin, 270f, false, arc)
      postInvalidateOnAnimation()
    } else {
      val pull = curY - startY
      cy = min(pull * 0.5f, pullMaxPx)
      val progress = min(pull / pullThreshold(), 1f).coerceAtLeast(0f)
      disc.alpha = (160 + 95 * progress).toInt().coerceIn(0, 255)
      canvas.drawCircle(cx, cy, r + 3f * density, disc)
      canvas.drawArc(RectF(cx - r, cy - r, cx + r, cy + r), -90f, progress * 300f, false, arc)
    }
  }

  private fun drawArrow(canvas: Canvas) {
    val travel = if (mode == Mode.BACK) curX - startX else startX - curX
    val progress = min(travel / hDistance(), 1f).coerceAtLeast(0f)
    val r = 18f * density
    val cy = curY.coerceIn(r, height - r)
    val cx = if (mode == Mode.BACK) r + progress * 10f * density
             else width - r - progress * 10f * density
    disc.alpha = (160 + 95 * progress).toInt().coerceIn(0, 255)
    canvas.drawCircle(cx, cy, r, disc)
    val a = 6f * density
    val p = Path()
    if (mode == Mode.BACK) { p.moveTo(cx + a, cy - a); p.lineTo(cx - a, cy); p.lineTo(cx + a, cy + a) }
    else { p.moveTo(cx - a, cy - a); p.lineTo(cx + a, cy); p.lineTo(cx - a, cy + a) }
    canvas.drawPath(p, glyph)
  }

  companion object {
    private const val REFRESH_TIMEOUT_MS = 15_000L
  }
}
