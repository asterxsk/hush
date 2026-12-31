#ifndef HUSH_NOISE_POSIX_H
#define HUSH_NOISE_POSIX_H

/* Portable DPDFNet 16 kHz capture-time noise suppression controller for macOS and Linux.
 * Mirrors the Windows hush_noise opcode protocol so src/ui_app.blood works seamlessly
 * across all desktop platforms, returning platform code 2 (in-app capture mode). */

#include "hush_native.h"
#include "hush_dsp_posix.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include <strings.h>
#include <math.h>
#include <time.h>

#define HUSH_NOISE_HOP      160
#define HUSH_NOISE_MAX_MICS 32

typedef void*   (*pfn_hush_filter_open)(const char* dir, int32_t quality);
typedef void    (*pfn_hush_filter_reset)(void* f, int32_t mix);
typedef int32_t (*pfn_hush_filter_hop)(void* f, const float* input, float* out);
typedef void    (*pfn_hush_filter_free)(void* f);
typedef void    (*pfn_hush_filter_shutdown)(void);

typedef struct {
    char    name[256];
    int32_t token;
    int32_t is_default;
    int32_t installed; /* applied / active for dictation */
    int32_t checked;   /* checkbox state in UI */
    int32_t enabled;   /* per-mic switch */
    int32_t mix;       /* 0..100 */
} PosixNoiseMic;

static pthread_mutex_t g_noise_mtx  = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t g_filter_mtx = PTHREAD_MUTEX_INITIALIZER;

static int32_t  g_noise_inited     = 0;
static int32_t  g_noise_preview    = 0;
static int32_t  g_noise_configured = 0;
static int32_t  g_noise_enabled    = 1; /* ON by default */
static int32_t  g_noise_quality    = 0; /* 0 = Light (dpdfnet2), 1 = Quality (dpdfnet8) */
static int32_t  g_noise_serial     = 0;
static PosixNoiseMic g_noise_mics[HUSH_NOISE_MAX_MICS];
static int32_t  g_noise_mic_count  = 0;
static char     g_noise_dir[1024];
static char     g_noise_cfg_path[1024];
static char     g_noise_err[256];

static void*                    g_noise_dl          = NULL;
static pfn_hush_filter_open     g_fn_filter_open    = NULL;
static pfn_hush_filter_reset    g_fn_filter_reset   = NULL;
static pfn_hush_filter_hop      g_fn_filter_hop     = NULL;
static pfn_hush_filter_free     g_fn_filter_free    = NULL;
static pfn_hush_filter_shutdown g_fn_filter_shutdown = NULL;

static void*   g_filter_handle  = NULL;
static int32_t g_filter_quality = -1;

/* Active capture state (protected by g_filter_mtx for filter calls; volatile for UI meters) */
static volatile int32_t g_cap_filtering  = 0;
static volatile int32_t g_cap_active_tok = -1;
static volatile int32_t g_cap_in_db      = -90;
static volatile int32_t g_cap_out_db     = -90;
static volatile int32_t g_cap_hop_us     = 0;
static float            g_hop_acc_buf[HUSH_NOISE_HOP];
static int32_t          g_hop_acc_fill   = 0;

static int32_t hush_noise_rms_db(const float* x, int32_t n) {
    if (!x || n <= 0) return -90;
    double sq = 0.0;
    for (int32_t i = 0; i < n; i++) sq += (double)x[i] * (double)x[i];
    double rms = sqrt(sq / (double)n);
    if (!(rms > 1e-6)) return -90;
    int32_t db = (int32_t)llround(20.0 * log10(rms));
    if (db < -90) db = -90;
    if (db > 0) db = 0;
    return db;
}

static uint64_t hush_noise_mono_us(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000ULL + (uint64_t)(ts.tv_nsec / 1000L);
}

static int32_t hush_noise_find_by_name(const char* name) {
    if (!name || !name[0]) return -1;
    for (int32_t i = 0; i < g_noise_mic_count; i++) {
        if (strcasecmp(g_noise_mics[i].name, name) == 0) return i;
    }
    return -1;
}

