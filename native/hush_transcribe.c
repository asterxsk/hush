#include "hush_native.h"
#include "transcribe.h"
#include "transcribe/vad.h"

#include <stdlib.h>
#include <string.h>
#include <stdio.h>

#ifdef _WIN32
#include <windows.h>
typedef CRITICAL_SECTION hush_mutex_t;
static void hush_mutex_init(hush_mutex_t* m)   { InitializeCriticalSection(m); }
static void hush_mutex_lock(hush_mutex_t* m)   { EnterCriticalSection(m); }
static void hush_mutex_unlock(hush_mutex_t* m) { LeaveCriticalSection(m); }
static uint64_t hush_stt_now_ms(void)          { return (uint64_t)GetTickCount64(); }
static void     hush_stt_sleep_ms(uint32_t ms) { Sleep((DWORD)ms); }
static volatile LONG g_stt_inited = 0;
static volatile LONG g_stt_state  = HUSH_STT_IDLE;
static volatile LONG g_stt_abort  = 0;
static volatile LONG g_live_active = 0;
static volatile LONG g_live_finish_req = 0;
static volatile LONG g_live_cancel_req = 0;
static volatile LONG g_live_preview_running = 0;
static int32_t hush_atomic_cas_init(void)       { return InterlockedCompareExchange(&g_stt_inited, 1, 0) == 0; }
static int32_t hush_atomic_load_init(void)      { return (int32_t)InterlockedCompareExchange(&g_stt_inited, 0, 0); }
static void    hush_atomic_set_state(int32_t v) { InterlockedExchange(&g_stt_state, v); }
static int32_t hush_atomic_get_state(void)      { return (int32_t)InterlockedCompareExchange(&g_stt_state, 0, 0); }
static void    hush_atomic_set_abort(int32_t v) { InterlockedExchange(&g_stt_abort, v); }
static int32_t hush_atomic_get_abort(void)      { return (int32_t)InterlockedCompareExchange(&g_stt_abort, 0, 0); }
static void    hush_atomic_set_live_active(int32_t v) { InterlockedExchange(&g_live_active, v); }
static int32_t hush_atomic_get_live_active(void)      { return (int32_t)InterlockedCompareExchange(&g_live_active, 0, 0); }
static void    hush_atomic_set_live_finish(int32_t v) { InterlockedExchange(&g_live_finish_req, v); }
static int32_t hush_atomic_get_live_finish(void)      { return (int32_t)InterlockedCompareExchange(&g_live_finish_req, 0, 0); }
static void    hush_atomic_set_live_cancel(int32_t v) { InterlockedExchange(&g_live_cancel_req, v); }
static int32_t hush_atomic_get_live_cancel(void)      { return (int32_t)InterlockedCompareExchange(&g_live_cancel_req, 0, 0); }
static void    hush_atomic_set_live_preview(int32_t v) { InterlockedExchange(&g_live_preview_running, v); }
static int32_t hush_atomic_get_live_preview(void)      { return (int32_t)InterlockedCompareExchange(&g_live_preview_running, 0, 0); }
typedef HANDLE hush_thread_t;
typedef DWORD  hush_thread_ret_t;
#define HUSH_THREAD_CALL WINAPI
#define HUSH_THREAD_NONE NULL
static int hush_thread_valid(hush_thread_t t)   { return t != NULL; }
static hush_thread_t hush_thread_start(hush_thread_ret_t (HUSH_THREAD_CALL *fn)(void*), void* arg) {
    return CreateThread(NULL, 0, fn, arg, 0, NULL);
}
static void hush_thread_join(hush_thread_t* t) {
    if (*t) {
        WaitForSingleObject(*t, 5000);
        CloseHandle(*t);
        *t = NULL;
    }
}
#else
#include <pthread.h>
#include <time.h>
#include <unistd.h>
typedef pthread_mutex_t hush_mutex_t;
static void hush_mutex_init(hush_mutex_t* m)   { pthread_mutex_init(m, NULL); }
static void hush_mutex_lock(hush_mutex_t* m)   { pthread_mutex_lock(m); }
static void hush_mutex_unlock(hush_mutex_t* m) { pthread_mutex_unlock(m); }
static uint64_t hush_stt_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000ULL + (uint64_t)(ts.tv_nsec / 1000000L);
}
static void hush_stt_sleep_ms(uint32_t ms) { usleep((useconds_t)ms * 1000U); }
static int32_t g_stt_inited = 0;
static int32_t g_stt_state  = HUSH_STT_IDLE;
static int32_t g_stt_abort  = 0;
static int32_t g_live_active = 0;
static int32_t g_live_finish_req = 0;
static int32_t g_live_cancel_req = 0;
static int32_t g_live_preview_running = 0;
static int32_t hush_atomic_cas_init(void) {
    int32_t expected = 0;
    return __atomic_compare_exchange_n(&g_stt_inited, &expected, 1, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST) ? 1 : 0;
}
static int32_t hush_atomic_load_init(void)      { return __atomic_load_n(&g_stt_inited, __ATOMIC_SEQ_CST); }
static void    hush_atomic_set_state(int32_t v) { __atomic_store_n(&g_stt_state, v, __ATOMIC_SEQ_CST); }
static int32_t hush_atomic_get_state(void)      { return __atomic_load_n(&g_stt_state, __ATOMIC_SEQ_CST); }
static void    hush_atomic_set_abort(int32_t v) { __atomic_store_n(&g_stt_abort, v, __ATOMIC_SEQ_CST); }
static int32_t hush_atomic_get_abort(void)      { return __atomic_load_n(&g_stt_abort, __ATOMIC_SEQ_CST); }
static void    hush_atomic_set_live_active(int32_t v) { __atomic_store_n(&g_live_active, v, __ATOMIC_SEQ_CST); }
static int32_t hush_atomic_get_live_active(void)      { return __atomic_load_n(&g_live_active, __ATOMIC_SEQ_CST); }
static void    hush_atomic_set_live_finish(int32_t v) { __atomic_store_n(&g_live_finish_req, v, __ATOMIC_SEQ_CST); }
static int32_t hush_atomic_get_live_finish(void)      { return __atomic_load_n(&g_live_finish_req, __ATOMIC_SEQ_CST); }
static void    hush_atomic_set_live_cancel(int32_t v) { __atomic_store_n(&g_live_cancel_req, v, __ATOMIC_SEQ_CST); }
static int32_t hush_atomic_get_live_cancel(void)      { return __atomic_load_n(&g_live_cancel_req, __ATOMIC_SEQ_CST); }
static void    hush_atomic_set_live_preview(int32_t v) { __atomic_store_n(&g_live_preview_running, v, __ATOMIC_SEQ_CST); }
static int32_t hush_atomic_get_live_preview(void)      { return __atomic_load_n(&g_live_preview_running, __ATOMIC_SEQ_CST); }
typedef struct { pthread_t tid; int active; } hush_thread_t;
typedef void* hush_thread_ret_t;
#define HUSH_THREAD_CALL
#define HUSH_THREAD_NONE { 0, 0 }
static int hush_thread_valid(hush_thread_t t)   { return t.active != 0; }
static hush_thread_t hush_thread_start(hush_thread_ret_t (*fn)(void*), void* arg) {
    hush_thread_t t = { 0, 0 };
    if (pthread_create(&t.tid, NULL, fn, arg) == 0) t.active = 1;
    return t;
}
static void hush_thread_join(hush_thread_t* t) {
    if (t->active) {
        pthread_join(t->tid, NULL);
        t->active = 0;
    }
}
#endif

