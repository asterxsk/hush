package com.asterxsk.hush

import android.app.Application
import android.content.Context
import android.net.Uri
import com.asterxsk.hush.nativebridge.*
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.*
import org.json.*
import java.io.File
import java.util.UUID

class HushApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        HushEngineController.initialize(this)
    }
}

enum class PillVisibility { WHEN_KEYBOARD_OPEN, ALWAYS, HIDDEN }

data class HistoryEntry(
    val id: String,
    val text: String,
    val timestamp: Long,
    val duration: Long,
    val model: String,
    val language: String,
    val starred: Boolean = false,
    val wav: String = "",
) {
    fun json() = JSONObject()
        .put("id", id)
        .put("text", text)
        .put("timestamp", timestamp)
        .put("duration", duration)
        .put("model", model)
        .put("language", language)
        .put("starred", starred)
        .put("wav", wav)
}

class HushSettings(context: Context) {
    private val prefs = context.getSharedPreferences("hush", Context.MODE_PRIVATE)
    private val revision = androidx.compose.runtime.mutableIntStateOf(0)
    val changes = MutableStateFlow(0)

    fun string(key: String, default: String = ""): String {
        revision.intValue
        return prefs.getString(key, default) ?: default
    }

    fun bool(key: String, default: Boolean = false): Boolean {
        revision.intValue
        return prefs.getBoolean(key, default)
    }

    fun int(key: String, default: Int = 0): Int {
        revision.intValue
        return prefs.getInt(key, default)
    }

    @Synchronized
    fun set(key: String, value: Any) {
        setAll(key to value)
    }

    @Synchronized
    fun setAll(vararg pairs: Pair<String, Any>) {
        prefs.edit().apply {
            for ((key, value) in pairs) {
                when (value) {
                    is String -> putString(key, value)
                    is Boolean -> putBoolean(key, value)
                    is Int -> putInt(key, value)
                }
            }
        }.apply()
        revision.intValue++
        changes.value++
    }

    fun json(): String {
        val unloadMinutes = int("unload", DEFAULT_UNLOAD_MINUTES)
        val unloadValue = when (unloadMinutes) {
            0 -> "immediately"
            -1 -> "never"
            else -> "min_$unloadMinutes"
        }
        return JSONObject()
            .put("compute_device", "cpu")
            .put("selected_language", string("language", "auto"))
            .put("filler_word_removal_enabled", bool("remove_fillers", true))
            .put("custom_words", JSONArray(string("vocabulary").split(',').map { it.trim() }.filter { it.isNotEmpty() }))
            .put("word_correction_threshold", int("fuzzy", 18) / 100.0)
            .put("append_trailing_space", bool("trailing_space", true))
            .put("vad_enabled", true)
            .put("long_form_chunking", true)
            .put("model_unload_timeout", unloadValue)
            .toString()
    }

    companion object {
        const val DEFAULT_UNLOAD_MINUTES = 0
        const val DEFAULT_HISTORY_LIMIT = 5
    }
}

class HistoryStore(context: Context) {
    private val file = File(context.filesDir, "history.json")
    val entries = MutableStateFlow<List<HistoryEntry>>(emptyList())

    init {
        runCatching {
            val a = JSONArray(file.readText())
            entries.value = (0 until a.length()).map {
                val o = a.getJSONObject(it)
                HistoryEntry(
                    o.optString("id"),
                    o.optString("text"),
                    o.optLong("timestamp"),
                    o.optLong("duration"),
                    o.optString("model"),
                    o.optString("language"),
                    o.optBoolean("starred"),
                    o.optString("wav"),
                )
            }
        }
    }

    @Synchronized
    fun update(list: List<HistoryEntry>) {
        val tmp = File(file.path + ".tmp")
        tmp.writeText(JSONArray(list.map { it.json() }).toString())
        check(tmp.renameTo(file))
        entries.value = list
    }

    fun delete(entry: HistoryEntry) {
        entry.wav.takeIf { it.isNotBlank() }?.let { File(it).delete() }
        update(entries.value.filter { it.id != entry.id })
    }
}

data class EngineState(
    val stage: String = "Standby",
    val message: String = "",
    val progress: Float = 0f,
    val speed: Long = 0,
    val downloadStage: String = "",
    val downloading: Boolean = false,
)

