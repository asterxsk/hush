#include "cleanup_core.h"

#include <jni.h>
#include <cstdio>
#include <mutex>
#include <string>
#include <vector>

namespace {

std::mutex g_engine_mutex;
hush_cleanup::CleanupEngine* g_engine = nullptr;

hush_cleanup::CleanupEngine& get_engine() {
    if (!g_engine) {
        g_engine = new hush_cleanup::CleanupEngine();
    }
    return *g_engine;
}

std::string from_jstring(JNIEnv* env, jstring s) {
    if (!s) return {};
    const char* chars = env->GetStringUTFChars(s, nullptr);
    if (!chars) return {};
    std::string out(chars);
    env->ReleaseStringUTFChars(s, chars);
    return out;
}

std::string json_escape(const std::string& in) {
    std::string out;
    out.reserve(in.size() + 16);
    for (unsigned char c : in) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned int>(c));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
        }
    }
    return out;
}

}

extern "C" {

JNIEXPORT jstring JNICALL
Java_com_asterxsk_hush_nativebridge_HushCleanupNative_loadModel(
    JNIEnv* env,
    jclass,
    jstring path,
    jint threads
) {
    std::lock_guard<std::mutex> lock(g_engine_mutex);
    std::string err;
    bool ok = get_engine().load_model(from_jstring(env, path), static_cast<int>(threads), err);
    std::string payload = ok
        ? "{\"ok\":true}"
        : "{\"ok\":false,\"error\":\"" + json_escape(err) + "\"}";
    return env->NewStringUTF(payload.c_str());
}

JNIEXPORT jstring JNICALL
Java_com_asterxsk_hush_nativebridge_HushCleanupNative_clean(
    JNIEnv* env,
    jclass,
    jstring modelPath,
    jstring prompt,
    jint maxTokens,
    jint threads
) {
    std::lock_guard<std::mutex> lock(g_engine_mutex);
    auto& engine = get_engine();
    std::string path_str = from_jstring(env, modelPath);
    if (!path_str.empty()) {
        std::string err;
        if (!engine.load_model(path_str, static_cast<int>(threads), err)) {
            std::string payload = "{\"ok\":false,\"error\":\"" + json_escape(err) + "\"}";
            return env->NewStringUTF(payload.c_str());
        }
    }
    const std::vector<std::string> stops = {"###", "<|im_end|>"};
    auto res = engine.run(
        from_jstring(env, prompt),
        static_cast<int>(maxTokens),
        static_cast<int>(threads),
        stops
    );
    std::string payload;
    if (res.ok) {
        payload = "{\"ok\":true,\"text\":\"" + json_escape(res.text) +
                  "\",\"latency_ms\":" + std::to_string(res.latency_ms) + "}";
    } else {
        payload = "{\"ok\":false,\"cancelled\":" + std::string(res.cancelled ? "true" : "false") +
                  ",\"error\":\"" + json_escape(res.error) + "\"}";
    }
    return env->NewStringUTF(payload.c_str());
}

JNIEXPORT jboolean JNICALL
Java_com_asterxsk_hush_nativebridge_HushCleanupNative_unloadModel(JNIEnv*, jclass) {
    std::lock_guard<std::mutex> lock(g_engine_mutex);
    if (g_engine) {
        g_engine->unload();
    }
    return JNI_TRUE;
}

JNIEXPORT jboolean JNICALL
Java_com_asterxsk_hush_nativebridge_HushCleanupNative_cancel(JNIEnv*, jclass) {
    if (g_engine) {
        g_engine->cancel();
    }
    return JNI_TRUE;
}

}