static hush_mutex_t g_stt_cs;
static hush_mutex_t g_live_cs;

static struct transcribe_model*   g_model = NULL;
static struct transcribe_session* g_session = NULL;
static struct transcribe_model*   g_vad_model = NULL;
static char g_loaded_path[512];
static char g_backend_label[64];
static char g_arch_label[64];
static int32_t g_is_gpu = 0;
static int32_t g_supports_streaming = 0;
static int32_t g_live_is_native_stream = 0;
static char    g_live_text[16384];

static char     g_res_text[65536];
static char     g_res_raw[65536];
static char     g_res_lang[32];
static char     g_res_err[512];
static uint64_t g_res_latency_ms = 0;

static hush_thread_t g_worker = HUSH_THREAD_NONE;
static hush_thread_t g_live_worker = HUSH_THREAD_NONE;

static bool stt_abort_cb(void* ud) {
    (void)ud;
    if (hush_atomic_get_abort() != 0) return true;
    if (hush_atomic_get_live_preview() != 0) {
        if (hush_atomic_get_live_cancel() != 0 || hush_atomic_get_live_finish() != 0) return true;
    }
    if (hush_atomic_get_live_active() != 0 && hush_atomic_get_live_cancel() != 0) return true;
    return false;
}

static void silent_log_cb(transcribe_log_level level, const char* msg, void* ud) {
    (void)level; (void)msg; (void)ud;
}

int32_t hush_stt_init(const char* vad_model_path) {
    if (hush_atomic_cas_init()) {
        hush_mutex_init(&g_stt_cs);
        hush_mutex_init(&g_live_cs);
        g_live_text[0] = '\0';
        transcribe_log_set(silent_log_cb, NULL);
        transcribe_init_backends_default();
    }
    if (vad_model_path && vad_model_path[0] && !g_vad_model) {
        struct transcribe_model_load_params lp;
        transcribe_model_load_params_init(&lp);
        lp.backend = TRANSCRIBE_BACKEND_CPU;
        struct transcribe_model* vm = NULL;
        if (transcribe_model_load_file(vad_model_path, &lp, &vm) == TRANSCRIBE_OK && vm) {
            if (transcribe_model_roles(vm) & TRANSCRIBE_ROLE_VAD) {
                g_vad_model = vm;
            } else {
                transcribe_model_free(vm);
            }
        }
    }
    return 1;
}