static int32_t hush_noise_find_by_token(int32_t token) {
    for (int32_t i = 0; i < g_noise_mic_count; i++) {
        if (g_noise_mics[i].token == token) return i;
    }
    return -1;
}

static int32_t hush_noise_has_pending(void) {
    for (int32_t i = 0; i < g_noise_mic_count; i++) {
        if (g_noise_mics[i].checked != g_noise_mics[i].installed) return 1;
    }
    return 0;
}

static int32_t hush_noise_any_installed(void) {
    for (int32_t i = 0; i < g_noise_mic_count; i++) {
        if (g_noise_mics[i].installed) return 1;
    }
    return 0;
}

/* Simple line-oriented persistence in <appdata>/noise_posix.conf (safe for any mic name). */
static void hush_noise_save_cfg_locked(void) {
    if (g_noise_preview || !g_noise_cfg_path[0]) return;
    char tmp[1080];
    snprintf(tmp, sizeof(tmp), "%s.tmp", g_noise_cfg_path);
    FILE* f = fopen(tmp, "w");
    if (!f) return;
    fprintf(f, "configured=%d\nenabled=%d\nquality=%d\n",
            g_noise_configured ? 1 : 0,
            g_noise_enabled ? 1 : 0,
            g_noise_quality ? 1 : 0);
    for (int32_t i = 0; i < g_noise_mic_count; i++) {
        const PosixNoiseMic* m = &g_noise_mics[i];
        fprintf(f, "mic=%d|%d|%d|%s\n",
                m->installed ? 1 : 0,
                m->enabled ? 1 : 0,
                m->mix,
                m->name);
    }
    fclose(f);
    rename(tmp, g_noise_cfg_path);
}

typedef struct {
    char    name[256];
    int32_t installed;
    int32_t enabled;
    int32_t mix;
} SavedMicEntry;

static SavedMicEntry g_saved_mics[HUSH_NOISE_MAX_MICS];
static int32_t       g_saved_mic_count = 0;

static void hush_noise_load_cfg_locked(void) {
    g_saved_mic_count = 0;
    if (!g_noise_cfg_path[0]) return;
    FILE* f = fopen(g_noise_cfg_path, "r");
    if (!f) return;
    char line[512];
    while (fgets(line, sizeof(line), f)) {
        size_t len = strlen(line);
        while (len > 0 && (line[len - 1] == '\n' || line[len - 1] == '\r')) line[--len] = '\0';
        if (strncmp(line, "configured=", 11) == 0) {
            g_noise_configured = atoi(line + 11) ? 1 : 0;
        } else if (strncmp(line, "enabled=", 8) == 0) {
            g_noise_enabled = atoi(line + 8) ? 1 : 0;
        } else if (strncmp(line, "quality=", 8) == 0) {
            g_noise_quality = atoi(line + 8) ? 1 : 0;
        } else if (strncmp(line, "mic=", 4) == 0 && g_saved_mic_count < HUSH_NOISE_MAX_MICS) {
            char* p = line + 4;
            int inst = 0, en = 1, mix = 100;
            char* b1 = strchr(p, '|');
            if (!b1) continue;
            *b1 = '\0'; inst = atoi(p);
            char* b2 = strchr(b1 + 1, '|');
            if (!b2) continue;
            *b2 = '\0'; en = atoi(b1 + 1);
            char* b3 = strchr(b2 + 1, '|');
            if (!b3) continue;
            *b3 = '\0'; mix = atoi(b2 + 1);
            if (mix < 0) mix = 0;
            if (mix > 100) mix = 100;
            SavedMicEntry* e = &g_saved_mics[g_saved_mic_count++];
            e->installed = inst ? 1 : 0;
            e->enabled   = en ? 1 : 0;
            e->mix       = mix;
            snprintf(e->name, sizeof(e->name), "%s", b3 + 1);
        }
    }
    fclose(f);
}

