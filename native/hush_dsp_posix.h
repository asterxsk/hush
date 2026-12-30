#ifndef HUSH_DSP_POSIX_H
#define HUSH_DSP_POSIX_H

#include "hush_native.h"
#include <pthread.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include <stdio.h>
#include <math.h>
#include <time.h>

#define HUSH_TARGET_SR   16000
#define HUSH_BAR_COUNT   43
#define HUSH_FFT_N       512
#define HUSH_FFT_HALF    256
#define HUSH_FFT_HOP     128
#define HUSH_MEL_BANDS   24
#define HUSH_MAX_SAMPLES (HUSH_TARGET_SR * 60 * 10)

static pthread_mutex_t g_pcm_mtx = PTHREAD_MUTEX_INITIALIZER;
static float*          g_pcm_buf = NULL;
static int32_t         g_pcm_len = 0;
static int32_t         g_pcm_cap = 0;
static volatile float  g_live_level = 0.0f;
static float           g_bars[HUSH_BAR_COUNT];

static float   g_ring[HUSH_FFT_N];
static int32_t g_ring_pos = 0;
static int32_t g_hop_acc  = 0;
static float   g_hp_prev_x = 0.0f;
static float   g_hp_prev_y = 0.0f;
static float   g_noise_floor = 0.0045f;
static float   g_speech_peak = 0.10f;
static float   g_mel_env[HUSH_MEL_BANDS];
static float   g_hann[HUSH_FFT_N];
static int32_t g_mel_bin_lo[HUSH_MEL_BANDS];
static int32_t g_mel_bin_mid[HUSH_MEL_BANDS];
static int32_t g_mel_bin_hi[HUSH_MEL_BANDS];
static float   g_mel_tilt[HUSH_MEL_BANDS];
static int32_t g_dsp_tables_ready = 0;

static float hush_clamp01_f(float x) {
    return x < 0.0f ? 0.0f : (x > 1.0f ? 1.0f : x);
}

static float hush_hz_to_mel(float hz) {
    return 2595.0f * log10f(1.0f + hz / 700.0f);
}

static float hush_mel_to_hz(float mel) {
    return 700.0f * (powf(10.0f, mel / 2595.0f) - 1.0f);
}

static void hush_dsp_init_tables(void) {
    if (g_dsp_tables_ready) return;
    const float two_pi = 6.28318530718f;
    for (int i = 0; i < HUSH_FFT_N; i++) {
        g_hann[i] = 0.5f * (1.0f - cosf(two_pi * (float)i / (float)(HUSH_FFT_N - 1)));
    }
    float m_lo = hush_hz_to_mel(90.0f);
    float m_hi = hush_hz_to_mel(7500.0f);
    float pts[HUSH_MEL_BANDS + 2];
    for (int i = 0; i < HUSH_MEL_BANDS + 2; i++) {
        float m = m_lo + (m_hi - m_lo) * ((float)i / (float)(HUSH_MEL_BANDS + 1));
        pts[i] = hush_mel_to_hz(m);
    }
    const float bin_hz = (float)HUSH_TARGET_SR / (float)HUSH_FFT_N;
    for (int k = 0; k < HUSH_MEL_BANDS; k++) {
        int b0 = (int)floorf(pts[k] / bin_hz);
        int b1 = (int)floorf(pts[k + 1] / bin_hz + 0.5f);
        int b2 = (int)ceilf(pts[k + 2] / bin_hz);
        if (b0 < 1) b0 = 1;
        if (b1 <= b0) b1 = b0 + 1;
        if (b2 <= b1) b2 = b1 + 1;
        if (b2 >= HUSH_FFT_HALF) b2 = HUSH_FFT_HALF - 1;
        if (b1 >= b2) b1 = b2 - 1;
        if (b0 >= b1) b0 = b1 - 1;
        g_mel_bin_lo[k]  = b0;
        g_mel_bin_mid[k] = b1;
        g_mel_bin_hi[k]  = b2;
        float fc = pts[k + 1];
        float tilt = sqrtf(fmaxf(fc, 150.0f) / 380.0f);
        if (tilt < 0.85f) tilt = 0.85f;
        if (tilt > 2.55f) tilt = 2.55f;
        g_mel_tilt[k] = tilt;
    }
    g_dsp_tables_ready = 1;
}

