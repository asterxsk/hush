package com.asterxsk.hush

import android.Manifest
import android.app.*
import android.content.*
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.media.*
import android.os.*
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlin.math.pow
import kotlin.math.sqrt

class HushAudioRecorder {
    val level=MutableStateFlow(0f)
    @Volatile private var running=false
    private var audio: AudioRecord?=null
    private var thread: Thread?=null
    private val chunks=mutableListOf<FloatArray>()
    fun start(context: Context) {
        check(context.checkSelfPermission(Manifest.permission.RECORD_AUDIO)==PackageManager.PERMISSION_GRANTED) { "Allow microphone access in Hush first" }
        if(running) return
        var format=AudioFormat.ENCODING_PCM_FLOAT
        fun create(encoding: Int): AudioRecord { val min=AudioRecord.getMinBufferSize(16000,AudioFormat.CHANNEL_IN_MONO,encoding); require(min>0) { "16 kHz recording unavailable" }; return AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION,16000,AudioFormat.CHANNEL_IN_MONO,encoding,maxOf(min,16000)) }
        var record=runCatching { create(format) }.getOrNull()
        if(record==null || record.state!=AudioRecord.STATE_INITIALIZED) { record?.release(); format=AudioFormat.ENCODING_PCM_16BIT; record=create(format) }
        check(record.state==AudioRecord.STATE_INITIALIZED) { "Microphone unavailable" }; audio=record; chunks.clear(); record.startRecording(); check(record.recordingState==AudioRecord.RECORDSTATE_RECORDING)
        running=true
        thread=Thread({ Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            val floats=FloatArray(1024); val shorts=ShortArray(1024)
            try { while(running) {
                val n=if(format==AudioFormat.ENCODING_PCM_FLOAT) record.read(floats,0,floats.size,AudioRecord.READ_BLOCKING) else record.read(shorts,0,shorts.size,AudioRecord.READ_BLOCKING)
                if(n<0) { running=false; break }; if(n==0) continue
                val samples=if(format==AudioFormat.ENCODING_PCM_FLOAT) floats.copyOf(n) else FloatArray(n) { shorts[it]/32768f }
                synchronized(chunks) { chunks.add(samples) }
                val rms=sqrt(samples.sumOf { (it*it).toDouble() }/n).toFloat(); val shaped=(rms*8.5f).pow(0.75f).coerceIn(0f,1f); val rate=if(shaped>level.value) 0.45f else 0.22f; level.value+=((shaped-level.value)*rate)
                if(synchronized(chunks) { chunks.size }>=14063) running=false // Bound recordings to 15 minutes.
            } } catch(_: Exception) { running=false }
        },"Hush microphone").also { it.start() }
    }
    fun stop(): FloatArray { running=false; runCatching { audio?.stop() }; thread?.join(1500); audio?.release(); audio=null; thread=null; level.value=0f; return synchronized(chunks) { val all=FloatArray(chunks.sumOf { it.size }); var offset=0; chunks.forEach { it.copyInto(all,offset); offset+=it.size }; chunks.clear(); all } }
}
class HushRecordingService : Service() {
    override fun onBind(intent: Intent?)=null
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val channel=NotificationChannel("hush_active","Hush activity",NotificationManager.IMPORTANCE_LOW).apply { setSound(null,null); enableVibration(false) }
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        val open=PendingIntent.getActivity(this,0,Intent(this,MainActivity::class.java),PendingIntent.FLAG_IMMUTABLE)
        val microphone=intent?.getBooleanExtra("microphone",true) ?: true
        val notification=Notification.Builder(this,"hush_active").setSmallIcon(android.R.drawable.ic_btn_speak_now).setContentTitle("Hush").setContentText(if(microphone) "Local dictation is active" else "Downloading voice model").setContentIntent(open).setOngoing(true).setOnlyAlertOnce(true).build()
        if(Build.VERSION.SDK_INT>=30) startForeground(10,notification,if(microphone) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        else if(Build.VERSION.SDK_INT>=29 && !microphone) startForeground(10,notification,ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        else startForeground(10,notification)
        return START_NOT_STICKY
    }
    companion object { fun start(context: Context,microphone: Boolean) { context.startForegroundService(Intent(context,HushRecordingService::class.java).putExtra("microphone",microphone)) }; fun stop(context: Context) { context.stopService(Intent(context,HushRecordingService::class.java)) } }
}
object HushSoundPlayer {
    private val pool=SoundPool.Builder().setMaxStreams(2).setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()).build()
    private val sounds=mutableMapOf<String,Int>()
    private val loaded=mutableSetOf<Int>()
    init { pool.setOnLoadCompleteListener { _,id,status -> if(status==0) synchronized(loaded) { loaded.add(id) } } }
    fun play(context: Context,start: Boolean,preview: Boolean=false) {
        val settings=HushEngineController.settings; if(!preview && !settings.bool("audio_feedback",true)) return
        val name="${settings.string("sound","marimba")}_${if(start) "start" else "stop"}.wav"
        val id=sounds.getOrPut(name) { runCatching { context.assets.openFd("sounds/$name").use { pool.load(it,1) } }.getOrDefault(0) }
        val volume=settings.int("audio_feedback_volume",60)/100f
        HushEngineController.scope.launch { repeat(20) { if(synchronized(loaded) { id in loaded }) { pool.play(id,volume,volume,1,0,1f); return@launch }; delay(25) } }
    }
}
object HushPlayback {
    private var job: Job?=null
    val playing=MutableStateFlow("")
    fun stop() { job?.cancel(); playing.value="" }
    fun play(entry: HistoryEntry) { if(playing.value==entry.id) { stop(); return }; stop(); if(!com.asterxsk.hush.nativebridge.HushNative.isLoaded) return
        job=HushEngineController.scope.launch(Dispatchers.IO) { var track: AudioTrack?=null; try { val pcm=com.asterxsk.hush.nativebridge.HushNative.readWav16k(entry.wav) ?: return@launch; playing.value=entry.id
            track=AudioTrack.Builder().setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build()).setAudioFormat(AudioFormat.Builder().setSampleRate(16000).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).setEncoding(AudioFormat.ENCODING_PCM_FLOAT).build()).setBufferSizeInBytes(maxOf(8192,AudioTrack.getMinBufferSize(16000,AudioFormat.CHANNEL_OUT_MONO,AudioFormat.ENCODING_PCM_FLOAT))).setTransferMode(AudioTrack.MODE_STREAM).build()
            track.play(); var offset=0; while(offset<pcm.size && isActive) { val count=track.write(pcm,offset,minOf(2048,pcm.size-offset),AudioTrack.WRITE_BLOCKING); if(count<=0) break; offset+=count }; while(isActive && track.playbackHeadPosition<pcm.size) delay(30)
        } catch(_: Exception) { } finally { track?.stop(); track?.release(); playing.value="" } }
    }
}
