package com.asterxsk.hush

import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.accessibilityservice.AccessibilityService
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.provider.Settings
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
import android.view.animation.LinearInterpolator
import android.widget.Toast
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin

class HushAccessibilityService : AccessibilityService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var wm: WindowManager
    private var pill: DictationCircle? = null
    private var attached = false
    private var hiding = false
    private var isDragging = false
    private var circleSize = 0
    private var animMargin = 0
    private var lastLayoutX = Int.MIN_VALUE
    private var lastLayoutY = Int.MIN_VALUE
    private var focused: AccessibilityNodeInfo? = null
    private var imeTop: Int? = null
    private val settings get() = HushEngineController.settings
    private val handler = Handler(Looper.getMainLooper())
    private var params = WindowManager.LayoutParams()
    private var pendingClipboardClear: Runnable? = null
    private var pausing = false

    override fun onServiceConnected() {
        enabled.value = true
        pausing = false
        runCatching { getSystemService(NotificationManager::class.java).cancel(PAUSE_NOTIFICATION_ID) }
        wm = getSystemService(WindowManager::class.java)
        HushEngineController.onTranscript = { insert(it) }
        circleSize = dp(52)
        animMargin = dp(12)
        val windowSize = circleSize + animMargin * 2
        pill = DictationCircle(this)
        params = WindowManager.LayoutParams(
            windowSize,
            windowSize,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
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
        if (pausing) return
        if (event?.packageName == packageName && event.className == DictationCircle::class.java.name) return
        val root = rootInActiveWindow
        if (event != null && maybePauseForSensitiveApp(event, root)) return
        val node = root?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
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

    /**
     * Banking and UPI apps (super.money, many bank apps) block payments while any third-party
     * accessibility service is on. When one of them comes to the front, Hush turns its own
     * accessibility service off with [disableSelf] and posts a notification to turn it back on.
     */
    private fun maybePauseForSensitiveApp(event: AccessibilityEvent, root: AccessibilityNodeInfo?): Boolean {
        if (!settings.bool(PREF_AUTO_PAUSE, true)) return false
        val foreground = when (event.eventType) {
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED -> event.packageName
            AccessibilityEvent.TYPE_WINDOWS_CHANGED -> root?.packageName
            else -> null
        } ?: return false
        if (!SensitiveApps.isSensitive(foreground, packageName)) return false
        pausing = true
        val pkg = foreground.toString()
        if (HushEngineController.state.value.stage in ACTIVE_STAGES) HushEngineController.cancel()
        val label = appLabel(pkg) ?: "a banking or payment app"
        notifyPaused(label)
        Toast.makeText(this, "Hush turned off for $label", Toast.LENGTH_SHORT).show()
        disableSelf()
        return true
    }

    private fun appLabel(pkg: String): String? = runCatching {
        packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString()
    }.getOrNull()?.takeIf { it.isNotBlank() }

    private fun notifyPaused(label: String) {
        runCatching {
            val nm = getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(PAUSE_CHANNEL_ID, "Paused for banking apps", NotificationManager.IMPORTANCE_DEFAULT).apply {
                    description = "Shown when Hush turns itself off for a banking or UPI app"
                    setSound(null, null)
                },
            )
            val open = PendingIntent.getActivity(
                this,
                0,
                reenableIntent(this),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            val notification = Notification.Builder(this, PAUSE_CHANNEL_ID)
                .setSmallIcon(android.R.drawable.ic_btn_speak_now)
                .setContentTitle("Hush turned off for $label")
                .setContentText("Tap to turn Hush back on when you're done")
                .setStyle(
                    Notification.BigTextStyle().bigText(
                        "Banking and UPI apps block payments while accessibility services are on, so Hush turned " +
                            "itself off. Tap here to turn it back on when you're done.",
                    ),
                )
                .setContentIntent(open)
                .setAutoCancel(true)
                .build()
            nm.notify(PAUSE_NOTIFICATION_ID, notification)
        }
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
            val maxX = maxOf(0, screenW - circleSize)
            val minY = dp(24)
            val maxY = maxOf(minY, screenH - circleSize)
            val visX: Int
            val visY: Int
            if (settings.bool("pill_custom_pos", false)) {
                visX = settings.int("pill_pos_x", 0).coerceIn(0, maxX)
                visY = settings.int("pill_pos_y", minY).coerceIn(minY, maxY)
            } else {
                visX = when (settings.string("dock", "Right")) {
                    "Left" -> dp(16)
                    "Center" -> (screenW - circleSize) / 2
                    else -> screenW - circleSize - dp(16)
                }.coerceIn(0, maxX)
                visY = ((imeTop ?: (screenH - dp(88))) - circleSize - dp(12)).coerceIn(minY, maxY)
            }
            val targetX = visX - animMargin
            val targetY = visY - animMargin

            if (!attached) {
                params.x = targetX
                params.y = targetY
                lastLayoutX = targetX
                lastLayoutY = targetY
                runCatching {
                    wm.addView(view, params)
                    attached = true
                    hiding = false
                    view.animateEnter(fromCurrent = false)
                }
            } else {
                if (hiding) {
                    hiding = false
                    view.animateEnter(fromCurrent = true)
                }
                if (targetX != lastLayoutX || targetY != lastLayoutY) {
                    params.x = targetX
                    params.y = targetY
                    lastLayoutX = targetX
                    lastLayoutY = targetY
                    runCatching { wm.updateViewLayout(view, params) }
                }
            }
            view.invalidate()
        } else if (attached && !hiding) {
            hiding = true
            view.animateExit {
                val curStage = HushEngineController.state.value.stage
                val curVis = settings.string("visibility", PillVisibility.WHEN_KEYBOARD_OPEN.name)
                val shouldStayHidden =
                    curStage !in ACTIVE_STAGES &&
                        curVis != PillVisibility.ALWAYS.name &&
                        (curVis == PillVisibility.HIDDEN.name || imeTop == null)
                if (attached && hiding && shouldStayHidden) {
                    runCatching { wm.removeView(view) }
                    attached = false
                    hiding = false
                    lastLayoutX = Int.MIN_VALUE
                    lastLayoutY = Int.MIN_VALUE
                } else if (attached && !shouldStayHidden) {
                    hiding = false
                    view.animateEnter(fromCurrent = true)
                }
            }
        }
    }

    private fun insert(transcript: String) {
        val text = transcript
        val freshNode = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)?.takeIf { it.isEditable }
        val node = freshNode ?: focused?.takeIf { it.refresh() && it.isEditable && it.isVisibleToUser }
        try {
            val mode = settings.string("insertion", "Smart Insert")
            if (mode == "Clipboard Only" || node == null) {
                // The user will paste this one by hand, so don't let an earlier timer wipe it.
                cancelPendingClipboardClear()
                copyText(this, text)
                Toast.makeText(this, "Dictation copied to clipboard", Toast.LENGTH_SHORT).show()
                return
            }
            if (mode == "Smart Insert") {
                val compatHint = runCatching {
                    node.extras?.getCharSequence(TextInsertion.COMPAT_HINT_TEXT_KEY)
                }.getOrNull()
                val selStart = node.textSelectionStart
                val selEnd = node.textSelectionEnd
                val current = TextInsertion.resolveExistingText(
                    text = node.text,
                    hintText = node.hintText,
                    compatHintText = compatHint,
                    isShowingHintText = node.isShowingHintText,
                    selectionStart = selStart,
                    selectionEnd = selEnd,
                )
                val preferPaste = TextInsertion.shouldPreferPaste(
                    existingText = current,
                    contentDescription = node.contentDescription,
                    selectionStart = selStart,
                    selectionEnd = selEnd,
                )
                if (preferPaste) {
                    val previous = snapshotClipboard()
                    if (pasteWithClipboard(node, text, previous)) return
                    if (setTextSplice(node, current, text, selStart, selEnd)) {
                        restoreClipboardNow(text, previous)
                        return
                    }
                    Toast.makeText(this, "Dictation copied — paste into your text field", Toast.LENGTH_SHORT).show()
                    return
                }
                if (setTextSplice(node, current, text, selStart, selEnd)) return
            }
            val previous = snapshotClipboard()
            if (!pasteWithClipboard(node, text, previous)) {
                Toast.makeText(this, "Dictation copied — paste into your text field", Toast.LENGTH_SHORT).show()
            }
        } finally {
            freshNode?.recycle()
        }
    }

    private fun setTextSplice(
        node: AccessibilityNodeInfo,
        current: String,
        insertion: String,
        selectionStart: Int,
        selectionEnd: Int,
    ): Boolean {
        val splice = TextInsertion.splice(current, insertion, selectionStart, selectionEnd)
        val inserted = node.performAction(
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
        return inserted
    }

    private fun snapshotClipboard(): android.content.ClipData? {
        val clipboard = getSystemService(android.content.ClipboardManager::class.java)
        return runCatching { clipboard.primaryClip }.getOrNull()
    }

    /**
     * Removes the dictation from the clipboard, restoring the previous clip when we managed to
     * snapshot it.
     *
     * Since Android 10, a background app (including an accessibility service) usually cannot read
     * the clipboard, so `primaryClip` returns null. The old logic only cleaned up when it could read
     * the clipboard back and match it against the dictation, so the text was never removed. Writing
     * and clearing are still allowed, so: if the clipboard is readable and the user has since copied
     * something else, leave it alone; otherwise clear the dictation (or restore the snapshot).
     */
    private fun restoreClipboardNow(expectedText: String, previous: android.content.ClipData?) {
        if (!settings.bool("restore_clipboard", true)) return
        val clipboard = getSystemService(android.content.ClipboardManager::class.java)
        val current = runCatching { clipboard.primaryClip?.getItemAt(0)?.text?.toString() }.getOrNull()
        if (current != null && current != expectedText) return
        runCatching {
            if (previous != null) {
                clipboard.setPrimaryClip(previous)
            } else if (Build.VERSION.SDK_INT >= 28) {
                clipboard.clearPrimaryClip()
            } else {
                clipboard.setPrimaryClip(android.content.ClipData.newPlainText("", ""))
            }
        }
    }

    private fun cancelPendingClipboardClear() {
        pendingClipboardClear?.let { handler.removeCallbacks(it) }
        pendingClipboardClear = null
    }

    private fun scheduleClipboardClear(text: String, previous: android.content.ClipData?) {
        cancelPendingClipboardClear()
        if (!settings.bool("restore_clipboard", true)) return
        val task = object : Runnable {
            override fun run() {
                if (pendingClipboardClear === this) pendingClipboardClear = null
                restoreClipboardNow(text, previous)
            }
        }
        pendingClipboardClear = task
        handler.postDelayed(task, CLIPBOARD_CLEAR_DELAY_MS)
    }

    private fun pasteWithClipboard(
        node: AccessibilityNodeInfo,
        text: String,
        previous: android.content.ClipData?,
    ): Boolean {
        // A new dictation replaces the clipboard, so the earlier pending clear is no longer needed.
        cancelPendingClipboardClear()
        copyText(this, text)
        val pasted = node.performAction(AccessibilityNodeInfo.ACTION_PASTE)
        if (pasted) scheduleClipboardClear(text, previous)
        return pasted
    }

    override fun onInterrupt() {
        HushEngineController.cancel()
    }

    override fun onDestroy() {
        // If the service is being turned off, clean up the clipboard now; the delayed task would
        // otherwise be dropped and leave the dictation behind.
        pendingClipboardClear?.let {
            handler.removeCallbacks(it)
            it.run()
        }
        pendingClipboardClear = null
        enabled.value = false
        HushEngineController.onTranscript = null
        pill?.cancelAnimations()
        if (attached) runCatching { wm.removeView(pill) }
        attached = false
        hiding = false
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
        private const val CLIPBOARD_CLEAR_DELAY_MS = 20_000L
        const val PREF_AUTO_PAUSE = "auto_pause_sensitive"
        private const val PAUSE_CHANNEL_ID = "hush_paused"
        private const val PAUSE_NOTIFICATION_ID = 4201

        /** Opens Hush's own accessibility page when Android allows it, else the accessibility list. */
        fun reenableIntent(context: Context): Intent {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val details = Intent("android.settings.ACCESSIBILITY_DETAILS_SETTINGS")
                    .putExtra(
                        Intent.EXTRA_COMPONENT_NAME,
                        ComponentName(context, HushAccessibilityService::class.java).flattenToString(),
                    )
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                if (details.resolveActivity(context.packageManager) != null) return details
            }
            return Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }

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
        private var animScale = 0f
        private var animOffsetY = 0f
        private var visibilityAnimator: ValueAnimator? = null
        private var downX = 0f
        private var downY = 0f
        private var startVisX = 0
        private var startVisY = 0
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
            isClickable = true
        }

        fun cancelAnimations() {
            visibilityAnimator?.cancel()
            visibilityAnimator = null
        }

        fun animateEnter(fromCurrent: Boolean) {
            visibilityAnimator?.cancel()
            val startScale = if (fromCurrent) animScale.coerceIn(0f, 1.25f) else 0f
            val liftPx = dp(8).toFloat()
            val animator = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = OverlaySpring.ENTER_DURATION_MS
                interpolator = LinearInterpolator()
                addUpdateListener { va ->
                    val t = va.animatedValue as Float
                    val sample = OverlaySpring.enter(t, startScale)
                    animScale = sample.scale
                    animOffsetY = sample.lift * liftPx
                    alpha = sample.alpha
                    invalidate()
                }
                addListener(
                    object : AnimatorListenerAdapter() {
                        override fun onAnimationEnd(animation: Animator) {
                            if (visibilityAnimator === animation) {
                                animScale = 1f
                                animOffsetY = 0f
                                alpha = 1f
                                visibilityAnimator = null
                                invalidate()
                            }
                        }
                    },
                )
            }
            visibilityAnimator = animator
            animator.start()
        }

        fun animateExit(onComplete: () -> Unit) {
            visibilityAnimator?.cancel()
            val startScale = animScale.coerceIn(0.2f, 1.25f)
            var cancelled = false
            val animator = ValueAnimator.ofFloat(0f, 1f).apply {
                duration = OverlaySpring.EXIT_DURATION_MS
                interpolator = LinearInterpolator()
                addUpdateListener { va ->
                    val t = va.animatedValue as Float
                    val sample = OverlaySpring.exit(t, startScale)
                    animScale = sample.scale
                    animOffsetY = 0f
                    alpha = sample.alpha
                    invalidate()
                }
                addListener(
                    object : AnimatorListenerAdapter() {
                        override fun onAnimationCancel(animation: Animator) {
                            cancelled = true
                        }

                        override fun onAnimationEnd(animation: Animator) {
                            if (visibilityAnimator === animation) {
                                visibilityAnimator = null
                            }
                            if (!cancelled) {
                                animScale = 0f
                                alpha = 0f
                                onComplete()
                            }
                        }
                    },
                )
            }
            visibilityAnimator = animator
            animator.start()
        }

        override fun onDraw(canvas: Canvas) {
            if (animScale <= 0.005f) return
            val d = resources.displayMetrics.density
            val w = width.toFloat()
            val h = height.toFloat()
            val cx = w / 2f
            val cy = h / 2f
            val radius = (circleSize / 2f) - 2f * d
            val stage = HushEngineController.state.value.stage

            canvas.save()
            canvas.translate(0f, animOffsetY)
            canvas.scale(animScale, animScale, cx, cy)

            // Subtle soft shadow behind the circle
            paint.shader = RadialGradient(
                cx,
                cy + 2f * d,
                radius + 5f * d,
                intArrayOf(Color.argb(95, 0, 0, 0), Color.argb(0, 0, 0, 0)),
                floatArrayOf(0.72f, 1f),
                Shader.TileMode.CLAMP,
            )
            paint.style = Paint.Style.FILL
            canvas.drawCircle(cx, cy + 2f * d, radius + 5f * d, paint)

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

            canvas.restore()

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
                    startVisX = params.x + animMargin
                    startVisY = params.y + animMargin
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
                        val visX = (startVisX + dx.roundToInt()).coerceIn(0, maxOf(0, screenW - circleSize))
                        val visY = (startVisY + dy.roundToInt()).coerceIn(minY, maxOf(minY, screenH - circleSize))
                        params.x = visX - animMargin
                        params.y = visY - animMargin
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
                            "pill_pos_x" to (params.x + animMargin),
                            "pill_pos_y" to (params.y + animMargin),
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

data class SpringSample(val scale: Float, val alpha: Float, val lift: Float)

object OverlaySpring {
    const val ENTER_DURATION_MS = 380L
    const val EXIT_DURATION_MS = 340L
    private const val EXIT_EXPAND_SPLIT = 0.38f
    private const val EXIT_PEAK_SCALE = 1.18f

    /** Underdamped spring pop-in: pops up quickly, overshoots ~1.15x, and settles to 1.0x. */
    fun enter(rawT: Float, startScale: Float = 0f): SpringSample {
        val t = rawT.coerceIn(0f, 1f)
        if (t >= 1f) return SpringSample(scale = 1f, alpha = 1f, lift = 0f)
        val spring = 1f - exp(-6.2f * t) * cos(10.2f * t)
        val endVal = 1f - exp(-6.2f) * cos(10.2f)
        val progress = spring / endVal
        val scale = (startScale + (1f - startScale) * progress).coerceAtLeast(0f)
        val alpha = (t / 0.25f).coerceIn(0f, 1f)
        val lift = (1f - progress)
        return SpringSample(scale = scale, alpha = alpha, lift = lift)
    }

    /** Two-phase pop-out: expands smoothly to ~1.18x, then shrinks crisply to 0 and vanishes. */
    fun exit(rawT: Float, startScale: Float = 1f): SpringSample {
        val t = rawT.coerceIn(0f, 1f)
        if (t >= 1f) return SpringSample(scale = 0f, alpha = 0f, lift = 0f)
        val peak = maxOf(startScale, EXIT_PEAK_SCALE)
        return if (t <= EXIT_EXPAND_SPLIT) {
            val u = t / EXIT_EXPAND_SPLIT
            val easeOut = 1f - (1f - u) * (1f - u)
            val scale = startScale + (peak - startScale) * easeOut
            SpringSample(scale = scale, alpha = 1f, lift = 0f)
        } else {
            val u = (t - EXIT_EXPAND_SPLIT) / (1f - EXIT_EXPAND_SPLIT)
            val easeIn = u * u * u
            val scale = (peak * (1f - easeIn)).coerceAtLeast(0f)
            val alpha = (1f - u * u).coerceIn(0f, 1f)
            SpringSample(scale = scale, alpha = alpha, lift = 0f)
        }
    }
}

object TextInsertion {
    const val COMPAT_HINT_TEXT_KEY =
        "androidx.view.accessibility.AccessibilityNodeInfoCompat.HINT_TEXT_KEY"

    fun resolveExistingText(
        text: CharSequence?,
        hintText: CharSequence?,
        compatHintText: CharSequence?,
        isShowingHintText: Boolean,
        selectionStart: Int,
        selectionEnd: Int,
    ): String {
        val current = text?.toString().orEmpty()
        if (current.isEmpty() || isShowingHintText) return ""
        val trimmed = current.trim()
        val hints = listOfNotNull(hintText?.toString(), compatHintText?.toString())
            .map { it.trim() }
            .filter { it.isNotEmpty() }
        // WhatsApp's MentionableEntry and similar custom EditTexts can expose placeholder hint text
        // via node.text without setting isShowingHintText=true, or as a SpannableString whose
        // CharSequence.equals() does not match a String hintText. Empty fields have selection <= 0.
        if (hints.any { it == trimmed } && selectionStart <= 0 && selectionEnd <= 0) {
            return ""
        }
        return current
    }

    fun shouldPreferPaste(
        existingText: String,
        contentDescription: CharSequence?,
        selectionStart: Int,
        selectionEnd: Int,
    ): Boolean {
        if (existingText.isEmpty()) return false
        if (selectionStart < 0 && selectionEnd < 0) return true
        val desc = contentDescription?.toString()?.trim().orEmpty()
        if (desc.isNotEmpty() && existingText.trim() == desc && selectionStart <= 0 && selectionEnd <= 0) {
            return true
        }
        return false
    }

    fun splice(current: String, insertion: String, selectionStart: Int, selectionEnd: Int): Pair<String, Int> {
        val a = if (selectionStart < 0) current.length else selectionStart.coerceIn(0, current.length)
        val b = if (selectionEnd < 0) a else selectionEnd.coerceIn(0, current.length)
        val start = minOf(a, b)
        val end = maxOf(a, b)
        return current.take(start) + insertion + current.drop(end) to start + insertion.length
    }
}