static void hush_noise_refresh_mics_locked(void) {
    PosixNoiseMic prev[HUSH_NOISE_MAX_MICS];
    int32_t prev_count = g_noise_mic_count;
    if (prev_count > 0) {
        memcpy(prev, g_noise_mics, (size_t)prev_count * sizeof(PosixNoiseMic));
    }

    int32_t count = hush_audio_refresh_devices();
    if (count > HUSH_NOISE_MAX_MICS) count = HUSH_NOISE_MAX_MICS;
    g_noise_mic_count = 0;

    int32_t any_inst = 0;
    int32_t def_idx = -1;

    for (int32_t i = 0; i < count; i++) {
        char name[256] = {0};
        if (hush_audio_device_name(i, name, sizeof(name)) <= 0) continue;
        int32_t flags = hush_audio_device_flags(i);

        PosixNoiseMic* m = &g_noise_mics[g_noise_mic_count];
        memset(m, 0, sizeof(*m));
        snprintf(m->name, sizeof(m->name), "%s", name);
        m->is_default = (flags & 1) ? 1 : 0;
        if (m->is_default && def_idx < 0) def_idx = g_noise_mic_count;
        m->enabled = 1;
        m->mix = 100;

        int found_prev = 0;
        for (int32_t j = 0; j < prev_count; j++) {
            if (strcasecmp(prev[j].name, name) == 0) {
                m->token     = prev[j].token;
                m->installed = prev[j].installed;
                m->checked   = prev[j].checked;
                m->enabled   = prev[j].enabled;
                m->mix       = prev[j].mix;
                found_prev = 1;
                break;
            }
        }
        if (!found_prev) {
            m->token = ++g_noise_serial;
            for (int32_t s = 0; s < g_saved_mic_count; s++) {
                if (strcasecmp(g_saved_mics[s].name, name) == 0) {
                    m->installed = g_saved_mics[s].installed;
                    m->checked   = g_saved_mics[s].installed;
                    m->enabled   = g_saved_mics[s].enabled;
                    m->mix       = g_saved_mics[s].mix;
                    break;
                }
            }
        }
        if (m->installed) any_inst = 1;
        g_noise_mic_count++;
    }

    /* First run: preselect and enable the system default microphone so noise suppression works immediately. */
    if (!g_noise_configured && !any_inst && g_noise_mic_count > 0) {
        int32_t pick = (def_idx >= 0) ? def_idx : 0;
        g_noise_mics[pick].installed = 1;
        g_noise_mics[pick].checked   = 1;
        g_noise_mics[pick].enabled   = 1;
        g_noise_mics[pick].mix       = 100;
    }
}

static void hush_noise_load_engine_locked(void) {
    if (g_noise_dl) return;
    g_noise_err[0] = '\0';

    char exe_dir[896] = {0};
    hush_sys_exe_dir(exe_dir, sizeof(exe_dir));
    snprintf(g_noise_dir, sizeof(g_noise_dir), "%s/noise", exe_dir);

    char lib_path[1100];
#ifdef __APPLE__
    snprintf(lib_path, sizeof(lib_path), "%s/libengine.dylib", g_noise_dir);
#else
    snprintf(lib_path, sizeof(lib_path), "%s/libengine.so", g_noise_dir);
#endif

    g_noise_dl = dlopen(lib_path, RTLD_NOW | RTLD_LOCAL);
    if (!g_noise_dl) {
        const char* err = dlerror();
        snprintf(g_noise_err, sizeof(g_noise_err), "%s", err ? err : "DPDFNet library not found");
        return;
    }
    g_fn_filter_open     = (pfn_hush_filter_open)dlsym(g_noise_dl, "hush_filter_open");
    g_fn_filter_reset    = (pfn_hush_filter_reset)dlsym(g_noise_dl, "hush_filter_reset");
    g_fn_filter_hop      = (pfn_hush_filter_hop)dlsym(g_noise_dl, "hush_filter_hop");
    g_fn_filter_free     = (pfn_hush_filter_free)dlsym(g_noise_dl, "hush_filter_free");
    g_fn_filter_shutdown = (pfn_hush_filter_shutdown)dlsym(g_noise_dl, "hush_filter_shutdown");
    if (!g_fn_filter_open || !g_fn_filter_reset || !g_fn_filter_hop || !g_fn_filter_free) {
        dlclose(g_noise_dl);
        g_noise_dl = NULL;
        g_fn_filter_open = NULL;
        g_fn_filter_reset = NULL;
        g_fn_filter_hop = NULL;
        g_fn_filter_free = NULL;
        g_fn_filter_shutdown = NULL;
        snprintf(g_noise_err, sizeof(g_noise_err), "DPDFNet library is missing required symbols");
    }
}