void hush_stt_shutdown(void) {
    hush_atomic_set_live_cancel(1);
    hush_atomic_set_abort(1);
    hush_thread_join(&g_live_worker);
    hush_thread_join(&g_worker);
    hush_atomic_set_live_active(0);
    hush_atomic_set_live_preview(0);
    if (hush_atomic_load_init()) {
        hush_mutex_lock(&g_live_cs);
        g_live_text[0] = '\0';
        hush_mutex_unlock(&g_live_cs);
        hush_mutex_lock(&g_stt_cs);
        if (g_session) { transcribe_session_free(g_session); g_session = NULL; }
        if (g_model)   { transcribe_model_free(g_model);     g_model = NULL; }
        if (g_vad_model) { transcribe_model_free(g_vad_model); g_vad_model = NULL; }
        g_loaded_path[0] = '\0';
        g_supports_streaming = 0;
        hush_mutex_unlock(&g_stt_cs);
    }
    hush_atomic_set_state(HUSH_STT_IDLE);
}

static void join_prev_worker(void) {
    hush_thread_join(&g_worker);
}

typedef struct {
    char    model_path[512];
    int32_t backend_mode;
} LoadJob;

static transcribe_status load_model_internal(const char* path, int32_t backend_mode,
                                             struct transcribe_model** out_m,
                                             struct transcribe_session** out_s) {
    struct transcribe_model_load_params lp;
    transcribe_model_load_params_init(&lp);
    if (backend_mode == 2)      lp.backend = TRANSCRIBE_BACKEND_CPU;
#ifdef __APPLE__
    else if (backend_mode == 1) lp.backend = TRANSCRIBE_BACKEND_METAL;
#else
    else if (backend_mode == 1) lp.backend = TRANSCRIBE_BACKEND_VULKAN;
#endif
    else                        lp.backend = TRANSCRIBE_BACKEND_AUTO;

    struct transcribe_model* m = NULL;
    transcribe_status st = transcribe_model_load_file(path, &lp, &m);
    if (st != TRANSCRIBE_OK && backend_mode != 2) {
        /* Clean fallback to CPU if GPU fails on this system */
        lp.backend = TRANSCRIBE_BACKEND_CPU;
        st = transcribe_model_load_file(path, &lp, &m);
    }
    if (st != TRANSCRIBE_OK || !m) return st != TRANSCRIBE_OK ? st : TRANSCRIBE_ERR_BACKEND;

    if ((transcribe_model_roles(m) & TRANSCRIBE_ROLE_ASR) == 0) {
        transcribe_model_free(m);
        return TRANSCRIBE_ERR_UNSUPPORTED_ROLE;
    }

    struct transcribe_session_params sp;
    transcribe_session_params_init(&sp);
    struct transcribe_session* s = NULL;
    st = transcribe_session_init(m, &sp, &s);
    if (st != TRANSCRIBE_OK || !s) {
        transcribe_model_free(m);
        return st != TRANSCRIBE_OK ? st : TRANSCRIBE_ERR_BACKEND;
    }
    transcribe_set_abort_callback(s, stt_abort_cb, NULL);
    *out_m = m;
    *out_s = s;
    return TRANSCRIBE_OK;
}

static hush_thread_ret_t HUSH_THREAD_CALL load_worker_main(void* param) {
    LoadJob* job = (LoadJob*)param;
    struct transcribe_model* m = NULL;
    struct transcribe_session* s = NULL;
    transcribe_status st = load_model_internal(job->model_path, job->backend_mode, &m, &s);

    hush_mutex_lock(&g_stt_cs);
    if (st == TRANSCRIBE_OK && m && s) {
        if (g_session) transcribe_session_free(g_session);
        if (g_model)   transcribe_model_free(g_model);
        g_model = m;
        g_session = s;
        snprintf(g_loaded_path, sizeof(g_loaded_path), "%s", job->model_path);
        const char* bk = transcribe_model_backend(m);
        const char* ar = transcribe_model_arch_string(m);
        snprintf(g_backend_label, sizeof(g_backend_label), "%s", bk && bk[0] ? bk : "cpu");
        snprintf(g_arch_label, sizeof(g_arch_label), "%s", ar && ar[0] ? ar : "asr");
        g_is_gpu = (bk && (strcmp(bk, "vulkan") == 0 || strcmp(bk, "cuda") == 0 || strcmp(bk, "metal") == 0)) ? 1 : 0;
        struct transcribe_capabilities caps;
        transcribe_capabilities_init(&caps);
        g_supports_streaming = (transcribe_model_get_capabilities(m, &caps) == TRANSCRIBE_OK && caps.supports_streaming) ? 1 : 0;
        g_res_err[0] = '\0';
        hush_atomic_set_state(HUSH_STT_READY);
    } else {
        snprintf(g_res_err, sizeof(g_res_err), "Failed to load model: %s", transcribe_status_string((int)st));
        hush_atomic_set_state(HUSH_STT_ERROR);
    }
    hush_mutex_unlock(&g_stt_cs);
    free(job);
    return 0;
}

int32_t hush_stt_load_model_async(const char* model_path, int32_t backend_mode) {
    if (!model_path || !model_path[0]) return 0;
    hush_stt_init(NULL);
    join_prev_worker();

    LoadJob* job = (LoadJob*)calloc(1, sizeof(LoadJob));
    if (!job) return 0;
    snprintf(job->model_path, sizeof(job->model_path), "%s", model_path);
    job->backend_mode = backend_mode;

    hush_atomic_set_state(HUSH_STT_LOADING);
    g_worker = hush_thread_start(load_worker_main, job);
    return hush_thread_valid(g_worker) ? 1 : 0;
}

