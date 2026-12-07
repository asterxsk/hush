package com.asterxsk.hush.nativebridge

fun interface DownloadProgressListener { fun onProgress(receivedBytes: Long, totalBytes: Long, bytesPerSec: Long, stage: String) }
object HushNative {
    @Volatile var isLoaded: Boolean = false; private set
    @Volatile var loadError: String? = null; private set
    init { try { System.loadLibrary("hush_android"); isLoaded = true } catch (t: Throwable) { loadError = t.message ?: t::class.java.simpleName; isLoaded = false } }
    external fun initRuntime(appDataDir: String, vadModelPath: String?): String
    external fun getRecommendedModelInfo(): String
    external fun scanModels(modelsDir: String): String
    external fun loadModel(modelPath: String, computeDevice: String): String
    external fun unloadModel(): Boolean
    external fun getModelState(): String
    external fun transcribePcm(pcm16k: FloatArray, durationMs: Long, settingsJson: String, modelPath: String): String
    external fun cancelTranscription(): Boolean
    external fun downloadRecommendedModel(modelsDir: String, listener: DownloadProgressListener?): String
    external fun cancelDownload(): Boolean
    external fun cleanTranscript(rawText: String, settingsJson: String): String
    external fun writeWav16k(path: String, pcm16k: FloatArray): Boolean
    external fun readWav16k(path: String): FloatArray?
}