// This singleton retains only applicationContext, never an Activity or Service.
@android.annotation.SuppressLint("StaticFieldLeak")
object HushEngineController {
    const val RECOMMENDED_MODEL_FILENAME = "fluid-speech-pro-Q8_0.gguf"
    const val ERROR_AUTO_DISMISS_MS = 5_000L

    lateinit var context: Context; private set
    lateinit var settings: HushSettings; private set
    lateinit var history: HistoryStore; private set
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val state = MutableStateFlow(EngineState())
    val models = MutableStateFlow<List<File>>(emptyList())
    val recorder = HushAudioRecorder()
    private var unloadJob: Job? = null
    private var preloadJob: Job? = null
    private var busyJob: Job? = null
    private var errorResetJob: Job? = null
    @Volatile private var loadedPath = ""
    var onImeTranscript: ((String) -> Boolean)? = null
    var onTranscript: ((String) -> Unit)? = null
    val modelsDir get() = File(context.filesDir, "models").apply { mkdirs() }

    fun initialize(app: Context) {
        context = app.applicationContext
        settings = HushSettings(context)
        history = HistoryStore(context)
        scope.launch(Dispatchers.IO) {
            if (!HushNative.isLoaded) {
                state.value = EngineState("No Model", "Native runtime unavailable: ${HushNative.loadError}")
                return@launch
            }
            runCatching {
                val vad = File(modelsDir, "silero-vad-v6.2-F32.gguf")
                if (!vad.exists()) {
                    context.assets.open("models/${vad.name}").use { input ->
                        vad.outputStream().use { input.copyTo(it) }
                    }
                }
                val runtime = parse(HushNative.initRuntime(context.filesDir.path, vad.path))
                settings.set("engine_version", runtime.optString("engine_version", "unknown"))
                refreshModels()
                state.value = EngineState(if (models.value.isEmpty()) "No Model" else "Standby")
            }.onFailure { fail(it) }
        }
    }

    fun parse(raw: String): JSONObject = NativePayload.parse(raw)

    private fun idleStage(): String =
        resolveIdleStage(hasModels = models.value.isNotEmpty(), hasLoadedModel = loadedPath.isNotBlank())

    private fun fail(t: Throwable) {
        errorResetJob?.cancel()
        val errorState = EngineState("Error", t.message ?: "Operation failed")
        state.value = errorState
        errorResetJob = scope.launch {
            delay(ERROR_AUTO_DISMISS_MS)
            if (state.value == errorState) {
                state.value = EngineState(idleStage())
            }
        }
    }

    fun refreshModels() {
        models.value = modelsDir.listFiles()
            ?.filter { it.extension.lowercase() in listOf("gguf", "bin") && !it.name.startsWith("silero") }
            ?.sortedBy { it.name }
            ?: emptyList()
    }

    fun hasRecommendedModel(): Boolean =
        models.value.any { it.name.equals(RECOMMENDED_MODEL_FILENAME, ignoreCase = true) }

    fun selectedModel(): File? =
        models.value.firstOrNull { it.path == settings.string("model") } ?: models.value.firstOrNull()

    fun selectModel(file: File) {
        if (state.value.stage in listOf("Recording", "Transcribing", "Loading", "Cancelling")) return
        errorResetJob?.cancel()
        settings.set("model", file.path)
        scope.launch(Dispatchers.IO) {
            if (HushNative.isLoaded) HushNative.unloadModel()
            loadedPath = ""
            state.value = EngineState("Standby")
        }
    }

    fun deleteModel(file: File) {
        if (state.value.stage in listOf("Recording", "Transcribing", "Loading", "Cancelling")) return
        errorResetJob?.cancel()
        scope.launch(Dispatchers.IO) {
            if (loadedPath == file.path && HushNative.isLoaded) {
                HushNative.unloadModel()
                loadedPath = ""
            }
            file.delete()
            refreshModels()
            state.value = EngineState(if (models.value.isEmpty()) "No Model" else "Standby")
        }
    }

