package com.asterxsk.hush

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * Native Android Voice Keyboard (`InputMethodService`) for Hush.
 *
 * Works out of the box from a direct APK install with ZERO Accessibility permission, ZERO ADB/USB
 * debugging, ZERO "Restricted settings" hurdles, and ZERO banking/UPI app conflicts (super.money,
 * HDFC, SBI, PhonePe, Paytm, GPay, etc. all work untouched because Gboard/system keyboard stays
 * your active default keyboard).
 *
 * Text is inserted directly at the cursor via `currentInputConnection.commitText(...)` without
 * touching the clipboard, and Hush automatically switches right back to your previous keyboard.
 */
class HushInputMethodService : InputMethodService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val handler = Handler(Looper.getMainLooper())
    private val settings get() = HushEngineController.settings

    private var rootView: LinearLayout? = null
    private var statusView: TextView? = null
    private var hintView: TextView? = null
    private var micButton: VoiceCircleButton? = null
    private var leftActionView: TextView? = null
    private var rightActionView: TextView? = null
    private var keyboardButtonView: TextView? = null
    private var backspaceButtonView: TextView? = null
    private var dividerView: View? = null
    private var bottomPaddingContainer: View? = null
    private var pendingSwitchBack: Runnable? = null

    private val backspaceRepeat = object : Runnable {
        override fun run() {
            performBackspace()
            handler.postDelayed(this, 65L)
        }
    }

    override fun onCreate() {
        super.onCreate()
        active.value = true
        scope.launch { HushEngineController.state.collect { renderState() } }
        scope.launch { settings.changes.collect { applyTheme(); renderState() } }
    }

    override fun onCreateInputView(): View {
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
        }
        rootView = root

        val divider = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, maxOf(1, dp(1)))
        }
        dividerView = divider
        root.addView(divider)

        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(10), dp(16), dp(14))
        }
        bottomPaddingContainer = content
        root.addView(content)

        // Respect system gesture / 3-button navigation bar insets.
        root.setOnApplyWindowInsetsListener { _, insets ->
            val navBottom = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                insets.getInsets(WindowInsets.Type.navigationBars()).bottom
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetBottom
            }
            content.setPadding(dp(16), dp(10), dp(16), dp(14) + navBottom)
            insets
        }

        // Top bar: Switch Keyboard | Status | Backspace
        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(40),
            )
        }

        val kbBtn = makePillButton("Keyboard").apply {
            contentDescription = "Switch back to previous keyboard"
            setOnClickListener {
                cancelPendingSwitchBack()
                if (HushEngineController.state.value.stage in ACTIVE_STAGES) {
                    HushEngineController.cancel()
                }
                switchBackToPreviousKeyboard()
            }
            setOnLongClickListener {
                getSystemService(InputMethodManager::class.java)?.showInputMethodPicker()
                true
            }
        }
        keyboardButtonView = kbBtn

        val status = TextView(this).apply {
            gravity = Gravity.CENTER
            textSize = 13f
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        statusView = status

        val bkspBtn = makePillButton("⌫").apply {
            contentDescription = "Backspace"
            textSize = 16f
            setOnTouchListener { v, event ->
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        v.isPressed = true
                        performBackspace()
                        handler.removeCallbacks(backspaceRepeat)
                        handler.postDelayed(backspaceRepeat, 360L)
                        true
                    }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                        v.isPressed = false
                        handler.removeCallbacks(backspaceRepeat)
                        true
                    }
                    else -> false
                }
            }
        }
        backspaceButtonView = bkspBtn

        topBar.addView(kbBtn)
        topBar.addView(status)
        topBar.addView(bkspBtn)
        content.addView(topBar)

        // Center circular Hush voice button
        val circleHost = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(106),
            )
        }
        val circle = VoiceCircleButton(this).apply {
            layoutParams = FrameLayout.LayoutParams(dp(86), dp(86), Gravity.CENTER)
            setOnClickListener { onMainCircleTapped() }
        }
        micButton = circle
        circleHost.addView(circle)
        content.addView(circleHost)

        // Subtle helper hint line
        val hint = TextView(this).apply {
            gravity = Gravity.CENTER
            textSize = 11f
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply {
                bottomMargin = dp(10)
            }
        }
        hintView = hint
        content.addView(hint)

        // Bottom utility bar: Cancel / Switch | Done / Send
        val bottomBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(38),
            )
        }

        val leftBtn = makePillButton("Cancel").apply {
            setOnClickListener { onLeftActionTapped() }
        }
        leftActionView = leftBtn

        val spacer = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        }

        val rightBtn = makePillButton("Done").apply {
            setOnClickListener { onRightActionTapped() }
        }
        rightActionView = rightBtn

        bottomBar.addView(leftBtn)
        bottomBar.addView(spacer)
        bottomBar.addView(rightBtn)
        content.addView(bottomBar)

        applyTheme()
        renderState()
        return root
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        cancelPendingSwitchBack()
        HushEngineController.onImeTranscript = { text -> commitTranscript(text) }
        applyTheme()
        renderState()

        if (!restarting && settings.bool(PREF_IME_AUTO_START, true)) {
            val stage = HushEngineController.state.value.stage
            if (stage !in ACTIVE_STAGES && hasMicPermission() && HushEngineController.selectedModel() != null) {
                HushEngineController.startRecording()
            }
        }
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        handler.removeCallbacks(backspaceRepeat)
        cancelPendingSwitchBack()
        val stage = HushEngineController.state.value.stage
        if (stage == "Recording") {
            HushEngineController.cancel()
        }
        if (stage !in setOf("Loading", "Transcribing")) {
            HushEngineController.onImeTranscript = null
        }
        super.onFinishInputView(finishingInput)
    }

    override fun onDestroy() {
        active.value = false
        handler.removeCallbacks(backspaceRepeat)
        cancelPendingSwitchBack()
        HushEngineController.onImeTranscript = null
        scope.cancel()
        super.onDestroy()
    }

    private fun onMainCircleTapped() {
        val stage = HushEngineController.state.value.stage
        when {
            stage == "Recording" -> HushEngineController.stopRecording()
            stage in setOf("Loading", "Transcribing", "Cancelling") -> HushEngineController.cancel()
            !hasMicPermission() || HushEngineController.selectedModel() == null -> openHushApp()
            else -> HushEngineController.startRecording()
        }
    }

    private fun onLeftActionTapped() {
        val stage = HushEngineController.state.value.stage
        if (stage in ACTIVE_STAGES) {
            HushEngineController.cancel()
            if (settings.bool(PREF_IME_AUTO_SWITCH_BACK, true)) {
                scheduleSwitchBack(80L)
            }
        } else {
            switchBackToPreviousKeyboard()
        }
    }

    private fun onRightActionTapped() {
        val stage = HushEngineController.state.value.stage
        when {
            stage == "Recording" -> HushEngineController.stopRecording()
            stage in setOf("Loading", "Transcribing", "Cancelling") -> HushEngineController.cancel()
            else -> {
                if (!sendDefaultEditorAction(true)) {
                    currentInputConnection?.commitText("\n", 1)
                }
            }
        }
    }

    private fun commitTranscript(text: String): Boolean {
        val ic = currentInputConnection ?: return false
        val committed = runCatching { ic.commitText(text, 1) }.getOrDefault(false)
        if (!committed) return false
        if (settings.bool(PREF_IME_AUTO_SWITCH_BACK, true) && isInputViewShown) {
            scheduleSwitchBack(120L)
        }
        return true
    }

    private fun performBackspace() {
        val ic = currentInputConnection ?: return
        val selected = ic.getSelectedText(0)
        if (!selected.isNullOrEmpty()) {
            ic.commitText("", 1)
        } else {
            ic.deleteSurroundingText(1, 0)
        }
    }

    private fun scheduleSwitchBack(delayMs: Long) {
        cancelPendingSwitchBack()
        val task = Runnable {
            pendingSwitchBack = null
            if (isInputViewShown) switchBackToPreviousKeyboard()
        }
        pendingSwitchBack = task
        handler.postDelayed(task, delayMs)
    }

    private fun cancelPendingSwitchBack() {
        pendingSwitchBack?.let { handler.removeCallbacks(it) }
        pendingSwitchBack = null
    }

    private fun switchBackToPreviousKeyboard() {
        val switched = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            runCatching { switchToPreviousInputMethod() }.getOrDefault(false) ||
                runCatching { switchToNextInputMethod(false) }.getOrDefault(false)
        } else {
            val token = window?.window?.attributes?.token
            val imm = getSystemService(InputMethodManager::class.java)
            if (token != null && imm != null) {
                @Suppress("DEPRECATION")
                runCatching { imm.switchToLastInputMethod(token) }.getOrDefault(false) ||
                    runCatching { imm.switchToNextInputMethod(token, false) }.getOrDefault(false)
            } else {
                false
            }
        }
        if (!switched) {
            runCatching { getSystemService(InputMethodManager::class.java)?.showInputMethodPicker() }
        }
    }

    private fun openHushApp() {
        runCatching {
            startActivity(
                Intent(this, MainActivity::class.java).addFlags(
                    Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP,
                ),
            )
        }
    }

    private fun hasMicPermission(): Boolean =
        checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private fun isDarkTheme(): Boolean {
        val pref = settings.string("theme", "Dark")
        if (pref == "Dark") return true
        if (pref == "Light") return false
        val mask = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        return mask == Configuration.UI_MODE_NIGHT_YES
    }

    private fun applyTheme() {
        val dark = isDarkTheme()
        val bg = if (dark) Color.rgb(14, 14, 16) else Color.rgb(250, 250, 250)
        val border = if (dark) Color.rgb(38, 38, 41) else Color.rgb(229, 229, 231)
        val fg = if (dark) Color.rgb(245, 245, 245) else Color.rgb(24, 24, 27)
        val muted = if (dark) Color.rgb(138, 138, 147) else Color.rgb(110, 110, 115)
        val pillBg = if (dark) Color.rgb(24, 24, 28) else Color.rgb(236, 236, 240)

        rootView?.setBackgroundColor(bg)
        dividerView?.setBackgroundColor(border)
        statusView?.setTextColor(fg)
        hintView?.setTextColor(muted)
        listOf(keyboardButtonView, backspaceButtonView, leftActionView, rightActionView).forEach { btn ->
            btn?.setTextColor(fg)
            btn?.background = roundedDrawable(pillBg, border)
        }
        micButton?.dark = dark
        micButton?.invalidate()
    }

    private fun renderState() {
        val state = HushEngineController.state.value
        val noMic = !hasMicPermission()
        val noModel = HushEngineController.selectedModel() == null

        val (statusText, hintText) = when {
            noMic -> "Microphone needed" to "Tap the center button to allow microphone in Hush"
            noModel -> "No voice model" to "Tap the center button to download a voice model in Hush"
            state.stage == "Recording" -> "Listening…" to "Speak now · Tap circle or Done to insert"
            state.stage == "Loading" -> "Loading model…" to "Preparing local voice engine"
            state.stage == "Transcribing" -> "Transcribing…" to "Processing locally on your device"
            state.stage == "Cancelling" -> "Cancelling…" to ""
            state.stage == "Error" -> (state.message.ifBlank { "Dictation error" }) to "Tap the circle to try again"
            else -> "Hush Voice" to "Tap the circle to start dictating"
        }

        statusView?.text = statusText
        hintView?.text = hintText
        leftActionView?.text = if (state.stage in ACTIVE_STAGES) "Cancel" else "Switch"
        rightActionView?.text = when (state.stage) {
            "Recording" -> "Done"
            "Loading", "Transcribing", "Cancelling" -> "Stop"
            else -> "Enter ↵"
        }
        micButton?.invalidate()
    }

    private fun makePillButton(label: String): TextView = TextView(this).apply {
        text = label
        gravity = Gravity.CENTER
        textSize = 12f
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        setPadding(dp(14), dp(8), dp(14), dp(8))
        minWidth = dp(64)
        isClickable = true
        isFocusable = false
    }

    private fun roundedDrawable(fill: Int, stroke: Int) =
        android.graphics.drawable.GradientDrawable().apply {
            shape = android.graphics.drawable.GradientDrawable.RECTANGLE
            cornerRadius = dp(18).toFloat()
            setColor(fill)
            setStroke(maxOf(1, dp(1)), stroke)
        }

    private fun dp(n: Int): Int = (n * resources.displayMetrics.density).roundToInt()

    private inner class VoiceCircleButton(context: Context) : View(context) {
        var dark: Boolean = true
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        private val rect = RectF()
        private var smoothLevel = 0f
        private val smoothBars = FloatArray(7)

        init {
            isClickable = true
            contentDescription = "Hush voice dictation button"
        }

        override fun onDraw(canvas: Canvas) {
            val d = resources.displayMetrics.density
            val cx = width / 2f
            val cy = height / 2f
            val radius = (minOf(width, height) / 2f) - 4f * d
            val stage = HushEngineController.state.value.stage

            // Circle fill
            paint.shader = null
            paint.style = Paint.Style.FILL
            paint.color = when {
                stage == "Recording" && dark -> Color.rgb(24, 24, 30)
                stage == "Recording" -> Color.rgb(24, 24, 28)
                dark -> Color.rgb(18, 18, 22)
                else -> Color.rgb(24, 24, 28)
            }
            canvas.drawCircle(cx, cy, radius, paint)

            // Ring border
            val borderColors = when (stage) {
                "Recording" -> intArrayOf(Color.argb(230, 250, 250, 255), Color.argb(130, 161, 161, 170))
                "Loading" -> intArrayOf(Color.argb(210, 245, 205, 110), Color.argb(120, 180, 132, 46))
                "Error", "No Model" -> intArrayOf(Color.argb(200, 245, 158, 11), Color.argb(120, 146, 64, 14))
                else -> intArrayOf(Color.rgb(88, 88, 98), Color.rgb(46, 46, 54))
            }
            paint.shader = LinearGradient(0f, cy - radius, 0f, cy + radius, borderColors, null, Shader.TileMode.CLAMP)
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = (if (stage == "Recording") 2.2f else 1.4f) * d
            canvas.drawCircle(cx, cy, radius, paint)
            paint.shader = null
            paint.style = Paint.Style.FILL

            val tick = SystemClock.uptimeMillis() / 160.0
            when (stage) {
                "Recording" -> {
                    val rawLevel = HushEngineController.recorder.level.value.coerceIn(0f, 1f)
                    val rate = if (rawLevel > smoothLevel) 0.45f else 0.20f
                    smoothLevel += (rawLevel - smoothLevel) * rate

                    val weights = IME_WAVE_WEIGHTS_7
                    val phases = IME_WAVE_PHASES_7
                    val count = weights.size
                    val barW = 3.2f * d
                    val step = 6.2f * d
                    val x0 = cx - ((count - 1) / 2f) * step
                    val minH = barW * 1.4f
                    val maxH = radius * 1.15f

                    paint.color = Color.rgb(250, 250, 255)
                    for (i in 0 until count) {
                        val ripple = 0.76f + 0.24f * sin(tick * 2.2 + phases[i]).toFloat()
                        val breath = 0.08f * (sin(tick * 1.3 + phases[i]).toFloat() * 0.5f + 0.5f)
                        val goal = (smoothLevel * weights[i] * ripple + breath).coerceIn(0f, 1f)
                        smoothBars[i] += (goal - smoothBars[i]) * 0.45f
                        val bh = minH + smoothBars[i] * (maxH - minH)
                        val bx = x0 + i * step
                        rect.set(bx - barW / 2f, cy - bh / 2f, bx + barW / 2f, cy + bh / 2f)
                        canvas.drawRoundRect(rect, barW / 2f, barW / 2f, paint)
                    }
                }
                "Transcribing", "Loading", "Cancelling" -> {
                    smoothLevel = 0f
                    smoothBars.fill(0f)
                    val count = 3
                    val dotW = 4.0f * d
                    val step = 10.5f * d
                    val x0 = cx - ((count - 1) / 2f) * step
                    val speed = if (stage == "Loading") 0.8 else 1.4
                    for (i in 0 until count) {
                        val wave = (sin(tick * speed - i * 0.7) * 0.5 + 0.5).toFloat()
                        val bh = dotW + wave * (if (stage == "Transcribing") 8.5f else 3.5f) * d
                        paint.color = when (stage) {
                            "Loading" -> Color.argb((130 + 115 * wave).roundToInt(), 245, 205, 110)
                            "Cancelling" -> Color.argb(160, 138, 138, 147)
                            else -> {
                                val tone = (155 + 100 * wave).roundToInt()
                                Color.argb((160 + 95 * wave).roundToInt(), tone, tone, minOf(255, tone + 4))
                            }
                        }
                        val bx = x0 + i * step
                        rect.set(bx - dotW / 2f, cy - bh / 2f, bx + dotW / 2f, cy + bh / 2f)
                        canvas.drawRoundRect(rect, dotW / 2f, dotW / 2f, paint)
                    }
                }
                else -> {
                    smoothLevel = 0f
                    smoothBars.fill(0f)
                    val barW = 4.4f * d
                    val step = 8.6f * d
                    val x0 = cx - 1.5f * step
                    for (i in IME_LOGO_BAR_HEIGHTS.indices) {
                        val bh = IME_LOGO_BAR_HEIGHTS[i] * d
                        paint.color = if (i == 0 || i == 3) Color.rgb(161, 161, 170) else Color.rgb(250, 250, 250)
                        val bx = x0 + i * step
                        rect.set(bx - barW / 2f, cy - bh / 2f, bx + barW / 2f, cy + bh / 2f)
                        canvas.drawRoundRect(rect, barW / 2f, barW / 2f, paint)
                    }
                }
            }

            if (isAttachedToWindow && stage in ACTIVE_STAGES) {
                postInvalidateDelayed(24)
            }
        }
    }

    companion object {
        val active = MutableStateFlow(false)
        const val PREF_IME_AUTO_START = "ime_auto_start"
        const val PREF_IME_AUTO_SWITCH_BACK = "ime_auto_switch_back"
        private val ACTIVE_STAGES = setOf("Recording", "Loading", "Transcribing", "Cancelling")

        fun isEnabled(context: Context): Boolean {
            val imm = context.getSystemService(InputMethodManager::class.java) ?: return false
            return imm.enabledInputMethodList.any { it.packageName == context.packageName }
        }

        fun openSettings(context: Context) {
            context.startActivity(
                Intent(Settings.ACTION_INPUT_METHOD_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
        }

        fun showPicker(context: Context) {
            context.getSystemService(InputMethodManager::class.java)?.showInputMethodPicker()
        }
    }
}

private val IME_LOGO_BAR_HEIGHTS = floatArrayOf(15f, 30f, 21f, 11f)
private val IME_WAVE_WEIGHTS_7 = floatArrayOf(0.32f, 0.58f, 0.85f, 1.0f, 0.85f, 0.58f, 0.32f)
private val IME_WAVE_PHASES_7 = floatArrayOf(0.0f, 0.7f, 1.4f, 2.1f, 1.4f, 0.7f, 0.0f)