static void hush_dsp_reset(void) {
    hush_dsp_init_tables();
    memset(g_ring, 0, sizeof(g_ring));
    memset(g_mel_env, 0, sizeof(g_mel_env));
    g_ring_pos = 0;
    g_hop_acc = 0;
    g_hp_prev_x = 0.0f;
    g_hp_prev_y = 0.0f;
    g_noise_floor = 0.0045f;
    g_speech_peak = 0.10f;
    g_live_level = 0.0f;
    pthread_mutex_lock(&g_pcm_mtx);
    memset(g_bars, 0, sizeof(g_bars));
    pthread_mutex_unlock(&g_pcm_mtx);
}

static void hush_fft_radix2(float* re, float* im, int n) {
    int j = 0;
    for (int i = 1; i < n; i++) {
        int bit = n >> 1;
        for (; j & bit; bit >>= 1) j ^= bit;
        j ^= bit;
        if (i < j) {
            float tr = re[i]; re[i] = re[j]; re[j] = tr;
            float ti = im[i]; im[i] = im[j]; im[j] = ti;
        }
    }
    for (int len = 2; len <= n; len <<= 1) {
        float ang = -6.28318530718f / (float)len;
        float wlen_r = cosf(ang);
        float wlen_i = sinf(ang);
        int half = len >> 1;
        for (int i = 0; i < n; i += len) {
            float wr = 1.0f, wi = 0.0f;
            for (int k = 0; k < half; k++) {
                int u = i + k;
                int v = u + half;
                float vr = re[v] * wr - im[v] * wi;
                float vi = re[v] * wi + im[v] * wr;
                re[v] = re[u] - vr;
                im[v] = im[u] - vi;
                re[u] += vr;
                im[u] += vi;
                float nwr = wr * wlen_r - wi * wlen_i;
                wi = wr * wlen_i + wi * wlen_r;
                wr = nwr;
            }
        }
    }
}