void hush_stt_unload_model(void) {
    if (!hush_atomic_load_init()) return;
    hush_atomic_set_live_cancel(1);
    hush_atomic_set_abort(1);
    hush_thread_join(&g_live_worker);
    join_prev_worker();
    hush_atomic_set_live_active(0);
    hush_atomic_set_live_preview(0);
    hush_mutex_lock(&g_live_cs);
    g_live_text[0] = '\0';
    hush_mutex_unlock(&g_live_cs);
    hush_mutex_lock(&g_stt_cs);
    if (g_session) { transcribe_session_free(g_session); g_session = NULL; }
    if (g_model)   { transcribe_model_free(g_model);     g_model = NULL; }
    g_loaded_path[0] = '\0';
    g_backend_label[0] = '\0';
    g_arch_label[0] = '\0';
    g_is_gpu = 0;
    g_supports_streaming = 0;
    hush_mutex_unlock(&g_stt_cs);
    hush_atomic_set_state(HUSH_STT_IDLE);
}

typedef struct {
    char    language[32];
    char    vocab_lines[4096];
    int32_t vad_enabled;
    int32_t style;
    int32_t threads;
    float*  pcm;
    int32_t n_samples;
} TranscribeJob;

/* Optional Silero VAD speech compaction to skip long silence cleanly */
static float* apply_vad_trim(const float* pcm, int32_t n, int32_t* out_n) {
    if (!g_vad_model || n < 16000) return NULL;
    struct transcribe_vad_params vp;
    transcribe_vad_params_init(&vp);
    struct transcribe_vad_session* vs = NULL;
    if (transcribe_vad_session_init(g_vad_model, NULL, &vs) != TRANSCRIBE_OK || !vs) {
        return NULL;
    }
    transcribe_status st = transcribe_vad_run(vs, pcm, n, &vp);
    if (st != TRANSCRIBE_OK) {
        transcribe_vad_session_free(vs);
        return NULL;
    }
    struct transcribe_vad_result vr;
    transcribe_vad_result_init(&vr);
    if (transcribe_vad_get_result(vs, &vr) != TRANSCRIBE_OK) {
        transcribe_vad_session_free(vs);
        return NULL;
    }
    int n_segs = vr.n_segments;
    if (n_segs <= 0) {
        transcribe_vad_session_free(vs);
        /* Silence only — return empty marker */
        *out_n = 0;
        return (float*)calloc(1, sizeof(float));
    }
    struct transcribe_vad_segment* segs = (struct transcribe_vad_segment*)calloc((size_t)n_segs, sizeof(*segs));
    if (!segs) {
        transcribe_vad_session_free(vs);
        return NULL;
    }
    int32_t total = 0;
    for (int i = 0; i < n_segs; i++) {
        transcribe_vad_segment_init(&segs[i]);
        if (transcribe_vad_get_segment(vs, i, &segs[i]) == TRANSCRIBE_OK) {
            int64_t s0 = segs[i].start_sample - 1600;
            int64_t s1 = segs[i].end_sample + 1600;
            if (s0 < 0) s0 = 0;
            if (s1 > (int64_t)n) s1 = (int64_t)n;
            if (s1 > s0) total += (int32_t)(s1 - s0);
        }
    }
    float* out = NULL;
    if (total > 0 && total < n) {
        out = (float*)malloc((size_t)total * sizeof(float));
        if (out) {
            int32_t pos = 0;
            for (int i = 0; i < n_segs; i++) {
                int64_t s0 = segs[i].start_sample - 1600;
                int64_t s1 = segs[i].end_sample + 1600;
                if (s0 < 0) s0 = 0;
                if (s1 > (int64_t)n) s1 = (int64_t)n;
                if (s1 > s0 && pos + (int32_t)(s1 - s0) <= total) {
                    memcpy(out + pos, pcm + s0, (size_t)(s1 - s0) * sizeof(float));
                    pos += (int32_t)(s1 - s0);
                }
            }
            *out_n = pos;
        }
    }
    free(segs);
    transcribe_vad_session_free(vs);
    return out;
}