    fun importModel(uri: Uri) {
        errorResetJob?.cancel()
        scope.launch(Dispatchers.IO) {
            runCatching {
                val name = context.contentResolver
                    .query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)
                    ?.use { if (it.moveToFirst()) it.getString(0) else null }
                    ?: "imported.gguf"
                require(name.endsWith(".gguf", true)) { "Choose a GGUF voice model" }
                val target = File(modelsDir, File(name).name)
                val tmp = File(target.path + ".part")
                context.contentResolver.openInputStream(uri)!!.use { input ->
                    tmp.outputStream().use { input.copyTo(it) }
                }
                require(tmp.length() > 4) { "Empty model" }
                tmp.inputStream().use { input ->
                    val header = ByteArray(4)
                    require(input.read(header) == 4 && String(header, Charsets.US_ASCII) == "GGUF") {
                        "Invalid GGUF file"
                    }
                }
                check(tmp.renameTo(target))
                settings.set("model", target.path)
                refreshModels()
                state.value = EngineState("Standby")
            }.onFailure { fail(it) }
        }
    }

    fun download() {
        if (state.value.downloading || state.value.stage in listOf("Recording", "Transcribing", "Loading", "Cancelling")) return
        if (!HushNative.isLoaded) {
            fail(IllegalStateException("Native library unavailable"))
            return
        }
        HushRecordingService.start(context, false)
        errorResetJob?.cancel()
        busyJob = scope.launch(Dispatchers.IO) {
            state.value = EngineState(downloading = true)
            runCatching {
                val res = parse(
                    HushNative.downloadRecommendedModel(
                        modelsDir.path,
                        DownloadProgressListener { received, total, speed, stage ->
                            state.value = EngineState(
                                "Standby",
                                progress = if (total > 0) received.toFloat() / total else 0f,
                                speed = speed,
                                downloadStage = stage,
                                downloading = true,
                            )
                        },
                    ),
                )
                refreshModels()
                val downloadedPath = res.optString("path")
                if (downloadedPath.isNotBlank()) {
                    settings.set("model", downloadedPath)
                }
                state.value = EngineState("Standby")
            }.onFailure { fail(it) }
            HushRecordingService.stop(context)
        }
    }

    fun cancelDownload() {
        if (HushNative.isLoaded) HushNative.cancelDownload()
    }

    fun startRecording() {
        if (state.value.downloading || state.value.stage in listOf("Recording", "Transcribing", "Loading", "Cancelling")) return
        if (context.checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            fail(IllegalStateException("Allow microphone access in Hush first"))
            return
        }
        val model = selectedModel()
        if (!HushNative.isLoaded || model == null) {
            state.value = EngineState("No Model", "Download or import a voice model in Hush")
            return
        }
        unloadJob?.cancel()
        errorResetJob?.cancel()
        // Preload the voice model concurrently while the user speaks so transcription starts
        // immediately when recording stops.
        if (loadedPath != model.path && preloadJob?.isActive != true) {
            val targetPath = model.path
            preloadJob = scope.launch(Dispatchers.IO) {
                runCatching {
                    parse(HushNative.loadModel(targetPath, "cpu"))
                    loadedPath = targetPath
                }
            }
        }
        runCatching {
            runCatching { HushRecordingService.start(context, true) }
            recorder.start(context)
            HushSoundPlayer.play(context, true)
            state.value = EngineState("Recording")
        }.onFailure {
            HushRecordingService.stop(context)
            scheduleUnload()
            fail(it)
        }
    }

    fun stopRecording() {
        if (state.value.stage != "Recording") return
        val pcm = recorder.stop()
        HushSoundPlayer.play(context, false)
        transcribe(pcm)
    }

    fun cancel() {
        if (state.value.downloading || state.value.stage == "Cancelling") return
        errorResetJob?.cancel()
        val processing = state.value.stage in listOf("Loading", "Transcribing")
        recorder.stop()
        if (HushNative.isLoaded) HushNative.cancelTranscription()
        if (processing) {
            state.value = EngineState("Cancelling")
            busyJob?.cancel()
        } else {
            HushRecordingService.stop(context)
            state.value = EngineState("Standby")
            scheduleUnload()
        }
    }

    fun retranscribe(entry: HistoryEntry) {
        if (!HushNative.isLoaded || state.value.stage in listOf("Recording", "Loading", "Transcribing", "Cancelling")) return
        scope.launch(Dispatchers.IO) {
            runCatching {
                HushNative.readWav16k(entry.wav)?.let { transcribe(it, false) }
                    ?: error("Recording no longer retained")
            }.onFailure { fail(it) }
        }
    }

    fun applyHistoryLimit(limit: Int = settings.int("history_limit", HushSettings.DEFAULT_HISTORY_LIMIT)) {
        val all = history.entries.value
        val kept = trimHistory(all, limit)
        if (kept.size != all.size) {
            val keptIds = kept.mapTo(HashSet()) { it.id }
            all.filter { it.id !in keptIds }.forEach {
                if (it.wav.isNotBlank()) File(it.wav).delete()
            }
            history.update(kept)
        }
    }

    fun onUnloadSettingChanged() {
        if (state.value.stage !in listOf("Recording", "Loading", "Transcribing", "Cancelling")) {
            scheduleUnload()
        }
    }

    private fun transcribe(pcm: FloatArray, insert: Boolean = true) {
        val model = selectedModel() ?: return
        val duration = pcm.size * 1000L / 16000
        busyJob = scope.launch(Dispatchers.IO) {
            try {
                require(pcm.isNotEmpty()) { "No audio captured" }
                val activePreload = preloadJob
                if (activePreload?.isActive == true) {
                    state.value = EngineState("Loading")
                    activePreload.join()
                }
                if (loadedPath != model.path) {
                    state.value = EngineState("Loading")
                    parse(HushNative.loadModel(model.path, "cpu"))
                    loadedPath = model.path
                }
                ensureActive()
                state.value = EngineState("Transcribing")
                val result = parse(HushNative.transcribePcm(pcm, duration, settings.json(), model.path))
                ensureActive()
                val cleaned = result.optString("cleaned_text", result.optString("raw_text"))
                val text = cleaned.trim()
                require(text.isNotBlank()) { "No speech detected" }
                val id = UUID.randomUUID().toString()
                var wav = ""
                if (settings.bool("retain_recordings", true)) {
                    val file = File(context.filesDir, "recordings/$id.wav")
                    file.parentFile?.mkdirs()
                    if (HushNative.writeWav16k(file.path, pcm)) wav = file.path
                }
                val entry = HistoryEntry(
                    id,
                    text,
                    System.currentTimeMillis(),
                    duration,
                    result.optString("model_name", model.name),
                    if (result.isNull("language")) settings.string("language", "auto") else result.optString("language", "auto"),
                    wav = wav,
                )
                val all = listOf(entry) + history.entries.value
                val limit = settings.int("history_limit", HushSettings.DEFAULT_HISTORY_LIMIT)
                val kept = trimHistory(all, limit)
                val keptIds = kept.mapTo(HashSet()) { it.id }
                all.filter { it.id !in keptIds }.forEach {
                    if (it.wav.isNotBlank()) File(it.wav).delete()
                }
                history.update(kept)
                withContext(Dispatchers.Main) {
                    if (insert) {
                        val handledByIme = onImeTranscript?.invoke(cleaned) == true
                        if (!handledByIme) {
                            onTranscript?.invoke(cleaned) ?: copyText(context, cleaned)
                        }
                    }
                }
                state.value = EngineState("Ready")
            } catch (t: Throwable) {
                if (t !is CancellationException) fail(t)
            } finally {
                HushRecordingService.stop(context)
                if (state.value.stage == "Cancelling") state.value = EngineState("Standby")
                scheduleUnload()
            }
        }
    }

    private fun scheduleUnload() {
        unloadJob?.cancel()
        val minutes = settings.int("unload", HushSettings.DEFAULT_UNLOAD_MINUTES)
        if (minutes < 0) return
        unloadJob = scope.launch(Dispatchers.IO) {
            if (minutes > 0) delay(minutes * 60_000L)
            preloadJob?.join()
            if (state.value.stage in listOf("Recording", "Loading", "Transcribing")) return@launch
            if (HushNative.isLoaded && loadedPath.isNotBlank()) {
                HushNative.unloadModel()
                loadedPath = ""
                if (state.value.stage !in listOf("Error", "No Model")) {
                    state.value = EngineState("Standby")
                }
            }
        }
    }

    fun clearRecordings() {
        File(context.filesDir, "recordings").listFiles()?.forEach { it.delete() }
        history.update(history.entries.value.map { it.copy(wav = "") })
    }
}

internal fun resolveIdleStage(hasModels: Boolean, hasLoadedModel: Boolean): String =
    when {
        !hasModels -> "No Model"
        hasLoadedModel -> "Ready"
        else -> "Standby"
    }

internal fun trimHistory(entries: List<HistoryEntry>, limit: Int): List<HistoryEntry> {
    if (limit <= 0) return entries
    var unstarredSeen = 0
    return entries.filter { entry ->
        if (entry.starred) {
            true
        } else if (unstarredSeen < limit) {
            unstarredSeen++
            true
        } else {
            false
        }
    }
}

fun copyText(context: Context, text: String) {
    (context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager)
        .setPrimaryClip(android.content.ClipData.newPlainText("Hush", text))
}