static void hush_dsp_analyze_frame(void) {
    float re[HUSH_FFT_N];
    float im[HUSH_FFT_N];
    double recent_sq = 0.0;
    const int rms_win = 256;
    for (int i = 0; i < HUSH_FFT_N; i++) {
        int idx = (g_ring_pos + i) & (HUSH_FFT_N - 1);
        float s = g_ring[idx];
        re[i] = s * g_hann[i];
        im[i] = 0.0f;
        if (i >= HUSH_FFT_N - rms_win) {
            recent_sq += (double)s * (double)s;
        }
    }
    float rms = (float)sqrt(recent_sq / (double)rms_win);

    if (rms < g_noise_floor) {
        g_noise_floor = g_noise_floor * 0.94f + rms * 0.06f;
    } else if (rms < g_noise_floor * 1.45f) {
        g_noise_floor = g_noise_floor * 0.985f + rms * 0.015f;
    }
    if (g_noise_floor < 0.0020f) g_noise_floor = 0.0020f;
    if (g_noise_floor > 0.0260f) g_noise_floor = 0.0260f;

    float gate_lo = g_noise_floor * 1.25f;
    float gate_knee = fmaxf(0.0025f, g_noise_floor * 0.75f);
    float eff_rms = 0.0f;
    if (rms > gate_lo) {
        float over = rms - gate_lo;
        float k = hush_clamp01_f(over / gate_knee);
        eff_rms = over * (k * k * (3.0f - 2.0f * k));
    }

    if (eff_rms > g_speech_peak) {
        g_speech_peak = g_speech_peak * 0.80f + eff_rms * 0.20f;
    } else {
        g_speech_peak = g_speech_peak * 0.9965f;
    }
    if (g_speech_peak < 0.070f) g_speech_peak = 0.070f;
    if (g_speech_peak > 0.550f) g_speech_peak = 0.550f;

    float norm_lvl = 0.0f;
    if (eff_rms > 1e-5f) {
        float ratio = eff_rms / g_speech_peak;
        float db = 20.0f * log10f(ratio + 1e-5f);
        float u = hush_clamp01_f((db + 36.0f) / 36.0f);
        norm_lvl = powf(u, 0.88f);
    }

    if (norm_lvl > g_live_level) {
        g_live_level = g_live_level * 0.58f + norm_lvl * 0.42f;
    } else {
        g_live_level = g_live_level * 0.905f + norm_lvl * 0.095f;
    }
    if (g_live_level < 0.002f) g_live_level = 0.0f;

    hush_fft_radix2(re, im, HUSH_FFT_N);

    float mag[HUSH_FFT_HALF];
    const float inv_norm = 2.0f / (float)HUSH_FFT_N;
    for (int b = 1; b < HUSH_FFT_HALF; b++) {
        mag[b] = sqrtf(re[b] * re[b] + im[b] * im[b]) * inv_norm;
    }
    mag[0] = 0.0f;

    float voice_gate = hush_clamp01_f(norm_lvl * 2.4f);
    for (int k = 0; k < HUSH_MEL_BANDS; k++) {
        int b0 = g_mel_bin_lo[k];
        int b1 = g_mel_bin_mid[k];
        int b2 = g_mel_bin_hi[k];
        float acc = 0.0f, wsum = 0.0f;
        for (int b = b0; b <= b2; b++) {
            float w = 1.0f;
            if (b < b1) w = (float)(b - b0 + 1) / (float)(b1 - b0 + 1);
            else if (b > b1) w = (float)(b2 - b + 1) / (float)(b2 - b1 + 1);
            acc += mag[b] * mag[b] * w;
            wsum += w;
        }
        float band_rms = (wsum > 0.0f) ? sqrtf(acc / wsum) : 0.0f;
        float weighted = band_rms * g_mel_tilt[k] * 2.15f;
        float sub = weighted - g_noise_floor * 0.28f;
        float val = 0.0f;
        if (sub > 1e-5f && voice_gate > 0.001f) {
            float bratio = sub / (g_speech_peak * 0.44f);
            float bdb = 20.0f * log10f(bratio + 1e-5f);
            float bu = hush_clamp01_f((bdb + 34.0f) / 34.0f);
            val = powf(bu, 0.90f) * voice_gate;
        }
        if (val > g_mel_env[k]) g_mel_env[k] = g_mel_env[k] * 0.54f + val * 0.46f;
        else g_mel_env[k] = g_mel_env[k] * 0.89f + val * 0.11f;
        if (g_mel_env[k] < 0.002f) g_mel_env[k] = 0.0f;
    }

    float tmp[HUSH_BAR_COUNT];
    for (int b = 0; b < HUSH_BAR_COUNT; b++) {
        float u = (float)b / (float)(HUSH_BAR_COUNT - 1);
        float d = fabsf(u - 0.5f) * 2.0f;
        float side_shift = (u < 0.5f) ? 0.0f : 0.45f;
        float pos = d * (float)(HUSH_MEL_BANDS - 2) + side_shift;
        if (pos < 0.0f) pos = 0.0f;
        if (pos > (float)(HUSH_MEL_BANDS - 1)) pos = (float)(HUSH_MEL_BANDS - 1);
        int i0 = (int)pos;
        int i1 = (i0 + 1 < HUSH_MEL_BANDS) ? (i0 + 1) : (HUSH_MEL_BANDS - 1);
        float frac = pos - (float)i0;
        float mel_val = g_mel_env[i0] * (1.0f - frac) + g_mel_env[i1] * frac;
        tmp[b] = hush_clamp01_f(mel_val * 0.90f + g_live_level * 0.14f * (1.0f - d * 0.45f));
    }

    pthread_mutex_lock(&g_pcm_mtx);
    for (int b = 0; b < HUSH_BAR_COUNT; b++) {
        float l = tmp[b > 0 ? b - 1 : 0];
        float c = tmp[b];
        float r = tmp[b + 1 < HUSH_BAR_COUNT ? b + 1 : HUSH_BAR_COUNT - 1];
        g_bars[b] = l * 0.12f + c * 0.76f + r * 0.12f;
    }
    pthread_mutex_unlock(&g_pcm_mtx);
}

static void hush_dsp_feed_16k(const float* pcm16k, int32_t n) {
    if (n <= 0) return;
    hush_dsp_init_tables();
    const float hp_alpha = 0.971f;
    for (int32_t i = 0; i < n; i++) {
        float x = pcm16k[i];
        float y = hp_alpha * (g_hp_prev_y + x - g_hp_prev_x);
        g_hp_prev_x = x;
        g_hp_prev_y = y;
        g_ring[g_ring_pos] = y;
        g_ring_pos = (g_ring_pos + 1) & (HUSH_FFT_N - 1);
        g_hop_acc++;
        if (g_hop_acc >= HUSH_FFT_HOP) {
            g_hop_acc = 0;
            hush_dsp_analyze_frame();
        }
    }
}

