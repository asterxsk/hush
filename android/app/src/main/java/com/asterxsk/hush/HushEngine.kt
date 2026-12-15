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
    val rawText: String = "",
) {
    fun json() = JSONObject()
        .put("id", id)
        .put("text", text)
        .put("raw_text", rawText)
        .put("timestamp", timestamp)
        .put("duration", duration)
        .put("model", model)
        .put("language", language)
        .put("starred", starred)
        .put("wav", wav)
}

data class CleanupProviderConfig(
    val id: String,
    val enabled: Boolean,
    val model: String = "",
    val apiFormat: String = "openai",
    val baseUrl: String = "",
)

data class CleanupDownloadState(
    val active: Boolean = false,
    val progress: Float = 0f,
    val speed: Long = 0,
    val stage: String = "",
    val error: String = "",
)

data class CleanupTestResult(
    val provider: String,
    val ok: Boolean,
    val output: String = "",
    val latencyMs: Long = 0,
    val rateLimited: Boolean = false,
    val error: String = "",
)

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

    fun cleanupProviders(): List<CleanupProviderConfig> {
        val raw = string("cleanup_providers", "")
        val parsed = runCatching {
            val arr = JSONArray(raw)
            (0 until arr.length()).mapNotNull { i ->
                val o = arr.optJSONObject(i) ?: return@mapNotNull null
                val id = o.optString("id")
                if (id !in listOf("groq", "custom")) return@mapNotNull null
                CleanupProviderConfig(
                    id = id,
                    enabled = o.optBoolean("enabled", id == "groq"),
                    model = o.optString("model", ""),
                    apiFormat = if (id == "custom") o.optString("api_format", "openai") else "openai",
                    baseUrl = if (id == "custom") o.optString("base_url", "") else "",
                )
            }
        }.getOrDefault(emptyList())
        val base = parsed.distinctBy { it.id }.toMutableList()
        for (req in listOf("groq", "custom")) {
            if (base.none { it.id == req }) {
                base.add(CleanupProviderConfig(req, req == "groq", ""))
            }
        }
        return base
    }

    fun saveCleanupProviders(list: List<CleanupProviderConfig>) {
        val arr = JSONArray()
        for (item in list) {
            arr.put(
                JSONObject()
                    .put("id", item.id)
                    .put("enabled", item.enabled)
                    .put("model", item.model)
                    .put("api_format", item.apiFormat)
                    .put("base_url", item.baseUrl),
            )
        }
        set("cleanup_providers", arr.toString())
    }

    fun notifyChanged() {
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
        val providersArr = JSONArray()
        for (p in cleanupProviders()) {
            providersArr.put(
                JSONObject()
                    .put("id", p.id)
                    .put("enabled", p.enabled)
                    .put("model", p.model)
                    .put("api_format", p.apiFormat)
                    .put("base_url", p.baseUrl),
            )
        }
        val cleanupObj = JSONObject()
            .put("mode", string("cleanup_mode", "rules"))
            .put("local_model", HushEngineController.RECOMMENDED_CLEANUP_FILENAME)
            .put("providers", providersArr)
            .put("local_fallback", bool("cleanup_local_fallback", true))
            .put("timeout_ms", int("cleanup_timeout_ms", 8000))
            .put("tone", string("cleanup_tone", "neutral"))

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
            .put("stt_provider", string("stt_provider", "local"))
            .put("cleanup", cleanupObj)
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
                    o.optString("raw_text", ""),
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
    const val RECOMMENDED_CLEANUP_FILENAME = "scribekey-cleanup-fast-350m-v1.1-Q8_0.gguf"
    const val ERROR_AUTO_DISMISS_MS = 5_000L

    lateinit var context: Context; private set
    lateinit var settings: HushSettings; private set
    lateinit var secrets: HushSecureStore; private set
    lateinit var history: HistoryStore; private set
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val state = MutableStateFlow(EngineState())
    val models = MutableStateFlow<List<File>>(emptyList())
    val cleanupModelInstalled = MutableStateFlow(false)
    val cleanupDownload = MutableStateFlow(CleanupDownloadState())
    val providerModels = MutableStateFlow<Map<String, List<String>>>(emptyMap())
    val providerModelsLoading = MutableStateFlow<Map<String, Boolean>>(emptyMap())
    val cleanupTestResult = MutableStateFlow<CleanupTestResult?>(null)
    val cleanupTestingProvider = MutableStateFlow<String?>(null)
    val recorder = HushAudioRecorder()
    private var unloadJob: Job? = null
    private var preloadJob: Job? = null
    private var busyJob: Job? = null
    private var errorResetJob: Job? = null
    @Volatile private var loadedPath = ""
    var onTranscript: ((String) -> Unit)? = null
    val modelsDir get() = File(context.filesDir, "models").apply { mkdirs() }
    val cleanupModelsDir get() = File(context.filesDir, "cleanup-models").apply { mkdirs() }
    val cleanupModelFile get() = File(cleanupModelsDir, RECOMMENDED_CLEANUP_FILENAME)

    fun initialize(app: Context) {
        context = app.applicationContext
        settings = HushSettings(context)
        secrets = HushSecureStore(context)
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
                refreshCleanupModel()
                state.value = EngineState(idleStage())
            }.onFailure { fail(it) }
        }
    }

    fun parse(raw: String): JSONObject = NativePayload.parse(raw)

    fun sttProvider(): String = settings.string("stt_provider", "local")

    fun sttApiKey(): String? = when (sttProvider()) {
        "groq" -> secrets.getKey("groq")
        "grok" -> secrets.getKey("grok")
        else -> null
    }

    fun isSttReady(): Boolean = when (sttProvider()) {
        "local" -> models.value.isNotEmpty()
        else -> sttApiKey() != null
    }

    fun refreshCleanupModel() {
        val f = cleanupModelFile
        cleanupModelInstalled.value = f.isFile && f.length() >= 1024L
    }

    fun setApiKey(provider: String, value: String) {
        secrets.setKey(provider, value)
        if (HushNative.isLoaded) HushNative.resetCleanupProviderState(provider)
        if (provider == "custom") {
            val providers = settings.cleanupProviders()
            if (providers.any { it.id == "custom" && !it.enabled }) {
                settings.saveCleanupProviders(providers.map { if (it.id == "custom") it.copy(enabled = true) else it })
            }
        }
        settings.notifyChanged()
        if (provider in listOf("groq", "custom") && value.isNotBlank()) {
            fetchProviderModels(provider)
        }
        if (state.value.stage in listOf("No Model", "Standby", "Ready")) {
            state.value = EngineState(idleStage())
        }
    }

    fun deleteApiKey(provider: String) {
        secrets.deleteKey(provider)
        if (HushNative.isLoaded) HushNative.resetCleanupProviderState(provider)
        if (provider in listOf("groq", "custom")) {
            val providers = settings.cleanupProviders()
            settings.saveCleanupProviders(providers.map { if (it.id == provider) it.copy(model = "") else it })
            providerModels.value = providerModels.value - provider
        }
        settings.notifyChanged()
        if (state.value.stage in listOf("No Model", "Standby", "Ready")) {
            state.value = EngineState(idleStage())
        }
    }

    fun downloadCleanupModel() {
        if (cleanupDownload.value.active || !HushNative.isLoaded) return
        scope.launch(Dispatchers.IO) {
            cleanupDownload.value = CleanupDownloadState(active = true, stage = "Connecting…")
            runCatching {
                parse(
                    HushNative.downloadCleanupModel(
                        cleanupModelsDir.path,
                        DownloadProgressListener { received, total, speed, stage ->
                            cleanupDownload.value = CleanupDownloadState(
                                active = true,
                                progress = if (total > 0) received.toFloat() / total else 0f,
                                speed = speed,
                                stage = stage,
                            )
                        },
                    ),
                )
                refreshCleanupModel()
                cleanupDownload.value = CleanupDownloadState(active = false)
            }.onFailure { err ->
                refreshCleanupModel()
                cleanupDownload.value = CleanupDownloadState(
                    active = false,
                    error = err.message ?: "Download failed",
                )
            }
        }
    }

    fun cancelCleanupDownload() {
        if (HushNative.isLoaded) HushNative.cancelCleanupDownload()
    }

    fun deleteCleanupModel() {
        scope.launch(Dispatchers.IO) {
            if (HushCleanupNative.isLoaded) HushCleanupNative.unloadModel()
            cleanupModelFile.delete()
            refreshCleanupModel()
            if (settings.string("cleanup_mode", "rules") == "local") {
                settings.set("cleanup_mode", "rules")
            }
        }
    }

    fun fetchProviderModels(provider: String) {
        if (!HushNative.isLoaded) return
        val key = secrets.getKey(provider).orEmpty()
        val cfg = settings.cleanupProviders().firstOrNull { it.id == provider }
        val apiFormat = cfg?.apiFormat ?: "openai"
        val baseUrl = cfg?.baseUrl ?: ""
        providerModelsLoading.value = providerModelsLoading.value + (provider to true)
        scope.launch(Dispatchers.IO) {
            runCatching {
                val res = parse(HushNative.fetchProviderModels(provider, key, apiFormat, baseUrl))
                val arr = res.optJSONArray("models") ?: JSONArray()
                val list = (0 until arr.length()).mapNotNull { arr.optString(it).takeIf { s -> s.isNotBlank() } }
                providerModels.value = providerModels.value + (provider to list)
                val providers = settings.cleanupProviders()
                val current = providers.firstOrNull { it.id == provider }?.model.orEmpty()
                val validCurrent = current.takeIf { c -> c.isNotBlank() && list.any { it.equals(c, ignoreCase = true) } }
                val selected = validCurrent ?: res.optString("selected_model", "").ifBlank { list.firstOrNull().orEmpty() }
                if (selected.isNotBlank() && selected != current) {
                    settings.saveCleanupProviders(providers.map { if (it.id == provider) it.copy(model = selected) else it })
                }
            }.onFailure { fail(it) }
            providerModelsLoading.value = providerModelsLoading.value + (provider to false)
        }
    }

    fun testCleanupProvider(provider: String) {
        if (!HushNative.isLoaded) return
        cleanupTestingProvider.value = provider
        cleanupTestResult.value = null
        scope.launch(Dispatchers.IO) {
            val sample = "um so I need to buy milk eggs and uh bread"
            if (provider == "local") {
                if (!cleanupModelInstalled.value) {
                    cleanupTestResult.value = CleanupTestResult("local", false, error = "Download ScribeKey Fast first.")
                    cleanupTestingProvider.value = null
                    return@launch
                }
                if (!HushCleanupNative.isLoaded) {
                    cleanupTestResult.value = CleanupTestResult("local", false, error = "Local cleanup runtime unavailable.")
                    cleanupTestingProvider.value = null
                    return@launch
                }
                val start = System.currentTimeMillis()
                runCatching {
                    val promptRes = JSONObject(HushNative.buildLocalCleanupPrompt(sample, "en", "Hush", settings.string("cleanup_tone", "neutral")))
                    val prompt = promptRes.optString("prompt")
                    val rawRes = parse(HushCleanupNative.clean(cleanupModelFile.path, prompt, 128, 4))
                    val cleaned = HushNative.sanitizeLocalCleanup(rawRes.optString("text"), settings.json()).trim()
                    cleanupTestResult.value = CleanupTestResult(
                        provider = "local",
                        ok = true,
                        output = cleaned,
                        latencyMs = rawRes.optLong("latency_ms", System.currentTimeMillis() - start),
                    )
                }.onFailure { err ->
                    cleanupTestResult.value = CleanupTestResult("local", false, error = err.message ?: "Test failed")
                }
                if (settings.int("unload", HushSettings.DEFAULT_UNLOAD_MINUTES) == 0 && HushCleanupNative.isLoaded) {
                    HushCleanupNative.unloadModel()
                }
                cleanupTestingProvider.value = null
                return@launch
            }

            val key = secrets.getKey(provider).orEmpty()
            val cfg = settings.cleanupProviders().firstOrNull { it.id == provider }
            val model = cfg?.model.orEmpty()
            val apiFormat = cfg?.apiFormat ?: "openai"
            val baseUrl = cfg?.baseUrl.orEmpty()
            val timeoutMs = settings.int("cleanup_timeout_ms", 8000).toLong()
            runCatching {
                val res = JSONObject(HushNative.testCleanupProvider(provider, key, model, apiFormat, baseUrl, timeoutMs))
                val resolved = res.optString("resolved_model", "")
                if (resolved.isNotBlank() && model.isBlank()) {
                    val providers = settings.cleanupProviders()
                    settings.saveCleanupProviders(providers.map { if (it.id == provider) it.copy(model = resolved) else it })
                }
                cleanupTestResult.value = CleanupTestResult(
                    provider = provider,
                    ok = res.optBoolean("ok", false),
                    output = res.optString("output", ""),
                    latencyMs = res.optLong("latency_ms", 0),
                    rateLimited = res.optBoolean("rate_limited", false),
                    error = res.optString("error", ""),
                )
            }.onFailure { err ->
                cleanupTestResult.value = CleanupTestResult(provider, false, error = err.message ?: "Test failed")
            }
            cleanupTestingProvider.value = null
        }
    }

    private fun idleStage(): String =
        if (sttProvider() != "local") {
            if (sttApiKey() != null) "Ready" else "No Model"
        } else {
            resolveIdleStage(hasModels = models.value.isNotEmpty(), hasLoadedModel = loadedPath.isNotBlank())
        }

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
        val provider = sttProvider()
        val model = selectedModel()
        if (!HushNative.isLoaded) {
            state.value = EngineState("No Model", "Native runtime unavailable")
            return
        }
        if (provider == "local" && model == null) {
            state.value = EngineState("No Model", "Download or import a voice model in Hush")
            return
        }
        if (provider != "local" && sttApiKey() == null) {
            state.value = EngineState("No Model", "Add your ${provider.uppercase()} API key in Hush")
            return
        }
        unloadJob?.cancel()
        errorResetJob?.cancel()
        if (provider == "local" && model != null && loadedPath != model.path && preloadJob?.isActive != true) {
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
        if (HushCleanupNative.isLoaded) HushCleanupNative.cancel()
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

    private fun runLocalAiCleanup(raw: String, lang: String?, settingsJson: String): String? {
        if (!cleanupModelInstalled.value || !HushCleanupNative.isLoaded) return null
        val promptObj = runCatching {
            JSONObject(
                HushNative.buildLocalCleanupPrompt(
                    raw,
                    lang,
                    null,
                    settings.string("cleanup_tone", "neutral"),
                ),
            )
        }.getOrNull() ?: return null
        if (!promptObj.optBoolean("supported", false)) return null
        val prompt = promptObj.optString("prompt")
        if (prompt.isBlank()) return null
        val maxTokens = (raw.split(Regex("\\s+")).size * 2 + 48).coerceIn(64, 512)
        val res = runCatching {
            parse(HushCleanupNative.clean(cleanupModelFile.path, prompt, maxTokens, 4))
        }.getOrNull() ?: return null
        val cleaned = HushNative.sanitizeLocalCleanup(res.optString("text"), settingsJson)
        return cleaned.takeIf { it.isNotBlank() }
    }

    private fun runCleanupStage(raw: String, lang: String?, settingsJson: String): Pair<String, String?> {
        if (raw.isBlank()) return "" to null
        return when (settings.string("cleanup_mode", "rules")) {
            "off", "rules" -> HushNative.runRulesCleanup(raw, settingsJson) to null
            "local" -> {
                val localOut = runLocalAiCleanup(raw, lang, settingsJson)
                (localOut ?: HushNative.runRulesCleanup(raw, settingsJson)) to null
            }
            "cloud" -> {
                val cloudRes = runCatching {
                    JSONObject(
                        HushNative.cleanWithCloud(
                            raw,
                            lang,
                            null,
                            settingsJson,
                            secrets.allKeysJson(),
                        ),
                    )
                }.getOrNull()
                if (cloudRes != null && cloudRes.optBoolean("ok", false)) {
                    val used = cloudRes.optString("used_provider", "rules")
                    val notice = cloudRes.optString("notice", "").takeIf { it.isNotBlank() }
                    val text = cloudRes.optString("text", "")
                    if (used == "rules" && settings.bool("cleanup_local_fallback", true)) {
                        val localOut = runLocalAiCleanup(raw, lang, settingsJson)
                        (localOut ?: text) to notice
                    } else {
                        text to notice
                    }
                } else if (cloudRes != null && cloudRes.optBoolean("cancelled", false)) {
                    throw CancellationException("Cleanup cancelled")
                } else {
                    HushNative.runRulesCleanup(raw, settingsJson) to null
                }
            }
            else -> HushNative.runRulesCleanup(raw, settingsJson) to null
        }
    }

    private fun transcribe(pcm: FloatArray, insert: Boolean = true) {
        val provider = sttProvider()
        val model = selectedModel()
        if (provider == "local" && model == null) return
        val duration = pcm.size * 1000L / 16000
        busyJob = scope.launch(Dispatchers.IO) {
            try {
                require(pcm.isNotEmpty()) { "No audio captured" }
                val settingsJson = settings.json()
                val result = if (provider == "local") {
                    val activePreload = preloadJob
                    if (activePreload?.isActive == true) {
                        state.value = EngineState("Loading")
                        activePreload.join()
                    }
                    val targetModel = model!!
                    if (loadedPath != targetModel.path) {
                        state.value = EngineState("Loading")
                        parse(HushNative.loadModel(targetModel.path, "cpu"))
                        loadedPath = targetModel.path
                    }
                    ensureActive()
                    state.value = EngineState("Transcribing")
                    parse(HushNative.transcribePcm(pcm, duration, settingsJson, targetModel.path))
                } else {
                    ensureActive()
                    state.value = EngineState("Transcribing")
                    val key = sttApiKey() ?: error("Add your ${provider.uppercase()} API key first")
                    parse(HushNative.transcribeCloudPcm(pcm, settingsJson, key))
                }
                ensureActive()
                val rawText = result.optString("raw_text", "").trim()
                val detectedLang = if (result.isNull("language")) {
                    settings.string("language", "auto")
                } else {
                    result.optString("language", "auto")
                }
                val (cleaned, cleanupNotice) = runCleanupStage(rawText, detectedLang, settingsJson)
                ensureActive()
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
                    result.optString("model_name", model?.name ?: provider),
                    detectedLang,
                    wav = wav,
                    rawText = if (rawText.isNotBlank() && rawText != text) rawText else "",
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
                    if (insert) onTranscript?.invoke(cleaned) ?: copyText(context, cleaned)
                }
                state.value = EngineState("Ready", cleanupNotice.orEmpty())
            } catch (t: Throwable) {
                if (t !is CancellationException) fail(t)
            } finally {
                HushRecordingService.stop(context)
                if (state.value.stage == "Cancelling") state.value = EngineState(idleStage())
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
                    state.value = EngineState(idleStage())
                }
            }
            if (HushCleanupNative.isLoaded) {
                HushCleanupNative.unloadModel()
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
