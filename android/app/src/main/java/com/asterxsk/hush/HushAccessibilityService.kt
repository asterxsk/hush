package com.asterxsk.hush

import android.accessibilityservice.AccessibilityService
import android.content.Context
import android.content.Intent
import android.graphics.*
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import android.widget.Toast
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin

class HushAccessibilityService : AccessibilityService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var wm: WindowManager
    private var pill: DictationCircle? = null
    private var attached = false
    private var isDragging = false
    private var lastLayoutX = Int.MIN_VALUE
    private var lastLayoutY = Int.MIN_VALUE
    private var focused: AccessibilityNodeInfo? = null
    private var imeTop: Int? = null
    private val settings get() = HushEngineController.settings
    private val handler = Handler(Looper.getMainLooper())
    private var params = WindowManager.LayoutParams()

    override fun onServiceConnected() {
        enabled.value = true
        wm = getSystemService(WindowManager::class.java)
        HushEngineController.onTranscript = { insert(it) }
        val size = dp(52)
        pill = DictationCircle(this)
        params = WindowManager.LayoutParams(
            size,
            size,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.LEFT
            title = "Hush dictation"
        }
        scope.launch { HushEngineController.state.collect { update() } }
        scope.launch { settings.changes.collect { update() } }
        update()
        maybeReturnToApp()
    }

    private fun maybeReturnToApp() {
        val prefs = getSharedPreferences("hush", Context.MODE_PRIVATE)
        val requestedAt = prefs.getLong(PREF_RETURN_TO_APP_AT, 0L)
        if (requestedAt <= 0L) return
        prefs.edit().remove(PREF_RETURN_TO_APP_AT).apply()
        val elapsed = System.currentTimeMillis() - requestedAt
        if (elapsed in 0L..RETURN_TO_APP_WINDOW_MS) {
            handler.postDelayed({
                runCatching {
                    startActivity(
                        Intent(this, MainActivity::class.java).addFlags(
                            Intent.FLAG_ACTIVITY_NEW_TASK or
                                Intent.FLAG_ACTIVITY_CLEAR_TOP or
                                Intent.FLAG_ACTIVITY_SINGLE_TOP,
                        ),
                    )
                }
            }, 150L)
        }
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event?.packageName == packageName && event.className == DictationCircle::class.java.name) return
        val node = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
        if (node?.isEditable == true) {
            focused?.recycle()
            focused = AccessibilityNodeInfo.obtain(node)
        }
        node?.recycle()
        imeTop = windows
            .firstOrNull { it.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD }
            ?.let { Rect().apply { it.getBoundsInScreen(this) }.top }
        update()
    }

    private fun dp(n: Int) = (n * resources.displayMetrics.density).roundToInt()

    private fun screenBounds(): Pair<Int, Int> {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val bounds = wm.currentWindowMetrics.bounds
            bounds.width() to bounds.height()
        } else {
            val dm = resources.displayMetrics
            dm.widthPixels to dm.heightPixels
        }
    }

    private fun update() {
        if (!::wm.isInitialized || isDragging) return
        val stage = HushEngineController.state.value.stage
        val active = stage in ACTIVE_STAGES
        val visibility = settings.string("visibility", PillVisibility.WHEN_KEYBOARD_OPEN.name)
        val show = active ||
            visibility == PillVisibility.ALWAYS.name ||
            (visibility != PillVisibility.HIDDEN.name && imeTop != null)
        val view = pill ?: return

        if (show) {
            val (screenW, screenH) = screenBounds()
            val maxX = maxOf(0, screenW - params.width)
            val minY = dp(24)
            val maxY = maxOf(minY, screenH - params.height)
            val targetX: Int
            val targetY: Int
            if (settings.bool("pill_custom_pos", false)) {
                targetX = settings.int("pill_pos_x", 0).coerceIn(0, maxX)
                targetY = settings.int("pill_pos_y", minY).coerceIn(minY, maxY)
            } else {
                targetX = when (settings.string("dock", "Right")) {
                    "Left" -> dp(16)
                    "Center" -> (screenW - params.width) / 2
                    else -> screenW - params.width - dp(16)
                }.coerceIn(0, maxX)
                targetY = ((imeTop ?: (screenH - dp(88))) - params.height - dp(12)).coerceIn(minY, maxY)
            }

            if (!attached) {
                params.x = targetX
                params.y = targetY
                lastLayoutX = targetX
                lastLayoutY = targetY
                runCatching {
                    wm.addView(view, params)
                    attached = true
                    view.animate().cancel()
                    view.alpha = 0f
                    view.scaleX = 0.85f
                    view.scaleY = 0.85f
                    view.animate().alpha(1f).scaleX(1f).scaleY(1f).setDuration(140).start()
                }
            } else if (targetX != lastLayoutX || targetY != lastLayoutY) {
                params.x = targetX
                params.y = targetY
                lastLayoutX = targetX
                lastLayoutY = targetY
                runCatching { wm.updateViewLayout(view, params) }
            }
            view.invalidate()
        } else if (attached) {
            view.animate().alpha(0f).scaleX(0.9f).scaleY(0.9f).setDuration(120).withEndAction {
                val curStage = HushEngineController.state.value.stage
                val curVis = settings.string("visibility", PillVisibility.WHEN_KEYBOARD_OPEN.name)
                if (attached && curStage !in ACTIVE_STAGES && (curVis == PillVisibility.HIDDEN.name || imeTop == null)) {
                    runCatching { wm.removeView(view) }
                    attached = false
                    lastLayoutX = Int.MIN_VALUE
                    lastLayoutY = Int.MIN_VALUE
                }
            }.start()
        }
    }

    private fun insert(transcript: String) {
        val text = transcript
        val node = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)?.takeIf { it.isEditable }
            ?: focused?.takeIf { it.refresh() && it.isEditable && it.isVisibleToUser }
        if (settings.string("insertion", "Smart Insert") == "Clipboard Only" || node == null) {
            copyText(this, text)
            Toast.makeText(this, "Dictation copied to clipboard", Toast.LENGTH_SHORT).show()
            return
        }
        var inserted = false
        if (settings.string("insertion", "Smart Insert") == "Smart Insert") {
            val current = if (node.isShowingHintText || node.text == node.hintText) "" else node.text?.toString().orEmpty()
            val splice = TextInsertion.splice(current, text, node.textSelectionStart, node.textSelectionEnd)
            inserted = node.performAction(
                AccessibilityNodeInfo.ACTION_SET_TEXT,
                Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, splice.first) },
            )
            if (inserted) {
                node.performAction(
                    AccessibilityNodeInfo.ACTION_SET_SELECTION,
                    Bundle().apply {
                        putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, splice.second)
                        putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, splice.second)
                    },
                )
            }
        }
        if (!inserted) {
            val clipboard = getSystemService(android.content.ClipboardManager::class.java)
            val previous = runCatching { clipboard.primaryClip }.getOrNull()
            copyText(this, text)
            val pasted = node.performAction(AccessibilityNodeInfo.ACTION_PASTE)
            if (pasted && settings.bool("restore_clipboard", true)) {
                handler.postDelayed({
                    val current = clipboard.primaryClip?.getItemAt(0)?.text?.toString()
                    if (current == text) {
                        if (previous != null) clipboard.setPrimaryClip(previous)
                        else if (Build.VERSION.SDK_INT >= 28) clipboard.clearPrimaryClip()
                    }
                }, 1200)
            }
            if (!pasted) Toast.makeText(this, "Dictation copied — paste into your text field", Toast.LENGTH_SHORT).show()
        }
    }

    override fun onInterrupt() {
        HushEngineController.cancel()
    }

    override fun onDestroy() {
        enabled.value = false
        HushEngineController.onTranscript = null
        if (attached) runCatching { wm.removeView(pill) }
        attached = false
        isDragging = false
        focused?.recycle()
        scope.cancel()
        super.onDestroy()
    }

    companion object {
        val enabled = MutableStateFlow(false)
        private val ACTIVE_STAGES = setOf("Recording", "Loading", "Transcribing", "Cancelling")
        private const val PREF_RETURN_TO_APP_AT = "accessibility_return_requested_at"
        private const val RETURN_TO_APP_WINDOW_MS = 5 * 60 * 1000L

        fun requestReturnToApp(context: Context) {
            context.applicationContext
                .getSharedPreferences("hush", Context.MODE_PRIVATE)
                .edit()
                .putLong(PREF_RETURN_TO_APP_AT, System.currentTimeMillis())
                .apply()
        }
    }

    private inner class DictationCircle(context: Context) : View(context) {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        private var smoothLevel = 0f
        private val smoothBars = FloatArray(7)
        private var downX = 0f
        private var downY = 0f
        private var startParamX = 0
        private var startParamY = 0
        private var dragging = false
        private var held = false
        private var wasRecording = false
        private var wasBusy = false
        private val hold = Runnable {
            if (!dragging && settings.string("activation", "Auto (Tap / Hold)") != "Toggle") {
                held = true
                HushEngineController.startRecording()
            }
        }

        init {
            contentDescription = "Hush dictation. Tap to record, drag to move."
            elevation = dp(8).toFloat()
            isClickable = true
        }

        override fun onDraw(canvas: Canvas) {
            val d = resources.displayMetrics.density
            val w = width.toFloat()
            val h = height.toFloat()
            val cx = w / 2f
            val cy = h / 2f
            val radius = minOf(w, h) / 2f - 2f * d
            val stage = HushEngineController.state.value.stage

            // Circular dark backdrop
            paint.shader = null
            paint.style = Paint.Style.FILL
            paint.color = Color.argb(245, 11, 11, 14)
            canvas.drawCircle(cx, cy, radius, paint)

            // Subtle circular border matching Hush aesthetic
            val borderColors = when (stage) {
                "Recording" -> intArrayOf(Color.argb(200, 250, 250, 255), Color.argb(120, 161, 161, 170))
                "Loading" -> intArrayOf(Color.argb(190, 245, 205, 110), Color.argb(110, 180, 132, 46))
                "Error", "No Model" -> intArrayOf(Color.argb(180, 245, 158, 11), Color.argb(110, 146, 64, 14))
                else -> intArrayOf(Color.rgb(75, 75, 85), Color.rgb(40, 40, 47))
            }
            paint.shader = LinearGradient(0f, cy - radius, 0f, cy + radius, borderColors, null, Shader.TileMode.CLAMP)
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = 1.25f * d
            canvas.drawCircle(cx, cy, radius, paint)
            paint.shader = null
            paint.style = Paint.Style.FILL

            val tick = SystemClock.uptimeMillis() / 160.0
            when (stage) {
                "Recording" -> {
                    val rawLevel = HushEngineController.recorder.level.value.coerceIn(0f, 1f)
                    val rate = if (rawLevel > smoothLevel) 0.45f else 0.20f
                    smoothLevel += (rawLevel - smoothLevel) * rate

                    val useSeven = settings.string("style", "Minimal") == "Waveform"
                    val weights = if (useSeven) WAVE_WEIGHTS_7 else WAVE_WEIGHTS_5
                    val phases = if (useSeven) WAVE_PHASES_7 else WAVE_PHASES_5
                    val count = weights.size
                    val barW = (if (useSeven) 2.2f else 2.6f) * d
                    val step = (if (useSeven) 4.2f else 5.4f) * d
                    val x0 = cx - ((count - 1) / 2f) * step
                    val minH = barW
                    val maxH = radius * 1.18f

                    paint.color = Color.rgb(250, 250, 255)
                    for (i in 0 until count) {
                        val ripple = 0.76f + 0.24f * sin(tick * 2.2 + phases[i]).toFloat()
                        val breath = 0.06f * (sin(tick * 1.3 + phases[i]).toFloat() * 0.5f + 0.5f)
                        val goal = (smoothLevel * weights[i] * ripple + breath).coerceIn(0f, 1f)
                        smoothBars[i] += (goal - smoothBars[i]) * 0.45f
                        val bh = minH + smoothBars[i] * (maxH - minH)
                        val bx = x0 + i * step
                        canvas.drawRoundRect(
                            bx - barW / 2f,
                            cy - bh / 2f,
                            bx + barW / 2f,
                            cy + bh / 2f,
                            barW / 2f,
                            barW / 2f,
                            paint,
                        )
                    }
                }
                "Transcribing", "Loading", "Cancelling" -> {
                    smoothLevel = 0f
                    smoothBars.fill(0f)
                    val count = 3
                    val dotW = 2.8f * d
                    val step = 7.2f * d
                    val x0 = cx - ((count - 1) / 2f) * step
                    val speed = if (stage == "Loading") 0.8 else 1.4
                    for (i in 0 until count) {
                        val wave = (sin(tick * speed - i * 0.7) * 0.5 + 0.5).toFloat()
                        val bh = dotW + wave * (if (stage == "Transcribing") 5.5f else 2.2f) * d
                        paint.color = when (stage) {
                            "Loading" -> Color.argb((130 + 115 * wave).roundToInt(), 245, 205, 110)
                            "Cancelling" -> Color.argb(160, 138, 138, 147)
                            else -> {
                                val tone = (155 + 100 * wave).roundToInt()
                                Color.argb((160 + 95 * wave).roundToInt(), tone, tone, minOf(255, tone + 4))
                            }
                        }
                        val bx = x0 + i * step
                        canvas.drawRoundRect(
                            bx - dotW / 2f,
                            cy - bh / 2f,
                            bx + dotW / 2f,
                            cy + bh / 2f,
                            dotW / 2f,
                            dotW / 2f,
                            paint,
                        )
                    }
                }
                else -> {
                    smoothLevel = 0f
                    smoothBars.fill(0f)
                    // Iconic 4-bar Hush logo centered inside the circle
                    val barW = 3.2f * d
                    val step = 6.2f * d
                    val x0 = cx - 1.5f * step
                    for (i in LOGO_BAR_HEIGHTS.indices) {
                        val bh = LOGO_BAR_HEIGHTS[i] * d
                        paint.color = if (i == 0 || i == 3) Color.rgb(161, 161, 170) else Color.rgb(250, 250, 250)
                        val bx = x0 + i * step
                        canvas.drawRoundRect(
                            bx - barW / 2f,
                            cy - bh / 2f,
                            bx + barW / 2f,
                            cy + bh / 2f,
                            barW / 2f,
                            barW / 2f,
                            paint,
                        )
                    }
                }
            }

            if (isAttachedToWindow && stage in ACTIVE_STAGES) {
                postInvalidateDelayed(24)
            }
        }

        override fun performClick(): Boolean {
            super.performClick()
            return true
        }

        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = event.rawX
                    downY = event.rawY
                    startParamX = params.x
                    startParamY = params.y
                    dragging = false
                    held = false
                    val stage = HushEngineController.state.value.stage
                    wasRecording = stage == "Recording"
                    wasBusy = stage in listOf("Loading", "Transcribing", "Cancelling")
                    if (!wasRecording && !wasBusy && HushEngineController.selectedModel() != null) {
                        val activation = settings.string("activation", "Auto (Tap / Hold)")
                        if (activation == "Push to Talk") {
                            handler.postDelayed(hold, 140)
                        } else if (activation == "Auto (Tap / Hold)") {
                            handler.postDelayed(hold, 320)
                        }
                    }
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = event.rawX - downX
                    val dy = event.rawY - downY
                    if (!dragging && !held && hypot(dx, dy) > dp(8)) {
                        dragging = true
                        isDragging = true
                        handler.removeCallbacks(hold)
                    }
                    if (dragging) {
                        val (screenW, screenH) = screenBounds()
                        val minY = dp(24)
                        params.x = (startParamX + dx.roundToInt()).coerceIn(0, maxOf(0, screenW - params.width))
                        params.y = (startParamY + dy.roundToInt()).coerceIn(minY, maxOf(minY, screenH - params.height))
                        lastLayoutX = params.x
                        lastLayoutY = params.y
                        runCatching { wm.updateViewLayout(this, params) }
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    handler.removeCallbacks(hold)
                    if (dragging) {
                        dragging = false
                        isDragging = false
                        settings.setAll(
                            "pill_custom_pos" to true,
                            "pill_pos_x" to params.x,
                            "pill_pos_y" to params.y,
                        )
                    } else if (held) {
                        held = false
                        HushEngineController.stopRecording()
                    } else if (event.actionMasked == MotionEvent.ACTION_UP) {
                        performClick()
                        when {
                            wasRecording -> HushEngineController.stopRecording()
                            wasBusy -> HushEngineController.cancel()
                            HushEngineController.selectedModel() == null ||
                                HushEngineController.state.value.stage in listOf("No Model", "Error") -> {
                                startActivity(
                                    Intent(this@HushAccessibilityService, MainActivity::class.java)
                                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                                )
                            }
                            else -> HushEngineController.startRecording()
                        }
                    }
                }
            }
            return true
        }
    }
}

private val LOGO_BAR_HEIGHTS = floatArrayOf(10.5f, 21f, 15f, 7.5f)
private val WAVE_WEIGHTS_5 = floatArrayOf(0.40f, 0.76f, 1.0f, 0.76f, 0.40f)
private val WAVE_PHASES_5 = floatArrayOf(0.0f, 0.9f, 1.8f, 0.9f, 0.0f)
private val WAVE_WEIGHTS_7 = floatArrayOf(0.30f, 0.56f, 0.84f, 1.0f, 0.84f, 0.56f, 0.30f)
private val WAVE_PHASES_7 = floatArrayOf(0.0f, 0.7f, 1.4f, 2.1f, 1.4f, 0.7f, 0.0f)

object TextInsertion {
    fun splice(current: String, insertion: String, selectionStart: Int, selectionEnd: Int): Pair<String, Int> {
        val a = if (selectionStart < 0) current.length else selectionStart.coerceIn(0, current.length)
        val b = if (selectionEnd < 0) a else selectionEnd.coerceIn(0, current.length)
        val start = minOf(a, b)
        val end = maxOf(a, b)
        return current.take(start) + insertion + current.drop(end) to start + insertion.length
    }
}