static hush_thread_ret_t HUSH_THREAD_CALL transcribe_worker_main(void* param) {
    TranscribeJob* job = (TranscribeJob*)param;
    uint64_t t0 = hush_stt_now_ms();

    hush_mutex_lock(&g_stt_cs);
    if (!g_session || !g_model) {
        snprintf(g_res_err, sizeof(g_res_err), "No speech model is loaded.");
        hush_atomic_set_state(HUSH_STT_ERROR);
        hush_mutex_unlock(&g_stt_cs);
        free(job->pcm);
        free(job);
        return 0;
    }

    const float* audio = job->pcm;
    int32_t n_audio = job->n_samples;
    float* vad_buf = NULL;
    if (job->vad_enabled && g_vad_model && n_audio >= 16000) {
        int32_t vad_n = 0;
        vad_buf = apply_vad_trim(audio, n_audio, &vad_n);
        if (vad_buf) {
            audio = vad_buf;
            n_audio = vad_n;
        }
    }

    if (n_audio < 320) { /* < 20 ms */
        g_res_text[0] = '\0';
        g_res_raw[0] = '\0';
        g_res_lang[0] = '\0';
        g_res_err[0] = '\0';
        g_res_latency_ms = hush_stt_now_ms() - t0;
        hush_atomic_set_state(HUSH_STT_DONE);
        hush_mutex_unlock(&g_stt_cs);
        free(vad_buf);
        free(job->pcm);
        free(job);
        return 0;
    }

    struct transcribe_run_params rp;
    transcribe_run_params_init(&rp);
    rp.timestamps = TRANSCRIBE_TIMESTAMPS_NONE;
    if (job->language[0] && strcmp(job->language, "auto") != 0) {
        rp.language = job->language;
    }
    if (transcribe_model_supports(g_model, TRANSCRIBE_FEATURE_TRANSCRIPT_STYLE)) {
        if (job->style == 2)      rp.transcript_style = TRANSCRIBE_TRANSCRIPT_STYLE_CLEAN;
        else if (job->style == 1) rp.transcript_style = TRANSCRIBE_TRANSCRIPT_STYLE_VERBATIM;
    }

    /* Parse newline-separated vocabulary terms for native ASR biasing */
    const char* vocab_ptrs[128];
    int32_t n_vocab = 0;
    if (job->vocab_lines[0] && transcribe_model_supports(g_model, TRANSCRIBE_FEATURE_VOCABULARY)) {
        char* p = job->vocab_lines;
        while (*p && n_vocab < 128) {
            while (*p == '\r' || *p == '\n' || *p == ' ') p++;
            if (!*p) break;
            char* start = p;
            while (*p && *p != '\r' && *p != '\n') p++;
            if (*p) *p++ = '\0';
            if (*start) vocab_ptrs[n_vocab++] = start;
        }
        if (n_vocab > 0) {
            rp.vocabulary = vocab_ptrs;
            rp.n_vocabulary = n_vocab;
        }
    }

    transcribe_status st = transcribe_run(g_session, audio, n_audio, &rp);
    g_res_latency_ms = hush_stt_now_ms() - t0;

    if (st == TRANSCRIBE_OK || st == TRANSCRIBE_ERR_OUTPUT_TRUNCATED || st == TRANSCRIBE_ERR_OUTPUT_REPETITION) {
        const char* ft = transcribe_full_text(g_session);
        const char* rt = transcribe_raw_text(g_session);
        const char* dl = transcribe_detected_language(g_session);
        snprintf(g_res_text, sizeof(g_res_text), "%s", ft ? ft : "");
        snprintf(g_res_raw, sizeof(g_res_raw), "%s", (rt && rt[0]) ? rt : (ft ? ft : ""));
        snprintf(g_res_lang, sizeof(g_res_lang), "%s", dl ? dl : "");
        g_res_err[0] = '\0';
        hush_atomic_set_state(HUSH_STT_DONE);
    } else if (st == TRANSCRIBE_ERR_ABORTED) {
        g_res_text[0] = '\0';
        g_res_raw[0] = '\0';
        snprintf(g_res_err, sizeof(g_res_err), "Cancelled");
        hush_atomic_set_state(HUSH_STT_READY);
    } else {
        snprintf(g_res_err, sizeof(g_res_err), "Transcription failed: %s", transcribe_status_string((int)st));
        hush_atomic_set_state(HUSH_STT_ERROR);
    }

    hush_mutex_unlock(&g_stt_cs);
    free(vad_buf);
    free(job->pcm);
    free(job);
    return 0;
}

int32_t hush_stt_start_transcribe(const char* language, const char* vocab_lines, int32_t vad_enabled, int32_t style, int32_t threads) {
    hush_stt_init(NULL);
    hush_stt_live_cancel();
    join_prev_worker();
    hush_atomic_set_abort(0);

    int32_t n_samples = 0;
    const float* borrowed = hush_audio_borrow_pcm(&n_samples);
    float* copy = NULL;
    if (borrowed && n_samples > 0) {
        copy = (float*)malloc((size_t)n_samples * sizeof(float));
        if (copy) memcpy(copy, borrowed, (size_t)n_samples * sizeof(float));
    }
    hush_audio_unlock_pcm();

    if (!copy || n_samples <= 0) {
        free(copy);
        hush_mutex_lock(&g_stt_cs);
        g_res_text[0] = '\0';
        g_res_raw[0] = '\0';
        g_res_err[0] = '\0';
        g_res_latency_ms = 0;
        hush_atomic_set_state(HUSH_STT_DONE);
        hush_mutex_unlock(&g_stt_cs);
        return 1;
    }

    TranscribeJob* job = (TranscribeJob*)calloc(1, sizeof(TranscribeJob));
    if (!job) { free(copy); return 0; }
    if (language && language[0]) snprintf(job->language, sizeof(job->language), "%s", language);
    if (vocab_lines && vocab_lines[0]) snprintf(job->vocab_lines, sizeof(job->vocab_lines), "%s", vocab_lines);
    job->vad_enabled = vad_enabled;
    job->style = style;
    job->threads = threads;
    job->pcm = copy;
    job->n_samples = n_samples;

    hush_atomic_set_state(HUSH_STT_TRANSCRIBING);
    g_worker = hush_thread_start(transcribe_worker_main, job);
    return hush_thread_valid(g_worker) ? 1 : 0;
}

