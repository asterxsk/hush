package com.asterxsk.hush.nativebridge

object HushCleanupNative {
    @Volatile var isLoaded: Boolean = false; private set
    @Volatile var loadError: String? = null; private set

    init {
        try {
            System.loadLibrary("hush_cleanup_jni")
            isLoaded = true
        } catch (t: Throwable) {
            loadError = t.message ?: t::class.java.simpleName
            isLoaded = false
        }
    }

    external fun loadModel(modelPath: String, threads: Int): String
    external fun clean(modelPath: String, prompt: String, maxTokens: Int, threads: Int): String
    external fun unloadModel(): Boolean
    external fun cancel(): Boolean
}