static void hush_noise_ensure_init_locked(int32_t preview) {
    if (g_noise_inited) return;
    g_noise_inited = 1;
    g_noise_preview = preview ? 1 : 0;

    char appdata[896] = {0};
    hush_sys_appdata_dir(appdata, sizeof(appdata));
    snprintf(g_noise_cfg_path, sizeof(g_noise_cfg_path), "%s/noise_posix.conf", appdata);

    hush_noise_load_cfg_locked();
    hush_noise_load_engine_locked();
    hush_noise_refresh_mics_locked();
}

static void hush_noise_close_filter_locked(void) {
    if (g_filter_handle && g_fn_filter_free) {
        g_fn_filter_free(g_filter_handle);
    }
    g_filter_handle = NULL;
    g_filter_quality = -1;
}

/* Called on the main/caller thread inside hush_audio_start_capture(). */
static void hush_noise_posix_capture_start(const char* active_mic_name) {
    int32_t should_filter = 0;
    int32_t mix = 100;
    int32_t quality = 0;
    int32_t active_tok = -1;
    char    dir_copy[1024] = {0};
    pfn_hush_filter_open  fn_open  = NULL;
    pfn_hush_filter_reset fn_reset = NULL;

    pthread_mutex_lock(&g_noise_mtx);
    hush_noise_ensure_init_locked(0);
    if (g_noise_dl && g_noise_enabled && !g_noise_preview) {
        int32_t idx = hush_noise_find_by_name(active_mic_name);
        if (idx < 0) {
            /* Match default microphone if active_mic_name is empty or "default". */
            for (int32_t i = 0; i < g_noise_mic_count; i++) {
                if (g_noise_mics[i].is_default) { idx = i; break; }
            }
            if (idx < 0 && g_noise_mic_count > 0) idx = 0;
        }
        if (idx >= 0) {
            const PosixNoiseMic* m = &g_noise_mics[idx];
            if (m->installed && m->enabled && m->mix > 0) {
                should_filter = 1;
                mix = m->mix;
                quality = g_noise_quality;
                active_tok = m->token;
                snprintf(dir_copy, sizeof(dir_copy), "%s", g_noise_dir);
                fn_open  = g_fn_filter_open;
                fn_reset = g_fn_filter_reset;
            }
        }
    }
    pthread_mutex_unlock(&g_noise_mtx);

    pthread_mutex_lock(&g_filter_mtx);
    g_hop_acc_fill = 0;
    g_cap_in_db    = -90;
    g_cap_out_db   = -90;
    g_cap_hop_us   = 0;

    if (!should_filter || !fn_open || !fn_reset) {
        g_cap_filtering  = 0;
        g_cap_active_tok = -1;
        pthread_mutex_unlock(&g_filter_mtx);
        return;
    }

    if (!g_filter_handle || g_filter_quality != quality) {
        hush_noise_close_filter_locked();
        g_filter_handle = fn_open(dir_copy, quality);
        if (g_filter_handle) {
            g_filter_quality = quality;
        } else {
            g_filter_quality = -1;
            pthread_mutex_lock(&g_noise_mtx);
            snprintf(g_noise_err, sizeof(g_noise_err), "Could not load DPDFNet %s model",
                     quality ? "Quality (dpdfnet8.onnx)" : "Light (dpdfnet2.onnx)");
            pthread_mutex_unlock(&g_noise_mtx);
        }
    }

    if (g_filter_handle) {
        fn_reset(g_filter_handle, mix);
        g_cap_filtering  = 1;
        g_cap_active_tok = active_tok;
    } else {
        g_cap_filtering  = 0;
        g_cap_active_tok = -1;
    }
    pthread_mutex_unlock(&g_filter_mtx);
}