void hush_stt_cancel(void) {
    hush_atomic_set_live_cancel(1);
    hush_atomic_set_abort(1);
}

/* ---- Live Streaming & Real-Time Preview Engine ---- */

typedef struct {
    char    language[32];
    char    vocab_lines[4096];
    int32_t style;
    int32_t allow_offline_preview;
} LiveJob;

static void set_live_text_locked(const char* text) {
    hush_mutex_lock(&g_live_cs);
    if (text && text[0]) {
        snprintf(g_live_text, sizeof(g_live_text), "%s", text);
    } else {
        g_live_text[0] = '\0';
    }
    hush_mutex_unlock(&g_live_cs);
}

static hush_thread_ret_t HUSH_THREAD_CALL live_worker_main(void* param) {
    LiveJob* job = (LiveJob*)param;
    hush_mutex_lock(&g_stt_cs);
    if (!g_session || !g_model) {
        hush_mutex_unlock(&g_stt_cs);
        hush_atomic_set_live_active(0);
        free(job);
        return 0;
    }

    struct transcribe_run_params rp;
    transcribe_run_params_init(&rp);
    rp.timestamps = TRANSCRIBE_TIMESTAMPS_NONE;
    if (job->language[0] && strcmp(job->language, "auto") != 0) {
        rp.language = job->language;
    }
    if (transcribe_model_supports(g_model, TRANSCRIBE_FEATURE_TRANSCRIPT_STYLE)) {
        if (job->style == 2)      rp.transcript_style = TRANSCRIBE_TRANSCRIPT_STYLE_CLEAN;
        else if (job->style == 1) rp.transcript_style = TRANSCRIBE_TRANSCRIPT_STYLE_VERBATIM;
    }

    const char* vocab_ptrs[128];
    int32_t n_vocab = 0;
    if (job->vocab_lines[0] && transcribe_model_supports(g_model, TRANSCRIBE_FEATURE_VOCABULARY)) {
        char* p = job->vocab_lines;
        while (*p && n_vocab < 128) {
            while (*p == '\r' || *p == '\n' || *p == ' ') p++;
            if (!*p) break;
            char* start = p;
            while (*p && *p != '\r' && *p != '\n') p++;
            if (*p) *p++ = '\0';
            if (*start) vocab_ptrs[n_vocab++] = start;
        }
        if (n_vocab > 0) {
            rp.vocabulary = vocab_ptrs;
            rp.n_vocabulary = n_vocab;
        }
    }

    if (g_supports_streaming) {
        struct transcribe_stream_params sp;
        transcribe_stream_params_init(&sp);
        sp.commit_policy = TRANSCRIBE_STREAM_COMMIT_AUTO;

        if (transcribe_stream_begin(g_session, &rp, &sp) == TRANSCRIBE_OK) {
            g_live_is_native_stream = 1;
            float chunk[8000];
            int32_t fed = 0;
            int stream_ok = 1;

            while (!hush_atomic_get_live_cancel() && !hush_atomic_get_abort()) {
                int finishing = hush_atomic_get_live_finish() != 0;
                int32_t avail_total = hush_audio_get_sample_count();
                int32_t pending = avail_total > fed ? (avail_total - fed) : 0;

                if (pending >= 2400 || (finishing && pending > 0)) {
                    int32_t want = pending < 8000 ? pending : 8000;
                    int32_t got = hush_audio_copy_pcm_range(fed, chunk, want);
                    if (got > 0) {
                        struct transcribe_stream_update upd;
                        transcribe_stream_update_init(&upd);
                        transcribe_status fst = transcribe_stream_feed(g_session, chunk, got, &upd);
                        if (fst != TRANSCRIBE_OK) {
                            stream_ok = 0;
                            break;
                        }
                        fed += got;
                        if (upd.result_changed) {
                            struct transcribe_stream_text stxt;
                            transcribe_stream_text_init(&stxt);
                            if (transcribe_stream_get_text(g_session, &stxt) == TRANSCRIBE_OK) {
                                if (stxt.full_text && stxt.full_text[0]) {
                                    set_live_text_locked(stxt.full_text);
                                } else if (stxt.committed_text && stxt.committed_text[0]) {
                                    set_live_text_locked(stxt.committed_text);
                                }
                            }
                        }
                        continue;
                    }
                }
                if (finishing) break;
                hush_stt_sleep_ms(35);
            }

            if (hush_atomic_get_live_cancel() || hush_atomic_get_abort() || !stream_ok) {
                transcribe_stream_reset(g_session);
                set_live_text_locked("");
            } else if (hush_atomic_get_live_finish()) {
                uint64_t t_fin = hush_stt_now_ms();
                struct transcribe_stream_update upd;
                transcribe_stream_update_init(&upd);
                transcribe_status st = transcribe_stream_finalize(g_session, &upd);
                g_res_latency_ms = hush_stt_now_ms() - t_fin;
                set_live_text_locked("");
                if (st == TRANSCRIBE_OK) {
                    const char* ft = transcribe_full_text(g_session);
                    const char* rt = transcribe_raw_text(g_session);
                    const char* dl = transcribe_detected_language(g_session);
                    snprintf(g_res_text, sizeof(g_res_text), "%s", ft ? ft : "");
                    snprintf(g_res_raw, sizeof(g_res_raw), "%s", (rt && rt[0]) ? rt : (ft ? ft : ""));
                    snprintf(g_res_lang, sizeof(g_res_lang), "%s", dl ? dl : "");
                    g_res_err[0] = '\0';
                    hush_atomic_set_state(HUSH_STT_DONE);
                } else {
                    snprintf(g_res_err, sizeof(g_res_err), "Streaming finalize failed: %s", transcribe_status_string((int)st));
                    hush_atomic_set_state(HUSH_STT_ERROR);
                }
            }
            g_live_is_native_stream = 0;
        }
    } else if (g_is_gpu && job->allow_offline_preview) {
        /* GPU non-streaming model (e.g. Cohere Nano on Vulkan/Metal): periodic abortable live preview for longer speech */
        int32_t last_n = 0;
        uint64_t last_ms = 0;
        float* buf = NULL;
        int32_t buf_cap = 0;

        while (!hush_atomic_get_live_cancel() && !hush_atomic_get_live_finish() && !hush_atomic_get_abort()) {
            int32_t cur_n = hush_audio_get_sample_count();
            uint64_t now = hush_stt_now_ms();
            /* Trigger once >= 1.6s captured, refreshing every ~1.1s of new audio (up to 30s window) */
            if (cur_n >= 25600 && (cur_n - last_n) >= 16000 && (now - last_ms) >= 1050) {
                int32_t take = cur_n;
                int32_t off = 0;
                if (take > 16000 * 30) {
                    off = cur_n - 16000 * 30;
                    take = 16000 * 30;
                }
                if (take > buf_cap) {
                    float* nb = (float*)realloc(buf, (size_t)take * sizeof(float));
                    if (nb) { buf = nb; buf_cap = take; }
                }
                if (buf && take <= buf_cap) {
                    int32_t got = hush_audio_copy_pcm_range(off, buf, take);
                    if (got >= 16000) {
                        hush_atomic_set_live_preview(1);
                        transcribe_status st = transcribe_run(g_session, buf, got, &rp);
                        hush_atomic_set_live_preview(0);
                        if (st == TRANSCRIBE_OK && !hush_atomic_get_live_cancel() && !hush_atomic_get_live_finish()) {
                            const char* ft = transcribe_full_text(g_session);
                            if (ft && ft[0]) {
                                set_live_text_locked(ft);
                            }
                            last_n = cur_n;
                            last_ms = hush_stt_now_ms();
                        }
                    }
                }
            }
            hush_stt_sleep_ms(55);
        }
        free(buf);
        set_live_text_locked("");
    }

    hush_mutex_unlock(&g_stt_cs);
    hush_atomic_set_live_active(0);
    free(job);
    return 0;
}

