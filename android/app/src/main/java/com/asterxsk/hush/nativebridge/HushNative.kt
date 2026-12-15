package com.asterxsk.hush.nativebridge

fun interface DownloadProgressListener { fun onProgress(receivedBytes: Long, totalBytes: Long, bytesPerSec: Long, stage: String) }
object HushNative {
    @Volatile var isLoaded: Boolean = false; private set
    @Volatile var loadError: String? = null; private set
    init { try { System.loadLibrary("hush_android"); isLoaded = true } catch (t: Throwable) { loadError = t.message ?: t::class.java.simpleName; isLoaded = false } }
    external fun initRuntime(appDataDir: String, vadModelPath: String?): String
    external fun getRecommendedModelInfo(): String
    external fun getRecommendedCleanupModelInfo(): String
    external fun scanModels(modelsDir: String): String
    external fun loadModel(modelPath: String, computeDevice: String): String
    external fun unloadModel(): Boolean
    external fun getModelState(): String
    external fun transcribePcm(pcm16k: FloatArray, durationMs: Long, settingsJson: String, modelPath: String): String
    external fun transcribeCloudPcm(pcm16k: FloatArray, settingsJson: String, apiKey: String): String
    external fun cancelTranscription(): Boolean
    external fun downloadRecommendedModel(modelsDir: String, listener: DownloadProgressListener?): String
    external fun cancelDownload(): Boolean
    external fun downloadCleanupModel(modelsDir: String, listener: DownloadProgressListener?): String
    external fun cancelCleanupDownload(): Boolean
    external fun resetCleanupProviderState(provider: String): Boolean
    external fun cleanTranscript(rawText: String, settingsJson: String): String
    external fun runRulesCleanup(rawText: String, settingsJson: String): String
    external fun buildLocalCleanupPrompt(rawText: String, language: String?, appName: String?, tone: String): String
    external fun sanitizeLocalCleanup(rawOutput: String, settingsJson: String): String
    external fun cleanWithCloud(rawText: String, language: String?, appName: String?, settingsJson: String, keysJson: String): String
    external fun fetchProviderModels(provider: String, apiKey: String, apiFormat: String, baseUrl: String): String
    external fun testCleanupProvider(provider: String, apiKey: String, model: String, apiFormat: String, baseUrl: String, timeoutMs: Long): String
    external fun writeWav16k(path: String, pcm16k: FloatArray): Boolean
    external fun readWav16k(path: String): FloatArray?
}