static void hush_pcm_clear(void) {
    pthread_mutex_lock(&g_pcm_mtx);
    g_pcm_len = 0;
    pthread_mutex_unlock(&g_pcm_mtx);
}

static void hush_pcm_append(const float* samples, int32_t count) {
    if (!samples || count <= 0) return;
    pthread_mutex_lock(&g_pcm_mtx);
    if (g_pcm_len + count > HUSH_MAX_SAMPLES) {
        count = HUSH_MAX_SAMPLES - g_pcm_len;
    }
    if (count > 0) {
        if (g_pcm_len + count > g_pcm_cap) {
            int32_t next = g_pcm_cap ? g_pcm_cap * 2 : (HUSH_TARGET_SR * 16);
            while (next < g_pcm_len + count) next *= 2;
            if (next > HUSH_MAX_SAMPLES) next = HUSH_MAX_SAMPLES;
            float* nb = (float*)realloc(g_pcm_buf, (size_t)next * sizeof(float));
            if (nb) {
                g_pcm_buf = nb;
                g_pcm_cap = next;
            }
        }
        if (g_pcm_buf && g_pcm_len + count <= g_pcm_cap) {
            memcpy(g_pcm_buf + g_pcm_len, samples, (size_t)count * sizeof(float));
            g_pcm_len += count;
        }
    }
    pthread_mutex_unlock(&g_pcm_mtx);
}

const float* hush_audio_borrow_pcm(int32_t* out_count) {
    pthread_mutex_lock(&g_pcm_mtx);
    if (out_count) *out_count = g_pcm_len;
    return g_pcm_buf;
}

void hush_audio_unlock_pcm(void) {
    pthread_mutex_unlock(&g_pcm_mtx);
}

int32_t hush_audio_copy_pcm_range(int32_t offset, float* out_buf, int32_t max_count) {
    if (!out_buf || max_count <= 0 || offset < 0) return 0;
    pthread_mutex_lock(&g_pcm_mtx);
    int32_t avail = (g_pcm_buf && offset < g_pcm_len) ? (g_pcm_len - offset) : 0;
    int32_t n = avail < max_count ? avail : max_count;
    if (n > 0) {
        memcpy(out_buf, g_pcm_buf + offset, (size_t)n * sizeof(float));
    }
    pthread_mutex_unlock(&g_pcm_mtx);
    return n;
}

float hush_audio_get_level(void) {
    return g_live_level;
}

int32_t hush_audio_get_bars(float* out_bars, uint64_t count) {
    if (!out_bars || count == 0) return 0;
    pthread_mutex_lock(&g_pcm_mtx);
    uint64_t n = count < HUSH_BAR_COUNT ? count : HUSH_BAR_COUNT;
    for (uint64_t i = 0; i < n; i++) out_bars[i] = g_bars[i];
    pthread_mutex_unlock(&g_pcm_mtx);
    return (int32_t)n;
}

uint64_t hush_audio_get_duration_ms(void) {
    pthread_mutex_lock(&g_pcm_mtx);
    uint64_t ms = (uint64_t)g_pcm_len * 1000ULL / HUSH_TARGET_SR;
    pthread_mutex_unlock(&g_pcm_mtx);
    return ms;
}

int32_t hush_audio_get_sample_count(void) {
    pthread_mutex_lock(&g_pcm_mtx);
    int32_t n = g_pcm_len;
    pthread_mutex_unlock(&g_pcm_mtx);
    return n;
}