int32_t hush_stt_supports_streaming(void) {
    return g_supports_streaming;
}

int32_t hush_stt_live_start(const char* language, const char* vocab_lines, int32_t style, int32_t allow_offline_preview) {
    hush_stt_init(NULL);
    if (hush_atomic_get_state() != HUSH_STT_READY) return 0;
    if (!g_supports_streaming && !(g_is_gpu && allow_offline_preview)) return 0;

    hush_stt_live_cancel();
    hush_atomic_set_abort(0);
    hush_atomic_set_live_cancel(0);
    hush_atomic_set_live_finish(0);
    hush_atomic_set_live_preview(0);
    set_live_text_locked("");

    LiveJob* job = (LiveJob*)calloc(1, sizeof(LiveJob));
    if (!job) return 0;
    if (language && language[0]) snprintf(job->language, sizeof(job->language), "%s", language);
    if (vocab_lines && vocab_lines[0]) snprintf(job->vocab_lines, sizeof(job->vocab_lines), "%s", vocab_lines);
    job->style = style;
    job->allow_offline_preview = allow_offline_preview;

    hush_atomic_set_live_active(1);
    g_live_worker = hush_thread_start(live_worker_main, job);
    if (!hush_thread_valid(g_live_worker)) {
        hush_atomic_set_live_active(0);
        free(job);
        return 0;
    }
    return 1;
}

int32_t hush_stt_live_poll_text(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    if (!hush_atomic_load_init()) { out_buf[0] = '\0'; return 0; }
    hush_mutex_lock(&g_live_cs);
    size_t n = strlen(g_live_text);
    if (n >= out_cap) n = out_cap - 1;
    memcpy(out_buf, g_live_text, n);
    out_buf[n] = '\0';
    hush_mutex_unlock(&g_live_cs);
    return (int32_t)n;
}

int32_t hush_stt_live_finish(void) {
    if (!hush_atomic_load_init()) return 0;
    if (!hush_atomic_get_live_active()) {
        hush_thread_join(&g_live_worker);
        set_live_text_locked("");
        return 0;
    }
    if (g_supports_streaming && g_live_is_native_stream) {
        hush_atomic_set_state(HUSH_STT_TRANSCRIBING);
        hush_atomic_set_live_finish(1);
        return 1; /* live_worker_main will finalize stream and transition to HUSH_STT_DONE */
    }
    /* Offline preview mode: abort preview promptly and let caller run authoritative hush_stt_start_transcribe */
    hush_atomic_set_live_finish(1);
    hush_thread_join(&g_live_worker);
    hush_atomic_set_live_active(0);
    hush_atomic_set_live_preview(0);
    set_live_text_locked("");
    return 0;
}

