package com.asterxsk.hush

import android.accessibilityservice.AccessibilityService
import android.animation.ValueAnimator
import android.content.*
import android.graphics.*
import android.os.*
import android.view.*
import android.view.accessibility.*
import android.widget.Toast
import kotlinx.coroutines.*
import kotlin.math.*

class HushAccessibilityService : AccessibilityService() {
    private val scope=CoroutineScope(SupervisorJob()+Dispatchers.Main.immediate)
    private lateinit var wm: WindowManager
    private var pill: DictationPill?=null
    private var attached=false
    private var focused: AccessibilityNodeInfo?=null
    private var imeTop: Int?=null
    private val settings get()=HushEngineController.settings
    private val handler=Handler(Looper.getMainLooper())
    private var params=WindowManager.LayoutParams()
    private var widthAnimation: ValueAnimator?=null
    private var targetWidth=0
    override fun onServiceConnected() {
        enabled.value=true; wm=getSystemService(WindowManager::class.java)
        HushEngineController.onTranscript={ insert(it) }
        pill=DictationPill(this)
        params=WindowManager.LayoutParams(dp(148),dp(48),WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,PixelFormat.TRANSLUCENT).apply { gravity=Gravity.TOP or Gravity.LEFT; title="Hush dictation" }
        scope.launch { HushEngineController.state.collect { update() } }; scope.launch { settings.changes.collect { update() } }
        update()
    }
    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if(event?.packageName==packageName && event.className==DictationPill::class.java.name) return
        val node=rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
        if(node?.isEditable==true) { focused?.recycle(); focused=AccessibilityNodeInfo.obtain(node) }; node?.recycle()
        imeTop=windows.firstOrNull { it.type==AccessibilityWindowInfo.TYPE_INPUT_METHOD }?.let { Rect().apply { it.getBoundsInScreen(this) }.top }
        update()
    }
    private fun dp(n: Int)=(n*resources.displayMetrics.density).roundToInt()
    private fun update() {
        if(!::wm.isInitialized) return
        val active=HushEngineController.state.value.stage in listOf("Recording","Loading","Transcribing","Cancelling")
        val visibility=settings.string("visibility",PillVisibility.WHEN_KEYBOARD_OPEN.name)
        val show=active || visibility==PillVisibility.ALWAYS.name || (visibility!=PillVisibility.HIDDEN.name && imeTop!=null)
        val view=pill ?: return
        if(show) {
            val desiredWidth=dp(if(active) 180 else 148)
            if(desiredWidth!=targetWidth) {
                targetWidth=desiredWidth; widthAnimation?.cancel()
                widthAnimation=ValueAnimator.ofInt(params.width,desiredWidth).apply { duration=180; addUpdateListener { animator ->
                    params.width=animator.animatedValue as Int
                    val screenWidth=resources.displayMetrics.widthPixels
                    val anchor=when(settings.string("dock","Right")) { "Left"->dp(16); "Center"->(screenWidth-params.width)/2; else->screenWidth-params.width-dp(16) }
                    params.x=(anchor+settings.int("pill_x")).coerceIn(0,maxOf(0,screenWidth-params.width))
                    if(attached) runCatching { wm.updateViewLayout(view,params) }
                }; start() }
            }
            val screen=resources.displayMetrics
            val baseX=when(settings.string("dock","Right")) { "Left"->dp(16); "Center"->(screen.widthPixels-params.width)/2; else->screen.widthPixels-params.width-dp(16) }
            params.x=(baseX+settings.int("pill_x")).coerceIn(0,maxOf(0,screen.widthPixels-params.width))
            params.y=((imeTop ?: (screen.heightPixels-dp(70)))-params.height-dp(10)+settings.int("pill_y")).coerceIn(dp(24),maxOf(dp(24),screen.heightPixels-params.height))
            if(!attached) { runCatching { wm.addView(view,params); attached=true; view.alpha=0f; view.scaleX=.85f; view.scaleY=.85f; view.animate().alpha(1f).scaleX(1f).scaleY(1f).setDuration(140).start() } } else runCatching { wm.updateViewLayout(view,params) }
            view.invalidate()
        } else if(attached) { view.animate().alpha(0f).scaleX(.9f).scaleY(.9f).setDuration(120).withEndAction { if(attached && HushEngineController.state.value.stage !in listOf("Recording","Transcribing","Loading","Cancelling") && (settings.string("visibility")==PillVisibility.HIDDEN.name || imeTop==null)) { runCatching { wm.removeView(view) }; attached=false } }.start() }
    }
    private fun insert(transcript: String) {
        val text=transcript
        val node=rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)?.takeIf { it.isEditable } ?: focused?.takeIf { it.refresh() && it.isEditable && it.isVisibleToUser }
        if(settings.string("insertion","Smart Insert")=="Clipboard Only" || node==null) { copyText(this,text); Toast.makeText(this,"Dictation copied to clipboard",Toast.LENGTH_SHORT).show(); return }
        var inserted=false
        if(settings.string("insertion","Smart Insert")=="Smart Insert") {
            val current=if(node.isShowingHintText || node.text==node.hintText) "" else node.text?.toString().orEmpty()
            val splice=TextInsertion.splice(current,text,node.textSelectionStart,node.textSelectionEnd)
            inserted=node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT,Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,splice.first) })
            if(inserted) node.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION,Bundle().apply { putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT,splice.second); putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT,splice.second) })
        }
        if(!inserted) {
            val clipboard=getSystemService(ClipboardManager::class.java); val previous=runCatching { clipboard.primaryClip }.getOrNull()
            copyText(this,text)
            val pasted=node.performAction(AccessibilityNodeInfo.ACTION_PASTE)
            if(pasted && settings.bool("restore_clipboard",true)) handler.postDelayed({ val current=clipboard.primaryClip?.getItemAt(0)?.text?.toString(); if(current==text) { if(previous!=null) clipboard.setPrimaryClip(previous) else if(Build.VERSION.SDK_INT>=28) clipboard.clearPrimaryClip() } },1200)
            if(!pasted) Toast.makeText(this,"Dictation copied — paste into your text field",Toast.LENGTH_SHORT).show()
        }
    }
    override fun onInterrupt() { HushEngineController.cancel() }
    override fun onDestroy() { enabled.value=false; HushEngineController.onTranscript=null; widthAnimation?.cancel(); if(attached) runCatching { wm.removeView(pill) }; attached=false; focused?.recycle(); scope.cancel(); super.onDestroy() }
    companion object { val enabled=kotlinx.coroutines.flow.MutableStateFlow(false) }
    private inner class DictationPill(context: Context) : View(context) {
        private val paint=Paint(Paint.ANTI_ALIAS_FLAG)
        private var downX=0f; private var downY=0f; private var lastX=0f; private var lastY=0f; private var dragging=false; private var held=false; private var wasRecording=false; private var consumed=false
        private val hold=Runnable { if(!dragging && settings.string("activation","Auto (Tap / Hold)")!="Toggle") { held=true; HushEngineController.startRecording() } }
        init { contentDescription="Hush dictation. Tap to toggle, hold to talk. Drag to reposition."; elevation=dp(8).toFloat(); isClickable=true }
        override fun onDraw(canvas: Canvas) {
            val d=resources.displayMetrics.density; val w=width.toFloat(); val h=height.toFloat(); val stage=HushEngineController.state.value.stage
            paint.color=Color.argb(245,11,11,14); paint.style=Paint.Style.FILL; canvas.drawRoundRect(2*d,2*d,w-2*d,h-2*d,h/2,h/2,paint)
            paint.shader=LinearGradient(0f,0f,0f,h,intArrayOf(Color.rgb(75,75,85),Color.rgb(40,40,47)),null,Shader.TileMode.CLAMP); paint.style=Paint.Style.STROKE; paint.strokeWidth=d; canvas.drawRoundRect(2*d,2*d,w-2*d,h-2*d,h/2,h/2,paint); paint.shader=null; paint.style=Paint.Style.FILL
            val tick=SystemClock.uptimeMillis()/160.0
            if(stage in listOf("Recording","Transcribing","Loading","Cancelling")) {
                val count=when(settings.string("style","Waveform")) { "Compact"->5; "Minimal"->3; else->if(stage=="Recording") 9 else 5 }
                for(i in 0 until count) { val wave=(sin(tick-i*.65)*.5+.5).toFloat(); val amp=HushEngineController.recorder.level.value; val bh=if(stage=="Recording") (3+amp*(9+wave*16))*d else (3+wave*5)*d
                    paint.color=if(stage=="Loading") Color.rgb(245,205,110) else Color.rgb(250,250,255); val x=w/2+(i-(count-1)/2f)*6.2f*d-8*d; canvas.drawRoundRect(x-d,h/2-bh/2,x+d,h/2+bh/2,2*d,2*d,paint) }
                paint.color=Color.rgb(163,163,173); paint.textSize=22*d; canvas.drawText("×",w-28*d,h/2+7*d,paint)
            } else {
                val heights=floatArrayOf(14f,28f,20f,10f); heights.forEachIndexed { i,v -> paint.color=if(i==0 || i==3) Color.rgb(163,163,163) else Color.rgb(250,250,250); val x=30*d+i*7*d; canvas.drawRoundRect(x,h/2-v*d/2,x+4*d,h/2+v*d/2,2*d,2*d,paint) }
                paint.color=Color.rgb(245,245,245); paint.textSize=13*d; paint.typeface=Typeface.create("sans-serif-medium",Typeface.NORMAL); canvas.drawText("Hush",69*d,h/2+4*d,paint)
                paint.color=when(stage) { "Ready"->Color.rgb(16,185,129); "Error","No Model"->Color.rgb(245,158,11); else->Color.rgb(138,138,147) }; canvas.drawCircle(w-19*d,h/2,3*d,paint)
            }
            if(isAttachedToWindow) postInvalidateDelayed(32)
        }
        override fun performClick(): Boolean { super.performClick(); return true }
        override fun onTouchEvent(event: MotionEvent): Boolean {
            when(event.actionMasked) {
                MotionEvent.ACTION_DOWN -> { downX=event.rawX; downY=event.rawY; lastX=downX; lastY=downY; dragging=false; held=false; consumed=false; wasRecording=HushEngineController.state.value.stage=="Recording"
                    if(event.x>width-dp(36) && HushEngineController.state.value.stage in listOf("Recording","Loading","Transcribing","Cancelling")) { consumed=true; HushEngineController.cancel(); return true }
                    if(HushEngineController.selectedModel()==null) { consumed=true; startActivity(Intent(this@HushAccessibilityService,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); return true }
                    if(settings.string("activation","Auto (Tap / Hold)")=="Push to Talk") { held=true; HushEngineController.startRecording() } else handler.postDelayed(hold,280)
                }
                MotionEvent.ACTION_MOVE -> { if(!held && hypot(event.rawX-downX,event.rawY-downY)>dp(10)) { dragging=true; handler.removeCallbacks(hold) }; if(dragging) { params.x=(params.x+(event.rawX-lastX).toInt()).coerceIn(0,maxOf(0,resources.displayMetrics.widthPixels-width)); params.y=(params.y+(event.rawY-lastY).toInt()).coerceIn(0,maxOf(0,resources.displayMetrics.heightPixels-height)); wm.updateViewLayout(this,params) }; lastX=event.rawX; lastY=event.rawY }
                MotionEvent.ACTION_UP,MotionEvent.ACTION_CANCEL -> {
                    handler.removeCallbacks(hold)
                    if(consumed) return true
                    if(dragging) { val screen=resources.displayMetrics; val baseX=when(settings.string("dock","Right")) { "Left"->dp(16); "Center"->(screen.widthPixels-width)/2; else->screen.widthPixels-width-dp(16) }; settings.set("pill_x",params.x-baseX); settings.set("pill_y",params.y-((imeTop ?: (screen.heightPixels-dp(70)))-height-dp(10))) }
                    else if(held) HushEngineController.stopRecording()
                    else if(event.actionMasked==MotionEvent.ACTION_UP) { performClick(); if(wasRecording) HushEngineController.stopRecording() else if(HushEngineController.state.value.stage in listOf("No Model","Error")) startActivity(Intent(this@HushAccessibilityService,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) else HushEngineController.startRecording() }
                }
            }; return true
        }
    }
}
object TextInsertion {
    fun splice(current: String, insertion: String, selectionStart: Int, selectionEnd: Int): Pair<String,Int> {
        val a=if(selectionStart<0) current.length else selectionStart.coerceIn(0,current.length)
        val b=if(selectionEnd<0) a else selectionEnd.coerceIn(0,current.length)
        val start=minOf(a,b); val end=maxOf(a,b)
        return current.take(start)+insertion+current.drop(end) to start+insertion.length
    }
}