int32_t hush_audio_load_wav_for_stt(const char* wav_path, uint64_t* out_duration_ms) {
    if (!wav_path || !wav_path[0]) return 0;
    FILE* f = fopen(wav_path, "rb");
    if (!f) return 0;

    uint8_t hdr[12];
    if (fread(hdr, 1, 12, f) != 12 || memcmp(hdr, "RIFF", 4) != 0 || memcmp(hdr + 8, "WAVE", 4) != 0) {
        fclose(f);
        return 0;
    }

    uint16_t audio_fmt = 0, channels = 1, bps = 16;
    uint32_t sr = 16000;
    uint8_t* raw_data = NULL;
    uint32_t raw_size = 0;

    while (!feof(f)) {
        uint8_t ch[8];
        if (fread(ch, 1, 8, f) != 8) break;
        uint32_t csize = (uint32_t)ch[4] | ((uint32_t)ch[5] << 8)
                       | ((uint32_t)ch[6] << 16) | ((uint32_t)ch[7] << 24);
        if (memcmp(ch, "fmt ", 4) == 0 && csize >= 16) {
            uint8_t fmt[32];
            uint32_t rd = csize < 32 ? csize : 32;
            if (fread(fmt, 1, rd, f) != rd) break;
            if (csize > rd) fseek(f, (long)(csize - rd), SEEK_CUR);
            audio_fmt = (uint16_t)(fmt[0] | (fmt[1] << 8));
            channels  = (uint16_t)(fmt[2] | (fmt[3] << 8));
            sr        = (uint32_t)fmt[4] | ((uint32_t)fmt[5] << 8) | ((uint32_t)fmt[6] << 16) | ((uint32_t)fmt[7] << 24);
            bps       = (uint16_t)(fmt[14] | (fmt[15] << 8));
        } else if (memcmp(ch, "data", 4) == 0 && csize > 0 && csize < 256U * 1024U * 1024U) {
            raw_data = (uint8_t*)malloc(csize);
            if (!raw_data) break;
            if (fread(raw_data, 1, csize, f) != csize) { free(raw_data); raw_data = NULL; break; }
            raw_size = csize;
            break;
        } else {
            fseek(f, (long)(csize + (csize & 1U)), SEEK_CUR);
        }
    }
    fclose(f);

    if (!raw_data || channels == 0 || sr == 0 || (bps != 16 && bps != 32)) {
        free(raw_data);
        return 0;
    }

    uint32_t bytes_per_frame = (uint32_t)channels * (uint32_t)(bps / 8);
    uint32_t n_frames = raw_size / bytes_per_frame;
    float* mono = (float*)malloc((size_t)n_frames * sizeof(float));
    if (!mono) { free(raw_data); return 0; }

    for (uint32_t i = 0; i < n_frames; i++) {
        float acc = 0.0f;
        for (uint16_t c = 0; c < channels; c++) {
            float s = 0.0f;
            if (audio_fmt == 3 && bps == 32) {
                s = ((const float*)raw_data)[i * channels + c];
            } else if (bps == 16) {
                s = (float)((const int16_t*)raw_data)[i * channels + c] / 32768.0f;
            } else if (bps == 32) {
                s = (float)((const int32_t*)raw_data)[i * channels + c] / 2147483648.0f;
            }
            acc += s;
        }
        mono[i] = acc / (float)channels;
    }
    free(raw_data);

    hush_pcm_clear();
    if (sr == HUSH_TARGET_SR) {
        hush_pcm_append(mono, (int32_t)n_frames);
    } else {
        double ratio = (double)sr / (double)HUSH_TARGET_SR;
        uint32_t out_n = (uint32_t)((double)n_frames / ratio);
        float* resamp = (float*)malloc((size_t)(out_n + 1) * sizeof(float));
        if (resamp) {
            for (uint32_t i = 0; i < out_n; i++) {
                double pos = (double)i * ratio;
                uint32_t idx = (uint32_t)pos;
                float frac = (float)(pos - (double)idx);
                float s0 = mono[idx < n_frames ? idx : n_frames - 1];
                float s1 = mono[idx + 1 < n_frames ? idx + 1 : n_frames - 1];
                resamp[i] = s0 + (s1 - s0) * frac;
            }
            hush_pcm_append(resamp, (int32_t)out_n);
            free(resamp);
        }
    }
    free(mono);

    if (out_duration_ms) *out_duration_ms = hush_audio_get_duration_ms();
    return g_pcm_len > 0 ? 1 : 0;
}

static uint64_t hush_posix_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    return (uint64_t)ts.tv_sec * 1000ULL + (uint64_t)(ts.tv_nsec / 1000000L);
}

#endif /* HUSH_DSP_POSIX_H */