void hush_stt_live_cancel(void) {
    if (!hush_atomic_load_init()) return;
    hush_atomic_set_live_cancel(1);
    hush_thread_join(&g_live_worker);
    hush_atomic_set_live_active(0);
    hush_atomic_set_live_preview(0);
    set_live_text_locked("");
}

int32_t hush_stt_poll_state(void) {
    return hush_atomic_get_state();
}

int32_t hush_stt_get_backend(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    if (!hush_atomic_load_init()) { out_buf[0] = '\0'; return 0; }
    hush_mutex_lock(&g_stt_cs);
    size_t n = strlen(g_backend_label);
    if (n >= out_cap) n = out_cap - 1;
    memcpy(out_buf, g_backend_label, n);
    out_buf[n] = '\0';
    hush_mutex_unlock(&g_stt_cs);
    return (int32_t)n;
}

int32_t hush_stt_get_arch(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    if (!hush_atomic_load_init()) { out_buf[0] = '\0'; return 0; }
    hush_mutex_lock(&g_stt_cs);
    size_t n = strlen(g_arch_label);
    if (n >= out_cap) n = out_cap - 1;
    memcpy(out_buf, g_arch_label, n);
    out_buf[n] = '\0';
    hush_mutex_unlock(&g_stt_cs);
    return (int32_t)n;
}

int32_t hush_stt_is_gpu(void) {
    return g_is_gpu;
}

int32_t hush_stt_get_result(char* out_text, uint64_t text_cap, char* out_raw, uint64_t raw_cap,
                            char* out_lang, uint64_t lang_cap, char* out_err, uint64_t err_cap,
                            uint64_t* out_latency_ms) {
    if (!hush_atomic_load_init()) return 0;
    hush_mutex_lock(&g_stt_cs);
    if (out_text && text_cap > 0) snprintf(out_text, text_cap, "%s", g_res_text);
    if (out_raw  && raw_cap  > 0) snprintf(out_raw,  raw_cap,  "%s", g_res_raw);
    if (out_lang && lang_cap > 0) snprintf(out_lang, lang_cap, "%s", g_res_lang);
    if (out_err  && err_cap  > 0) snprintf(out_err,  err_cap,  "%s", g_res_err);
    if (out_latency_ms) *out_latency_ms = g_res_latency_ms;
    if (hush_atomic_get_state() == HUSH_STT_DONE) {
        hush_atomic_set_state(g_model ? HUSH_STT_READY : HUSH_STT_IDLE);
    }
    hush_mutex_unlock(&g_stt_cs);
    return 1;
}

int32_t hush_stt_transcribe_wav_sync(const char* model_path, const char* wav_path, int32_t backend_mode,
                                     const char* language, int32_t style,
                                     char* out_text, uint64_t text_cap, char* out_err, uint64_t err_cap,
                                     uint64_t* out_latency_ms) {
    hush_stt_init(NULL);
    uint64_t dur = 0;
    if (!hush_audio_load_wav_for_stt(wav_path, &dur)) {
        if (out_err && err_cap) snprintf(out_err, err_cap, "Could not decode WAV file: %s", wav_path);
        return 0;
    }
    struct transcribe_model* m = NULL;
    struct transcribe_session* s = NULL;
    transcribe_status st = load_model_internal(model_path, backend_mode, &m, &s);
    if (st != TRANSCRIBE_OK) {
        if (out_err && err_cap) snprintf(out_err, err_cap, "Model load failed: %s", transcribe_status_string((int)st));
        return 0;
    }
    int32_t n = 0;
    const float* pcm = hush_audio_borrow_pcm(&n);
    uint64_t t0 = hush_stt_now_ms();
    struct transcribe_run_params rp;
    transcribe_run_params_init(&rp);
    if (language && language[0] && strcmp(language, "auto") != 0) rp.language = language;
    if (transcribe_model_supports(m, TRANSCRIBE_FEATURE_TRANSCRIPT_STYLE)) {
        if (style == 2)      rp.transcript_style = TRANSCRIBE_TRANSCRIPT_STYLE_CLEAN;
        else if (style == 1) rp.transcript_style = TRANSCRIBE_TRANSCRIPT_STYLE_VERBATIM;
    }
    st = transcribe_run(s, pcm, n, &rp);
    hush_audio_unlock_pcm();
    if (out_latency_ms) *out_latency_ms = hush_stt_now_ms() - t0;

    int32_t ok = (st == TRANSCRIBE_OK);
    if (ok) {
        const char* ft = transcribe_full_text(s);
        if (out_text && text_cap) snprintf(out_text, text_cap, "%s", ft ? ft : "");
        if (out_err && err_cap) out_err[0] = '\0';
    } else {
        if (out_err && err_cap) snprintf(out_err, err_cap, "Transcribe failed: %s", transcribe_status_string((int)st));
    }
    transcribe_session_free(s);
    transcribe_model_free(m);
    return ok;
}