/* Called from the audio capture callback/thread with 16 kHz mono float samples. */
static void hush_noise_posix_process(const float* samples, int32_t count) {
    if (!samples || count <= 0) return;
    if (!g_cap_filtering) {
        hush_pcm_append(samples, count);
        hush_dsp_feed_16k(samples, count);
        return;
    }

    pthread_mutex_lock(&g_filter_mtx);
    if (!g_cap_filtering || !g_filter_handle || !g_fn_filter_hop) {
        pthread_mutex_unlock(&g_filter_mtx);
        hush_pcm_append(samples, count);
        hush_dsp_feed_16k(samples, count);
        return;
    }

    int32_t pos = 0;
    while (pos < count) {
        int32_t need = HUSH_NOISE_HOP - g_hop_acc_fill;
        int32_t take = (count - pos < need) ? (count - pos) : need;
        memcpy(g_hop_acc_buf + g_hop_acc_fill, samples + pos, (size_t)take * sizeof(float));
        g_hop_acc_fill += take;
        pos += take;

        if (g_hop_acc_fill == HUSH_NOISE_HOP) {
            float out_hop[HUSH_NOISE_HOP];
            int32_t in_db = hush_noise_rms_db(g_hop_acc_buf, HUSH_NOISE_HOP);
            uint64_t t0 = hush_noise_mono_us();
            int32_t rc = g_fn_filter_hop(g_filter_handle, g_hop_acc_buf, out_hop);
            uint64_t dt = hush_noise_mono_us() - t0;
            g_cap_in_db  = in_db;
            g_cap_hop_us = (int32_t)(dt > 1000000ULL ? 1000000ULL : dt);
            if (rc == 1) {
                g_cap_out_db = hush_noise_rms_db(out_hop, HUSH_NOISE_HOP);
                hush_pcm_append(out_hop, HUSH_NOISE_HOP);
                hush_dsp_feed_16k(out_hop, HUSH_NOISE_HOP);
            } else if (rc < 0) {
                /* Fail-safe passthrough on model error */
                g_cap_out_db = in_db;
                hush_pcm_append(g_hop_acc_buf, HUSH_NOISE_HOP);
                hush_dsp_feed_16k(g_hop_acc_buf, HUSH_NOISE_HOP);
            }
            g_hop_acc_fill = 0;
        }
    }
    pthread_mutex_unlock(&g_filter_mtx);
}

/* Called on the main/caller thread inside hush_audio_stop_capture(). */
static void hush_noise_posix_capture_stop(void) {
    pthread_mutex_lock(&g_filter_mtx);
    if (g_cap_filtering && g_filter_handle && g_fn_filter_hop) {
        float out_hop[HUSH_NOISE_HOP];
        if (g_hop_acc_fill > 0) {
            memset(g_hop_acc_buf + g_hop_acc_fill, 0, (size_t)(HUSH_NOISE_HOP - g_hop_acc_fill) * sizeof(float));
            if (g_fn_filter_hop(g_filter_handle, g_hop_acc_buf, out_hop) == 1) {
                hush_pcm_append(out_hop, HUSH_NOISE_HOP);
            }
        }
        /* Emit final 10 ms overlap-add latency hop */
        float zeros[HUSH_NOISE_HOP];
        memset(zeros, 0, sizeof(zeros));
        if (g_fn_filter_hop(g_filter_handle, zeros, out_hop) == 1) {
            hush_pcm_append(out_hop, g_hop_acc_fill > 0 ? g_hop_acc_fill : HUSH_NOISE_HOP);
        }
    }
    g_hop_acc_fill   = 0;
    g_cap_filtering  = 0;
    g_cap_active_tok = -1;
    g_cap_in_db      = -90;
    g_cap_out_db     = -90;
    g_cap_hop_us     = 0;
    pthread_mutex_unlock(&g_filter_mtx);
}

static void hush_noise_write_str(char* out, uint64_t cap, const char* text) {
    if (!out || cap == 0) return;
    if (!text) { out[0] = '\0'; return; }
    snprintf(out, (size_t)cap, "%s", text);
}

