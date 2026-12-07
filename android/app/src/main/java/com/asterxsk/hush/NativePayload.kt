package com.asterxsk.hush

import org.json.JSONObject

/** Treat JNI responses as fallible input rather than trusting their shape. */
object NativePayload {
    fun parse(raw: String): JSONObject {
        val result=runCatching { JSONObject(raw) }.getOrElse {
            throw IllegalStateException("Invalid native response: ${raw.take(160)}",it)
        }
        val error=result.opt("error")
        if(error!=null && error!=JSONObject.NULL && error.toString().isNotBlank()) {
            throw IllegalStateException(error.toString())
        }
        if((result.has("ok") && !result.optBoolean("ok",true)) || result.optString("status")=="error") {
            throw IllegalStateException(result.optString("message","Native operation failed"))
        }
        return result
    }
}