int32_t hush_noise(int32_t op, int32_t index, int32_t value, char* out, uint64_t cap) {
    if (out && cap > 0) out[0] = '\0';

    if (op == 9) { /* NOISE_CLOSE */
        pthread_mutex_lock(&g_filter_mtx);
        g_cap_filtering  = 0;
        g_cap_active_tok = -1;
        hush_noise_close_filter_locked();
        pthread_mutex_unlock(&g_filter_mtx);

        pthread_mutex_lock(&g_noise_mtx);
        if (g_noise_dl) {
            if (g_fn_filter_shutdown) g_fn_filter_shutdown();
            dlclose(g_noise_dl);
            g_noise_dl = NULL;
            g_fn_filter_open = NULL;
            g_fn_filter_reset = NULL;
            g_fn_filter_hop = NULL;
            g_fn_filter_free = NULL;
            g_fn_filter_shutdown = NULL;
        }
        g_noise_inited = 0;
        pthread_mutex_unlock(&g_noise_mtx);
        return 0;
    }

    if (op == 19) { /* NOISE_LOGIN: let Hush manage autostart via its own settings on macOS/Linux */
        return -1;
    }

    pthread_mutex_lock(&g_noise_mtx);
    if (op == 0) {
        hush_noise_ensure_init_locked(value);
        int32_t rc = g_noise_dl ? 2 : -1;
        pthread_mutex_unlock(&g_noise_mtx);
        return rc;
    }
    if (!g_noise_inited) {
        hush_noise_ensure_init_locked(0);
    }

    int32_t ret = 1;
    switch (op) {
        case 1: { /* Snapshot summary & mic count */
            char summary[256];
            if (!g_noise_dl) {
                snprintf(summary, sizeof(summary), "Noise suppression files missing from noise/. (%s)",
                         g_noise_err[0] ? g_noise_err : "reinstall Hush");
            } else if (g_noise_err[0]) {
                snprintf(summary, sizeof(summary), "Engine error · %s", g_noise_err);
            } else if (g_noise_preview) {
                snprintf(summary, sizeof(summary), "Preview only");
            } else if (!g_noise_enabled) {
                snprintf(summary, sizeof(summary), "Off · Original microphone audio with no added delay");
            } else if (!hush_noise_any_installed()) {
                snprintf(summary, sizeof(summary), "Choose microphones below and apply your selection.");
            } else if (g_cap_filtering) {
                int32_t red = g_cap_in_db - g_cap_out_db;
                if (red < 0) red = 0;
                snprintf(summary, sizeof(summary), "Active · %d dB reduction · 10 ms hop · %.1f ms/hop",
                         red, (double)g_cap_hop_us / 1000.0);
            } else {
                snprintf(summary, sizeof(summary), "Ready · DPDFNet %s cleans selected microphones during dictation",
                         g_noise_quality ? "Quality" : "Light");
            }
            hush_noise_write_str(out, cap, summary);
            ret = g_noise_mic_count;
            break;
        }
        case 2: /* NOISE_MASTER */
            if (!g_noise_preview) {
                g_noise_enabled = !g_noise_enabled;
                g_noise_err[0] = '\0';
                hush_noise_save_cfg_locked();
            }
            break;
        case 3: /* NOISE_MODEL */
            if (!g_noise_preview) {
                g_noise_quality = (value == 1) ? 1 : 0;
                g_noise_err[0] = '\0';
                hush_noise_save_cfg_locked();
            }
            break;
        case 4: /* NOISE_REFRESH */
            hush_noise_refresh_mics_locked();
            break;
        case 5: /* NOISE_APPLY */
            if (!g_noise_preview) {
                for (int32_t i = 0; i < g_noise_mic_count; i++) {
                    g_noise_mics[i].installed = g_noise_mics[i].checked;
                }
                g_noise_configured = 1;
                hush_noise_save_cfg_locked();
            }
            break;
        case 6: { /* NOISE_SELECT */
            int32_t idx = hush_noise_find_by_token(index);
            if (idx >= 0) g_noise_mics[idx].checked = !g_noise_mics[idx].checked;
            break;
        }
        case 7: { /* NOISE_ENABLE */
            if (!g_noise_preview) {
                int32_t idx = hush_noise_find_by_token(index);
                if (idx >= 0) {
                    g_noise_mics[idx].enabled = !g_noise_mics[idx].enabled;
                    hush_noise_save_cfg_locked();
                }
            }
            break;
        }
        case 8: { /* NOISE_MIX */
            if (!g_noise_preview) {
                int32_t idx = hush_noise_find_by_token(index);
                if (idx >= 0) {
                    int32_t v = value < 0 ? 0 : (value > 100 ? 100 : value);
                    g_noise_mics[idx].mix = v;
                    hush_noise_save_cfg_locked();
                }
            }
            break;
        }
        case 10: /* Global flags */
            ret = (g_noise_enabled ? 1 : 0)
                | (g_noise_quality ? 2 : 0)
                | (hush_noise_has_pending() ? 8 : 0);
            break;
        case 11: { /* Mic bits + name */
            if (index < 0 || index >= g_noise_mic_count) { ret = 0; break; }
            const PosixNoiseMic* m = &g_noise_mics[index];
            int32_t active = (g_cap_filtering && g_cap_active_tok == m->token) ? 1 : 0;
            hush_noise_write_str(out, cap, m->name);
            ret = (m->is_default ? 1 : 0)
                | (m->installed  ? 2 : 0)
                | (m->checked    ? 8 : 0)
                | (m->enabled    ? 16 : 0)
                | (active        ? 32 : 0);
            break;
        }
        case 12: { /* Mic mix + status string */
            if (index < 0 || index >= g_noise_mic_count) { ret = 0; break; }
            const PosixNoiseMic* m = &g_noise_mics[index];
            int32_t active = (g_cap_filtering && g_cap_active_tok == m->token) ? 1 : 0;
            char st[128];
            if (active) {
                int32_t red = g_cap_in_db - g_cap_out_db;
                if (red < 0) red = 0;
                snprintf(st, sizeof(st), "Cleaning · %d dB reduction", red);
            } else if (!g_noise_enabled || !m->enabled || m->mix == 0) {
                snprintf(st, sizeof(st), "Bypass");
            } else {
                snprintf(st, sizeof(st), "Ready for dictation");
            }
            hush_noise_write_str(out, cap, st);
            ret = m->mix;
            break;
        }
        case 13: { /* Input dB */
            if (index < 0 || index >= g_noise_mic_count) { ret = -90; break; }
            const PosixNoiseMic* m = &g_noise_mics[index];
            ret = (g_cap_filtering && g_cap_active_tok == m->token) ? g_cap_in_db : -90;
            break;
        }
        case 14: { /* Output dB */
            if (index < 0 || index >= g_noise_mic_count) { ret = -90; break; }
            const PosixNoiseMic* m = &g_noise_mics[index];
            ret = (g_cap_filtering && g_cap_active_tok == m->token) ? g_cap_out_db : -90;
            break;
        }
        case 15: { /* Detail */
            if (index < 0 || index >= g_noise_mic_count) { ret = 0; break; }
            const PosixNoiseMic* m = &g_noise_mics[index];
            char det[256];
            if (g_cap_filtering && g_cap_active_tok == m->token) {
                snprintf(det, sizeof(det), "16 kHz mono · %s · %.1f ms/10 ms hop",
                         g_noise_quality ? "DPDFNet8 Quality" : "DPDFNet2 Light",
                         (double)g_cap_hop_us / 1000.0);
            } else {
                snprintf(det, sizeof(det), "16 kHz mono · %s · Runs locally during Hush dictation.",
                         g_noise_quality ? "DPDFNet8 Quality" : "DPDFNet2 Light");
            }
            hush_noise_write_str(out, cap, det);
            ret = 0;
            break;
        }
        case 16: /* Token */
            if (index < 0 || index >= g_noise_mic_count) { ret = 0; break; }
            ret = g_noise_mics[index].token;
            break;
        default:
            ret = 0;
            break;
    }
    pthread_mutex_unlock(&g_noise_mtx);
    return ret;
}

#endif /* HUSH_NOISE_POSIX_H */
