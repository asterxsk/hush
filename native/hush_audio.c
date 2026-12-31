#define COBJMACROS
#define INITGUID
#include "hush_native.h"

#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <endpointvolume.h>
#include <audiopolicy.h>
#include <mmsystem.h>
#include <functiondiscoverykeys_devpkey.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <ctype.h>

/* Core Audio / WASAPI COM GUIDs (not exported by Windows SDK uuid.lib in C mode) */
const CLSID CLSID_MMDeviceEnumerator = {
    0xBCDE0395, 0xE52F, 0x467C, { 0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E }
};
const IID IID_IMMDeviceEnumerator = {
    0xA95664D2, 0x9614, 0x4F35, { 0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6 }
};
const IID IID_IAudioClient = {
    0x1CB9AD4C, 0xDBFA, 0x4C32, { 0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2 }
};
const IID IID_IAudioCaptureClient = {
    0xC8ADBD64, 0xE71E, 0x48A0, { 0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17 }
};
const IID IID_ISimpleAudioVolume = {
    0x87CE5498, 0x68D6, 0x44E5, { 0x92, 0x15, 0x6D, 0xA4, 0x7E, 0xF8, 0x83, 0xD8 }
};
const IID IID_IAudioEndpointVolume = {
    0x5CDF2C82, 0x841E, 0x4546, { 0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A }
};
const IID IID_IAudioSessionControl2 = {
    0xBFB7FF88, 0x7239, 0x4FC9, { 0x8F, 0xA2, 0x07, 0xC9, 0x50, 0xBE, 0x9C, 0x6D }
};
const IID IID_IAudioSessionManager2 = {
    0x77AA99A0, 0x1BD6, 0x484F, { 0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F }
};

#define MAX_AUDIO_DEVICES 32
#define TARGET_SR         16000
#define MAX_PCM_SAMPLES   (TARGET_SR * 60 * 30) /* 30 minutes max */
#define BAR_COUNT         43

typedef struct {
    char  name[256];
    WCHAR id[256];
    int32_t flags; /* bit0=default, bit1=bluetooth */
} AudioDevEntry;

static AudioDevEntry g_devs[MAX_AUDIO_DEVICES];
static int32_t       g_dev_count = 0;

static CRITICAL_SECTION g_pcm_cs;
static CRITICAL_SECTION g_cap_cs;
static CRITICAL_SECTION g_duck_cs;
static volatile LONG    g_audio_inited = 0;
static float*           g_pcm_buf = NULL;
static int32_t          g_pcm_len = 0;
static int32_t          g_pcm_cap = 0;
static volatile LONG    g_capturing = 0;    /* 1 while actively recording dictation */
static volatile LONG    g_stop_req = 0;     /* 1 when recording is not active (for duck worker guard) */
static volatile float   g_live_level = 0.0f;
static float            g_bars[BAR_COUNT];
static HANDLE           g_cap_thread = NULL;

/* Persistent warm WASAPI capture standby + 160ms pre-roll ring so virtual AI mics
 * (NVIDIA Broadcast, Maono AI, USB mics) NEVER suffer 1-2s cold-start silence! */
#define PREROLL_CAP 2560 /* 160 ms @ 16 kHz */
static float            g_preroll[PREROLL_CAP];
static int32_t          g_preroll_pos = 0;
static int32_t          g_preroll_len = 0;
static volatile LONG    g_warm_reopen = 0;
static volatile LONG    g_warm_shutdown = 0;
static char             g_warm_pref[256] = "";
static int32_t          g_warm_avoid_bt = 1;

/* Other-audio duck/mute/pause state */
#define MAX_DUCKED 32
typedef struct {
    ISimpleAudioVolume* vol;
    float orig_volume;
    int   muted_only;
} DuckedSession;

static int32_t       g_active_other_mode = 0;
static int32_t       g_we_muted = 0;
static int32_t       g_we_paused = 0;
static DuckedSession g_ducked[MAX_DUCKED];
static int32_t       g_ducked_count = 0;

static void ensure_audio_init(void) {
    if (InterlockedCompareExchange(&g_audio_inited, 1, 0) == 0) {
        InitializeCriticalSection(&g_pcm_cs);
        InitializeCriticalSection(&g_cap_cs);
        InitializeCriticalSection(&g_duck_cs);
        memset(g_bars, 0, sizeof(g_bars));
    }
}

static int str_contains_ci(const char* hay, const char* needle) {
    if (!hay || !needle || !*needle) return 0;
    size_t nl = strlen(needle);
    for (const char* p = hay; *p; p++) {
        size_t i = 0;
        while (i < nl && p[i] && tolower((unsigned char)p[i]) == tolower((unsigned char)needle[i])) i++;
        if (i == nl) return 1;
    }
    return 0;
}

static int detect_bluetooth_name(const char* name) {
    return str_contains_ci(name, "bluetooth") ||
           str_contains_ci(name, "hands-free") ||
           str_contains_ci(name, "hfp") ||
           str_contains_ci(name, "ag audio") ||
           str_contains_ci(name, "airpods") ||
           str_contains_ci(name, "buds") ||
           str_contains_ci(name, "bose") ||
           str_contains_ci(name, "wh-1000") ||
           str_contains_ci(name, "wf-1000");
}

static void wchar_to_utf8(const WCHAR* ws, char* out, int cap) {
    if (!ws || !out || cap <= 0) return;
    int n = WideCharToMultiByte(CP_UTF8, 0, ws, -1, out, cap, NULL, NULL);
    if (n <= 0) out[0] = '\0';
}

/* Read all capture endpoints before toggling. A partial list must never
   turn a mute request into an unmute. Return 0 live, 1 muted, 2 mixed. */
int32_t hush_mic_mute(int32_t toggle) {
    HRESULT init = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    IMMDeviceEnumerator *en = NULL;
    IMMDeviceCollection *inputs = NULL;
    IAudioEndpointVolume **volumes = NULL;
    UINT count = 0, muted = 0;
    int failed = 0, result = -1;
    if (FAILED(CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                                &IID_IMMDeviceEnumerator, (void**)&en))) goto done;
    if (FAILED(IMMDeviceEnumerator_EnumAudioEndpoints(en, eCapture, DEVICE_STATE_ACTIVE, &inputs)) ||
        FAILED(IMMDeviceCollection_GetCount(inputs, &count)) || !count) goto done;
    volumes = calloc(count, sizeof(*volumes));
    if (!volumes) goto done;
    for (UINT i = 0; i < count; ++i) {
        IMMDevice *dev = NULL;
        BOOL state = FALSE;
        if (SUCCEEDED(IMMDeviceCollection_Item(inputs, i, &dev))) {
            IMMDevice_Activate(dev, &IID_IAudioEndpointVolume, CLSCTX_ALL, NULL, (void**)&volumes[i]);
            IMMDevice_Release(dev);
        }
        if (!volumes[i] || FAILED(IAudioEndpointVolume_GetMute(volumes[i], &state))) failed = 1;
        else if (state) muted++;
    }
    if (toggle) {
        BOOL target = muted != count;
        for (UINT i = 0; i < count; ++i) {
            BOOL actual = FALSE;
            if (!volumes[i] || FAILED(IAudioEndpointVolume_SetMute(volumes[i], target, NULL)) ||
                FAILED(IAudioEndpointVolume_GetMute(volumes[i], &actual)) || actual != target) failed = 1;
        }
        result = target;
    } else {
        result = muted == count ? 1 : (muted ? 2 : 0);
    }
    if (failed) result = -2;
done:
    if (volumes) {
        for (UINT i = 0; i < count; ++i)
            if (volumes[i]) IAudioEndpointVolume_Release(volumes[i]);
        free(volumes);
    }
    if (inputs) IMMDeviceCollection_Release(inputs);
    if (en) IMMDeviceEnumerator_Release(en);
    if (SUCCEEDED(init)) CoUninitialize();
    return result;
}

int32_t hush_audio_refresh_devices(void) {
    ensure_audio_init();
    HRESULT hr_com = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    int should_uninit = SUCCEEDED(hr_com);

    g_dev_count = 0;
    IMMDeviceEnumerator* enumerator = NULL;
    HRESULT hr = CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                                  &IID_IMMDeviceEnumerator, (void**)&enumerator);
    if (SUCCEEDED(hr) && enumerator) {
        WCHAR default_id[256] = {0};
        IMMDevice* def_dev = NULL;
        if (SUCCEEDED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(enumerator, eCapture, eConsole, &def_dev)) && def_dev) {
            LPWSTR did = NULL;
            if (SUCCEEDED(IMMDevice_GetId(def_dev, &did)) && did) {
                wcsncpy(default_id, did, 255);
                CoTaskMemFree(did);
            }
            IMMDevice_Release(def_dev);
        }

        IMMDeviceCollection* col = NULL;
        if (SUCCEEDED(IMMDeviceEnumerator_EnumAudioEndpoints(enumerator, eCapture, DEVICE_STATE_ACTIVE, &col)) && col) {
            UINT count = 0;
            IMMDeviceCollection_GetCount(col, &count);
            for (UINT i = 0; i < count && g_dev_count < MAX_AUDIO_DEVICES; i++) {
                IMMDevice* dev = NULL;
                if (FAILED(IMMDeviceCollection_Item(col, i, &dev)) || !dev) continue;

                LPWSTR id = NULL;
                IPropertyStore* props = NULL;
                char name[256] = "Microphone";
                if (SUCCEEDED(IMMDevice_GetId(dev, &id)) && id) {
                    if (SUCCEEDED(IMMDevice_OpenPropertyStore(dev, STGM_READ, &props)) && props) {
                        PROPVARIANT pv;
                        PropVariantInit(&pv);
                        if (SUCCEEDED(IPropertyStore_GetValue(props, &PKEY_Device_FriendlyName, &pv)) &&
                            pv.vt == VT_LPWSTR && pv.pwszVal) {
                            wchar_to_utf8(pv.pwszVal, name, sizeof(name));
                        }
                        PropVariantClear(&pv);
                        IPropertyStore_Release(props);
                    }
                    AudioDevEntry* e = &g_devs[g_dev_count++];
                    snprintf(e->name, sizeof(e->name), "%s", name);
                    wcsncpy(e->id, id, 255);
                    e->id[255] = 0;
                    e->flags = 0;
                    if (default_id[0] && wcscmp(id, default_id) == 0) e->flags |= 1;
                    if (detect_bluetooth_name(name)) e->flags |= 2;
                    CoTaskMemFree(id);
                }
                IMMDevice_Release(dev);
            }
            IMMDeviceCollection_Release(col);
        }
        IMMDeviceEnumerator_Release(enumerator);
    }

    if (should_uninit) CoUninitialize();
    return g_dev_count;
}

int32_t hush_audio_device_count(void) {
    return g_dev_count;
}

int32_t hush_audio_device_name(int32_t idx, char* out_buf, uint64_t out_cap) {
    if (idx < 0 || idx >= g_dev_count || !out_buf || out_cap == 0) return 0;
    size_t n = strlen(g_devs[idx].name);
    if (n >= out_cap) n = out_cap - 1;
    memcpy(out_buf, g_devs[idx].name, n);
    out_buf[n] = '\0';
    return (int32_t)n;
}

int32_t hush_audio_device_flags(int32_t idx) {
    if (idx < 0 || idx >= g_dev_count) return 0;
    return g_devs[idx].flags;
}

/* ---- Other Audio Management (Off=0, Duck=1, Mute=2, Pause=3) ---- */
static void send_media_play_pause(void) {
    INPUT in[2];
    memset(in, 0, sizeof(in));
    in[0].type = INPUT_KEYBOARD;
    in[0].ki.wVk = VK_MEDIA_PLAY_PAUSE;
    in[1].type = INPUT_KEYBOARD;
    in[1].ki.wVk = VK_MEDIA_PLAY_PAUSE;
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    SendInput(2, in, sizeof(INPUT));
}

static void engage_other_audio(int32_t mode) {
    EnterCriticalSection(&g_duck_cs);
    if (InterlockedCompareExchange(&g_stop_req, 0, 0) || mode <= 0) {
        LeaveCriticalSection(&g_duck_cs);
        return;
    }
    g_active_other_mode = mode;
    g_we_muted = 0;
    g_we_paused = 0;
    g_ducked_count = 0;

    IMMDeviceEnumerator* en = NULL;
    if (FAILED(CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                                &IID_IMMDeviceEnumerator, (void**)&en)) || !en) {
        LeaveCriticalSection(&g_duck_cs);
        return;
    }
    IMMDevice* render = NULL;
    if (SUCCEEDED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(en, eRender, eConsole, &render)) && render) {
        if (mode == 1 || mode == 2 || mode == 3) {
            /* Duck, Mute (per-session so Hush's own chimes stay audible!), or Pause active non-Hush sessions */
            IAudioSessionManager2* mgr = NULL;
            if (SUCCEEDED(IMMDevice_Activate(render, &IID_IAudioSessionManager2, CLSCTX_ALL, NULL, (void**)&mgr)) && mgr) {
                IAudioSessionEnumerator* senum = NULL;
                if (SUCCEEDED(IAudioSessionManager2_GetSessionEnumerator(mgr, &senum)) && senum) {
                    int count = 0;
                    DWORD my_pid = GetCurrentProcessId();
                    int any_active = 0;
                    IAudioSessionEnumerator_GetCount(senum, &count);
                    for (int i = 0; i < count; i++) {
                        IAudioSessionControl* ctrl = NULL;
                        if (FAILED(IAudioSessionEnumerator_GetSession(senum, i, &ctrl)) || !ctrl) continue;
                        AudioSessionState st = AudioSessionStateInactive;
                        IAudioSessionControl_GetState(ctrl, &st);
                        IAudioSessionControl2* ctrl2 = NULL;
                        DWORD pid = 0;
                        if (SUCCEEDED(IAudioSessionControl_QueryInterface(ctrl, &IID_IAudioSessionControl2, (void**)&ctrl2)) && ctrl2) {
                            IAudioSessionControl2_GetProcessId(ctrl2, &pid);
                            IAudioSessionControl2_Release(ctrl2);
                        }
                        if (st == AudioSessionStateActive && pid != my_pid) {
                            any_active = 1;
                            if (mode == 1 && g_ducked_count < MAX_DUCKED) {
                                ISimpleAudioVolume* sv = NULL;
                                if (SUCCEEDED(IAudioSessionControl_QueryInterface(ctrl, &IID_ISimpleAudioVolume, (void**)&sv)) && sv) {
                                    float orig = 1.0f;
                                    if (SUCCEEDED(ISimpleAudioVolume_GetMasterVolume(sv, &orig)) && orig > 0.18f) {
                                        ISimpleAudioVolume_SetMasterVolume(sv, orig * 0.15f, NULL);
                                        g_ducked[g_ducked_count].vol = sv;
                                        g_ducked[g_ducked_count].orig_volume = orig;
                                        g_ducked[g_ducked_count].muted_only = 0;
                                        g_ducked_count++;
                                    } else {
                                        ISimpleAudioVolume_Release(sv);
                                    }
                                }
                            } else if (mode == 2 && g_ducked_count < MAX_DUCKED) {
                                ISimpleAudioVolume* sv = NULL;
                                if (SUCCEEDED(IAudioSessionControl_QueryInterface(ctrl, &IID_ISimpleAudioVolume, (void**)&sv)) && sv) {
                                    BOOL was_muted = FALSE;
                                    if (SUCCEEDED(ISimpleAudioVolume_GetMute(sv, &was_muted)) && !was_muted) {
                                        ISimpleAudioVolume_SetMute(sv, TRUE, NULL);
                                        g_ducked[g_ducked_count].vol = sv;
                                        g_ducked[g_ducked_count].orig_volume = 1.0f;
                                        g_ducked[g_ducked_count].muted_only = 1;
                                        g_ducked_count++;
                                    } else {
                                        ISimpleAudioVolume_Release(sv);
                                    }
                                }
                            }
                        }
                        IAudioSessionControl_Release(ctrl);
                    }
                    if (mode == 3 && any_active) {
                        send_media_play_pause();
                        g_we_paused = 1;
                    }
                    IAudioSessionEnumerator_Release(senum);
                }
                IAudioSessionManager2_Release(mgr);
            }
        }
        IMMDevice_Release(render);
    }
    IMMDeviceEnumerator_Release(en);
    LeaveCriticalSection(&g_duck_cs);
}

static DWORD WINAPI engage_other_audio_worker(LPVOID param) {
    int32_t mode = (int32_t)(intptr_t)param;
    HRESULT hr = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    engage_other_audio(mode);
    if (SUCCEEDED(hr)) CoUninitialize();
    return 0;
}

static void release_other_audio(void) {
    EnterCriticalSection(&g_duck_cs);
    if (g_we_muted) {
        IMMDeviceEnumerator* en = NULL;
        if (SUCCEEDED(CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                                       &IID_IMMDeviceEnumerator, (void**)&en)) && en) {
            IMMDevice* render = NULL;
            if (SUCCEEDED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(en, eRender, eConsole, &render)) && render) {
                IAudioEndpointVolume* epv = NULL;
                if (SUCCEEDED(IMMDevice_Activate(render, &IID_IAudioEndpointVolume, CLSCTX_ALL, NULL, (void**)&epv)) && epv) {
                    IAudioEndpointVolume_SetMute(epv, FALSE, NULL);
                    IAudioEndpointVolume_Release(epv);
                }
                IMMDevice_Release(render);
            }
            IMMDeviceEnumerator_Release(en);
        }
        g_we_muted = 0;
    }
    for (int i = 0; i < g_ducked_count; i++) {
        if (g_ducked[i].vol) {
            if (g_ducked[i].muted_only) {
                ISimpleAudioVolume_SetMute(g_ducked[i].vol, FALSE, NULL);
            } else {
                ISimpleAudioVolume_SetMasterVolume(g_ducked[i].vol, g_ducked[i].orig_volume, NULL);
            }
            ISimpleAudioVolume_Release(g_ducked[i].vol);
            g_ducked[i].vol = NULL;
        }
    }
    g_ducked_count = 0;
    if (g_we_paused) {
        send_media_play_pause();
        g_we_paused = 0;
    }
    g_active_other_mode = 0;
    LeaveCriticalSection(&g_duck_cs);
}

static DWORD WINAPI release_other_audio_worker(LPVOID param) {
    (void)param;
    HRESULT hr = CoInitializeEx(NULL, COINIT_MULTITHREADED);
    release_other_audio();
    if (SUCCEEDED(hr)) CoUninitialize();
    return 0;
}

typedef struct {
    char    preferred[256];
    int32_t avoid_bluetooth;
    int32_t other_audio_mode;
} CaptureStartArgs;

static void append_preroll_samples(const float* samples, int32_t n) {
    if (n <= 0) return;
    EnterCriticalSection(&g_pcm_cs);
    for (int32_t i = 0; i < n; i++) {
        g_preroll[g_preroll_pos] = samples[i];
        g_preroll_pos = (g_preroll_pos + 1) % PREROLL_CAP;
        if (g_preroll_len < PREROLL_CAP) g_preroll_len++;
    }
    LeaveCriticalSection(&g_pcm_cs);
}

static void append_pcm_samples(const float* samples, int32_t n) {
    if (n <= 0) return;
    EnterCriticalSection(&g_pcm_cs);
    if (g_pcm_len + n > MAX_PCM_SAMPLES) {
        n = MAX_PCM_SAMPLES - g_pcm_len;
    }
    if (n > 0) {
        if (g_pcm_len + n > g_pcm_cap) {
            int32_t new_cap = g_pcm_cap == 0 ? (TARGET_SR * 15) : g_pcm_cap * 2;
            while (new_cap < g_pcm_len + n) new_cap *= 2;
            if (new_cap > MAX_PCM_SAMPLES) new_cap = MAX_PCM_SAMPLES;
            float* nb = (float*)realloc(g_pcm_buf, (size_t)new_cap * sizeof(float));
            if (nb) {
                g_pcm_buf = nb;
                g_pcm_cap = new_cap;
            }
        }
        if (g_pcm_buf && g_pcm_len + n <= g_pcm_cap) {
            memcpy(g_pcm_buf + g_pcm_len, samples, (size_t)n * sizeof(float));
            g_pcm_len += n;
        }
    }
    LeaveCriticalSection(&g_pcm_cs);
}

/* ---- Studio-Grade 16 kHz Speech FFT & Mel-Filterbank Analyzer ---- */
#define FFT_N             512
#define FFT_HALF          (FFT_N / 2)
#define FFT_HOP           128   /* 8 ms hop @ 16 kHz = 125 Hz analysis rate */
#define MEL_BANDS         24

static float   g_ring[FFT_N];
static int32_t g_ring_pos = 0;
static int32_t g_hop_acc  = 0;
static float   g_hp_prev_x = 0.0f;
static float   g_hp_prev_y = 0.0f;
static float   g_noise_floor = 0.0045f;
static float   g_speech_peak = 0.10f;
static float   g_mel_env[MEL_BANDS];
static float   g_hann[FFT_N];
static int32_t g_mel_bin_lo[MEL_BANDS];
static int32_t g_mel_bin_mid[MEL_BANDS];
static int32_t g_mel_bin_hi[MEL_BANDS];
static float   g_mel_tilt[MEL_BANDS];
static int32_t g_dsp_tables_ready = 0;

static float hz_to_mel(float hz) {
    return 2595.0f * log10f(1.0f + hz / 700.0f);
}

static float mel_to_hz(float mel) {
    return 700.0f * (powf(10.0f, mel / 2595.0f) - 1.0f);
}

static void init_dsp_tables(void) {
    if (g_dsp_tables_ready) return;
    const float two_pi = 6.28318530718f;
    for (int i = 0; i < FFT_N; i++) {
        g_hann[i] = 0.5f * (1.0f - cosf(two_pi * (float)i / (float)(FFT_N - 1)));
    }
    /* 24 Mel-spaced vocal bands spanning 90 Hz (male F0) to 7500 Hz (crisp fricatives) */
    float m_lo = hz_to_mel(90.0f);
    float m_hi = hz_to_mel(7500.0f);
    float pts[MEL_BANDS + 2];
    for (int i = 0; i < MEL_BANDS + 2; i++) {
        float m = m_lo + (m_hi - m_lo) * ((float)i / (float)(MEL_BANDS + 1));
        pts[i] = mel_to_hz(m);
    }
    const float bin_hz = (float)TARGET_SR / (float)FFT_N; /* 31.25 Hz/bin */
    for (int k = 0; k < MEL_BANDS; k++) {
        int b0 = (int)floorf(pts[k] / bin_hz);
        int b1 = (int)floorf(pts[k + 1] / bin_hz + 0.5f);
        int b2 = (int)ceilf(pts[k + 2] / bin_hz);
        if (b0 < 1) b0 = 1;
        if (b1 <= b0) b1 = b0 + 1;
        if (b2 <= b1) b2 = b1 + 1;
        if (b2 >= FFT_HALF) b2 = FFT_HALF - 1;
        if (b1 >= b2) b1 = b2 - 1;
        if (b0 >= b1) b0 = b1 - 1;
        g_mel_bin_lo[k]  = b0;
        g_mel_bin_mid[k] = b1;
        g_mel_bin_hi[k]  = b2;
        /* Perceptual speech pre-emphasis (+3 dB/oct tilt + gentle 1.5-4 kHz presence) */
        float fc = pts[k + 1];
        float tilt = sqrtf(fmaxf(fc, 150.0f) / 380.0f);
        if (tilt < 0.85f) tilt = 0.85f;
        if (tilt > 2.55f) tilt = 2.55f;
        g_mel_tilt[k] = tilt;
    }
    g_dsp_tables_ready = 1;
}

static void reset_dsp_state(void) {
    init_dsp_tables();
    memset(g_ring, 0, sizeof(g_ring));
    memset(g_mel_env, 0, sizeof(g_mel_env));
    g_ring_pos = 0;
    g_hop_acc = 0;
    g_hp_prev_x = 0.0f;
    g_hp_prev_y = 0.0f;
    g_noise_floor = 0.0045f;
    g_speech_peak = 0.10f;
}

/* In-place Radix-2 Cooley-Tukey FFT (N = 512) */
static void fft_radix2(float* re, float* im, int n) {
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

static float clamp01_f(float x) {
    return x < 0.0f ? 0.0f : (x > 1.0f ? 1.0f : x);
}

static void analyze_fft_frame(void) {
    float re[FFT_N];
    float im[FFT_N];

    /* 1. Copy ring buffer chronologically, apply Hann window, compute recent 16ms RMS */
    double recent_sq = 0.0;
    const int rms_win = 256;
    for (int i = 0; i < FFT_N; i++) {
        int idx = (g_ring_pos + i) & (FFT_N - 1);
        float s = g_ring[idx];
        re[i] = s * g_hann[i];
        im[i] = 0.0f;
        if (i >= FFT_N - rms_win) {
            recent_sq += (double)s * (double)s;
        }
    }
    float rms = (float)sqrt(recent_sq / (double)rms_win);

    /* 2. Adaptive ambient noise floor + soft automatic speech gain normalization */
    if (rms < g_noise_floor) {
        g_noise_floor = g_noise_floor * 0.94f + rms * 0.06f;
    } else if (rms < g_noise_floor * 1.45f) {
        g_noise_floor = g_noise_floor * 0.985f + rms * 0.015f;
    }
    if (g_noise_floor < 0.0020f) g_noise_floor = 0.0020f;
    if (g_noise_floor > 0.0260f) g_noise_floor = 0.0260f;

    /* Smooth soft-knee noise gate */
    float gate_lo = g_noise_floor * 1.25f;
    float gate_knee = fmaxf(0.0025f, g_noise_floor * 0.75f);
    float eff_rms = 0.0f;
    if (rms > gate_lo) {
        float over = rms - gate_lo;
        float k = clamp01_f(over / gate_knee);
        eff_rms = over * (k * k * (3.0f - 2.0f * k));
    }

    if (eff_rms > g_speech_peak) {
        g_speech_peak = g_speech_peak * 0.80f + eff_rms * 0.20f;
    } else {
        g_speech_peak = g_speech_peak * 0.9965f;
    }
    if (g_speech_peak < 0.070f) g_speech_peak = 0.070f;
    if (g_speech_peak > 0.550f) g_speech_peak = 0.550f;

    /* Perceptual dBFS loudness curve (-36 dB .. 0 dB -> 0 .. 1) */
    float norm_lvl = 0.0f;
    if (eff_rms > 1e-5f) {
        float ratio = eff_rms / g_speech_peak;
        float db = 20.0f * log10f(ratio + 1e-5f);
        float u = clamp01_f((db + 36.0f) / 36.0f);
        norm_lvl = powf(u, 0.88f);
    }

    /* Asymmetric ballistics at 125 Hz (~16 ms crisp attack, ~85 ms weighted release) */
    if (norm_lvl > g_live_level) {
        g_live_level = g_live_level * 0.58f + norm_lvl * 0.42f;
    } else {
        g_live_level = g_live_level * 0.905f + norm_lvl * 0.095f;
    }
    if (g_live_level < 0.002f) g_live_level = 0.0f;

    /* 3. Compute 512-pt FFT & extract 24 perceptual Mel vocal filterbank bands */
    fft_radix2(re, im, FFT_N);

    float mag[FFT_HALF];
    const float inv_norm = 2.0f / (float)FFT_N;
    for (int b = 1; b < FFT_HALF; b++) {
        mag[b] = sqrtf(re[b] * re[b] + im[b] * im[b]) * inv_norm;
    }
    mag[0] = 0.0f;

    float voice_gate = clamp01_f(norm_lvl * 2.4f);
    for (int k = 0; k < MEL_BANDS; k++) {
        int b0 = g_mel_bin_lo[k];
        int b1 = g_mel_bin_mid[k];
        int b2 = g_mel_bin_hi[k];
        float acc = 0.0f;
        float wsum = 0.0f;
        for (int b = b0; b <= b2; b++) {
            float w = 1.0f;
            if (b < b1) {
                w = (float)(b - b0 + 1) / (float)(b1 - b0 + 1);
            } else if (b > b1) {
                w = (float)(b2 - b + 1) / (float)(b2 - b1 + 1);
            }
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
            float bu = clamp01_f((bdb + 34.0f) / 34.0f);
            val = powf(bu, 0.90f) * voice_gate;
        }
        if (val > g_mel_env[k]) {
            g_mel_env[k] = g_mel_env[k] * 0.54f + val * 0.46f;
        } else {
            g_mel_env[k] = g_mel_env[k] * 0.89f + val * 0.11f;
        }
        if (g_mel_env[k] < 0.002f) g_mel_env[k] = 0.0f;
    }

    /* 4. Map 24 Mel bands symmetrically onto 43 bars:
     *    Center = warm fundamental & F1 (90-650 Hz),
     *    Mid    = F2 vowels (650-2400 Hz),
     *    Outer  = F3 & crisp consonants/fricatives (2400-7500 Hz).
     *    Subtle ±0.45-band phase offset between left/right wings keeps motion organic. */
    float tmp[BAR_COUNT];
    for (int b = 0; b < BAR_COUNT; b++) {
        float u = (float)b / (float)(BAR_COUNT - 1);
        float d = fabsf(u - 0.5f) * 2.0f;
        float side_shift = (u < 0.5f) ? 0.0f : 0.45f;
        float pos = d * (float)(MEL_BANDS - 2) + side_shift;
        if (pos < 0.0f) pos = 0.0f;
        if (pos > (float)(MEL_BANDS - 1)) pos = (float)(MEL_BANDS - 1);
        int i0 = (int)pos;
        int i1 = (i0 + 1 < MEL_BANDS) ? (i0 + 1) : (MEL_BANDS - 1);
        float frac = pos - (float)i0;
        float mel_val = g_mel_env[i0] * (1.0f - frac) + g_mel_env[i1] * frac;
        tmp[b] = clamp01_f(mel_val * 0.90f + g_live_level * 0.14f * (1.0f - d * 0.45f));
    }

    EnterCriticalSection(&g_pcm_cs);
    for (int b = 0; b < BAR_COUNT; b++) {
        float l = tmp[b > 0 ? b - 1 : 0];
        float c = tmp[b];
        float r = tmp[b + 1 < BAR_COUNT ? b + 1 : BAR_COUNT - 1];
        /* Light spatial smoothing preserves sharp formant peaks */
        float s = l * 0.12f + c * 0.76f + r * 0.12f;
        g_bars[b] = s;
    }
    LeaveCriticalSection(&g_pcm_cs);
}

static void update_visual_bars_16k(const float* pcm16k, int32_t n) {
    if (n <= 0) return;
    init_dsp_tables();
    /* 1-pole high-pass (~75 Hz @ 16 kHz) removes DC bias and 50/60 Hz mains/desk rumble */
    const float hp_alpha = 0.971f;
    for (int32_t i = 0; i < n; i++) {
        float x = pcm16k[i];
        float y = hp_alpha * (g_hp_prev_y + x - g_hp_prev_x);
        g_hp_prev_x = x;
        g_hp_prev_y = y;

        g_ring[g_ring_pos] = y;
        g_ring_pos = (g_ring_pos + 1) & (FFT_N - 1);
        g_hop_acc++;
        if (g_hop_acc >= FFT_HOP) {
            g_hop_acc = 0;
            analyze_fft_frame();
        }
    }
}

static IMMDevice* pick_capture_device(IMMDeviceEnumerator* en, const char* preferred, int32_t avoid_bt) {
    if (g_dev_count == 0) {
        /* populate quickly without nested CoUninit */
    }
    /* 1. Explicit preferred name */
    if (preferred && preferred[0]) {
        for (int i = 0; i < g_dev_count; i++) {
            if (strcmp(g_devs[i].name, preferred) == 0) {
                IMMDevice* d = NULL;
                if (SUCCEEDED(IMMDeviceEnumerator_GetDevice(en, g_devs[i].id, &d)) && d) return d;
            }
        }
    }
    /* 2. Default device — unless avoid_bluetooth is on and default is Bluetooth */
    IMMDevice* def_dev = NULL;
    if (SUCCEEDED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(en, eCapture, eConsole, &def_dev)) && def_dev) {
        if (!avoid_bt) return def_dev;
        /* Check if default is Bluetooth */
        int def_is_bt = 0;
        LPWSTR did = NULL;
        if (SUCCEEDED(IMMDevice_GetId(def_dev, &did)) && did) {
            for (int i = 0; i < g_dev_count; i++) {
                if (wcscmp(g_devs[i].id, did) == 0 && (g_devs[i].flags & 2)) {
                    def_is_bt = 1;
                    break;
                }
            }
            CoTaskMemFree(did);
        }
        if (!def_is_bt) return def_dev;
        /* Try to pick first non-Bluetooth active microphone */
        for (int i = 0; i < g_dev_count; i++) {
            if ((g_devs[i].flags & 2) == 0) {
                IMMDevice* non_bt = NULL;
                if (SUCCEEDED(IMMDeviceEnumerator_GetDevice(en, g_devs[i].id, &non_bt)) && non_bt) {
                    IMMDevice_Release(def_dev);
                    return non_bt;
                }
            }
        }
        return def_dev;
    }
    return NULL;
}

/* An already open WASAPI client stays bound to its old endpoint when the
   Windows default changes. Switch between utterances, never mid-dictation. */
static int default_changed(IMMDeviceEnumerator *en, IMMDevice *current) {
    IMMDevice *next = NULL;
    LPWSTR a = NULL, b = NULL;
    int changed = 0;
    if (SUCCEEDED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(en, eCapture, eConsole, &next)) && next) {
        if (SUCCEEDED(IMMDevice_GetId(current, &a)) && SUCCEEDED(IMMDevice_GetId(next, &b)))
            changed = _wcsicmp(a, b) != 0;
        CoTaskMemFree(a);
        CoTaskMemFree(b);
        IMMDevice_Release(next);
    }
    return changed;
}

static DWORD WINAPI capture_thread_main(LPVOID param) {
    (void)param;
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    HRESULT hr_com = CoInitializeEx(NULL, COINIT_MULTITHREADED);

    while (!InterlockedCompareExchange(&g_warm_shutdown, 0, 0)) {
        char pref[256];
        int32_t avoid_bt = 1;
        EnterCriticalSection(&g_cap_cs);
        snprintf(pref, sizeof(pref), "%s", g_warm_pref);
        avoid_bt = g_warm_avoid_bt;
        InterlockedExchange(&g_warm_reopen, 0);
        LeaveCriticalSection(&g_cap_cs);

        if (g_dev_count == 0 && (pref[0] != '\0' || avoid_bt)) {
            hush_audio_refresh_devices();
        }

        IMMDeviceEnumerator* en = NULL;
        IMMDevice* dev = NULL;
        IAudioClient* client = NULL;
        IAudioCaptureClient* cap = NULL;
        WAVEFORMATEX* wf = NULL;

        if (SUCCEEDED(CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                                       &IID_IMMDeviceEnumerator, (void**)&en)) && en) {
            dev = pick_capture_device(en, pref, avoid_bt);
            if (dev && SUCCEEDED(IMMDevice_Activate(dev, &IID_IAudioClient, CLSCTX_ALL, NULL, (void**)&client)) && client) {
                if (SUCCEEDED(IAudioClient_GetMixFormat(client, &wf)) && wf) {
                    REFERENCE_TIME hns_dur = 2000000; /* 200 ms buffer */
                    if (SUCCEEDED(IAudioClient_Initialize(client, AUDCLNT_SHAREMODE_SHARED, 0, hns_dur, 0, wf, NULL))) {
                        if (SUCCEEDED(IAudioClient_GetService(client, &IID_IAudioCaptureClient, (void**)&cap)) && cap) {
                            if (SUCCEEDED(IAudioClient_Start(client))) {
                                int channels = wf->nChannels > 0 ? wf->nChannels : 1;
                                int src_sr   = (int)wf->nSamplesPerSec;
                                int is_float = (wf->wFormatTag == WAVE_FORMAT_IEEE_FLOAT);
                                static const GUID HUSH_SUBTYPE_IEEE_FLOAT = {
                                    0x00000003, 0x0000, 0x0010,
                                    { 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71 }
                                };
                                if (wf->wFormatTag == WAVE_FORMAT_EXTENSIBLE && wf->cbSize >= 22) {
                                    const WAVEFORMATEXTENSIBLE* ex = (const WAVEFORMATEXTENSIBLE*)wf;
                                    is_float = IsEqualGUID(&ex->SubFormat, &HUSH_SUBTYPE_IEEE_FLOAT);
                                }
                                int bps = wf->wBitsPerSample;

                                double ratio = (double)src_sr / (double)TARGET_SR;
                                double phase = 0.0;
                                float  prev_sample = 0.0f;
                                ULONGLONG next_check = GetTickCount64() + 1000;
                                float  mono_tmp[4096];
                                float  resamp_tmp[4096];

                                while (!InterlockedCompareExchange(&g_warm_shutdown, 0, 0) &&
                                       !InterlockedCompareExchange(&g_warm_reopen, 0, 0)) {
                                    int rec = (int)InterlockedCompareExchange(&g_capturing, 0, 0);
                                    if (!rec && !pref[0] && !avoid_bt && GetTickCount64() >= next_check) {
                                        next_check = GetTickCount64() + 1000;
                                        if (default_changed(en, dev)) break;
                                    }
                                    UINT32 pkt_len = 0;
                                    if (FAILED(IAudioCaptureClient_GetNextPacketSize(cap, &pkt_len))) break;
                                    if (pkt_len == 0) {
                                        Sleep(rec ? 5 : 14);
                                        continue;
                                    }
                                    while (pkt_len > 0) {
                                        BYTE* data = NULL;
                                        UINT32 num_frames = 0;
                                        DWORD flags = 0;
                                        if (FAILED(IAudioCaptureClient_GetBuffer(cap, &data, &num_frames, &flags, NULL, NULL))) break;

                                        rec = (int)InterlockedCompareExchange(&g_capturing, 0, 0);
                                        UINT32 offset = 0;
                                        while (offset < num_frames) {
                                            UINT32 chunk = num_frames - offset;
                                            if (chunk > 4096) chunk = 4096;

                                            if (flags & AUDCLNT_BUFFERFLAGS_SILENT) {
                                                memset(mono_tmp, 0, chunk * sizeof(float));
                                            } else {
                                                for (UINT32 f = 0; f < chunk; f++) {
                                                    float acc = 0.0f;
                                                    UINT32 fi = offset + f;
                                                    for (int ch = 0; ch < channels; ch++) {
                                                        float s = 0.0f;
                                                        if (is_float && bps == 32) {
                                                            s = ((const float*)data)[fi * (UINT32)channels + (UINT32)ch];
                                                        } else if (!is_float && bps == 16) {
                                                            s = (float)((const int16_t*)data)[fi * (UINT32)channels + (UINT32)ch] / 32768.0f;
                                                        } else if (!is_float && bps == 32) {
                                                            s = (float)((const int32_t*)data)[fi * (UINT32)channels + (UINT32)ch] / 2147483648.0f;
                                                        }
                                                        acc += s;
                                                    }
                                                    mono_tmp[f] = acc / (float)channels;
                                                }
                                            }

                                            if (src_sr == TARGET_SR) {
                                                if (rec) {
                                                    update_visual_bars_16k(mono_tmp, (int32_t)chunk);
                                                    append_pcm_samples(mono_tmp, (int32_t)chunk);
                                                } else {
                                                    append_preroll_samples(mono_tmp, (int32_t)chunk);
                                                }
                                            } else {
                                                int32_t out_n = 0;
                                                while (phase < (double)chunk && out_n < 4096) {
                                                    int idx = (int)phase;
                                                    float frac = (float)(phase - (double)idx);
                                                    float s0 = (idx == 0) ? prev_sample : mono_tmp[idx - 1];
                                                    float s1 = mono_tmp[idx];
                                                    resamp_tmp[out_n++] = s0 + (s1 - s0) * frac;
                                                    phase += ratio;
                                                }
                                                phase -= (double)chunk;
                                                if (chunk > 0) prev_sample = mono_tmp[chunk - 1];
                                                if (rec) {
                                                    update_visual_bars_16k(resamp_tmp, out_n);
                                                    append_pcm_samples(resamp_tmp, out_n);
                                                } else {
                                                    append_preroll_samples(resamp_tmp, out_n);
                                                }
                                            }
                                            offset += chunk;
                                        }

                                        IAudioCaptureClient_ReleaseBuffer(cap, num_frames);
                                        if (FAILED(IAudioCaptureClient_GetNextPacketSize(cap, &pkt_len))) break;
                                    }
                                }

                                IAudioClient_Stop(client);
                            }
                            IAudioCaptureClient_Release(cap);
                        }
                    }
                    CoTaskMemFree(wf);
                }
                IAudioClient_Release(client);
            }
            if (dev) IMMDevice_Release(dev);
            IMMDeviceEnumerator_Release(en);
        }

        if (!InterlockedCompareExchange(&g_warm_shutdown, 0, 0) &&
            !InterlockedCompareExchange(&g_warm_reopen, 0, 0)) {
            Sleep(120);
        }
    }

    if (SUCCEEDED(hr_com)) CoUninitialize();
    return 0;
}

static void ensure_warm_capture_locked(const char* preferred_name, int32_t avoid_bluetooth) {
    char next_pref[256];
    if (preferred_name && preferred_name[0]) {
        snprintf(next_pref, sizeof(next_pref), "%s", preferred_name);
    } else {
        next_pref[0] = '\0';
    }
    int changed = (strcmp(g_warm_pref, next_pref) != 0) || (g_warm_avoid_bt != avoid_bluetooth);
    if (changed) {
        snprintf(g_warm_pref, sizeof(g_warm_pref), "%s", next_pref);
        g_warm_avoid_bt = avoid_bluetooth;
        if (g_cap_thread) {
            InterlockedExchange(&g_warm_reopen, 1);
        }
    }
    if (!g_cap_thread) {
        InterlockedExchange(&g_warm_shutdown, 0);
        InterlockedExchange(&g_warm_reopen, 0);
        g_cap_thread = CreateThread(NULL, 0, capture_thread_main, NULL, 0, NULL);
    }
}

void hush_audio_warmup(const char* preferred_name, int32_t avoid_bluetooth) {
    ensure_audio_init();
    EnterCriticalSection(&g_cap_cs);
    ensure_warm_capture_locked(preferred_name, avoid_bluetooth);
    LeaveCriticalSection(&g_cap_cs);
}

int32_t hush_audio_start_capture(const char* preferred_name, int32_t avoid_bluetooth, int32_t other_audio_mode) {
    ensure_audio_init();
    EnterCriticalSection(&g_cap_cs);
    ensure_warm_capture_locked(preferred_name, avoid_bluetooth);
    if (!g_cap_thread) {
        LeaveCriticalSection(&g_cap_cs);
        return 0;
    }
    if (InterlockedCompareExchange(&g_capturing, 0, 0) != 0) {
        LeaveCriticalSection(&g_cap_cs);
        return 1;
    }

    /* Seed the start of the recording with up to 120ms of warm pre-roll so the first syllable is never lost! */
    float seed[1920];
    int32_t seed_n = 0;
    EnterCriticalSection(&g_pcm_cs);
    g_pcm_len = 0;
    memset(g_bars, 0, sizeof(g_bars));
    int32_t take = g_preroll_len < 1920 ? g_preroll_len : 1920;
    if (take > 0) {
        int32_t start = (g_preroll_pos - take + PREROLL_CAP) % PREROLL_CAP;
        for (int32_t i = 0; i < take; i++) {
            seed[i] = g_preroll[(start + i) % PREROLL_CAP];
        }
        seed_n = take;
    }
    g_preroll_len = 0;
    g_preroll_pos = 0;
    LeaveCriticalSection(&g_pcm_cs);

    reset_dsp_state();
    g_live_level = 0.0f;
    if (seed_n > 0) {
        update_visual_bars_16k(seed, seed_n);
        append_pcm_samples(seed, seed_n);
    }

    InterlockedExchange(&g_stop_req, 0);
    InterlockedExchange(&g_capturing, 1);
    LeaveCriticalSection(&g_cap_cs);

    if (other_audio_mode > 0) {
        HANDLE th = CreateThread(NULL, 0, engage_other_audio_worker, (LPVOID)(intptr_t)other_audio_mode, 0, NULL);
        if (th) CloseHandle(th);
    }
    return 1;
}

int32_t hush_audio_stop_capture(void) {
    ensure_audio_init();
    EnterCriticalSection(&g_cap_cs);
    InterlockedExchange(&g_stop_req, 1);
    InterlockedExchange(&g_capturing, 0);
    LeaveCriticalSection(&g_cap_cs);

    g_live_level = 0.0f;
    EnterCriticalSection(&g_pcm_cs);
    memset(g_bars, 0, sizeof(g_bars));
    int32_t total = g_pcm_len;
    LeaveCriticalSection(&g_pcm_cs);

    HANDLE th = CreateThread(NULL, 0, release_other_audio_worker, NULL, 0, NULL);
    if (th) CloseHandle(th);
    return total;
}

int32_t hush_audio_is_capturing(void) {
    return (int32_t)InterlockedCompareExchange(&g_capturing, 0, 0);
}

float hush_audio_get_level(void) {
    return g_live_level;
}

int32_t hush_audio_get_bars(float* out_bars, uint64_t count) {
    ensure_audio_init();
    if (!out_bars || count <= 0) return 0;
    int32_t n = count < BAR_COUNT ? count : BAR_COUNT;
    EnterCriticalSection(&g_pcm_cs);
    memcpy(out_bars, g_bars, (size_t)n * sizeof(float));
    LeaveCriticalSection(&g_pcm_cs);
    return n;
}

uint64_t hush_audio_get_duration_ms(void) {
    ensure_audio_init();
    EnterCriticalSection(&g_pcm_cs);
    uint64_t ms = ((uint64_t)g_pcm_len * 1000ULL) / TARGET_SR;
    LeaveCriticalSection(&g_pcm_cs);
    return ms;
}

int32_t hush_audio_get_sample_count(void) {
    return g_pcm_len;
}

const float* hush_audio_borrow_pcm(int32_t* out_count) {
    ensure_audio_init();
    EnterCriticalSection(&g_pcm_cs);
    if (out_count) *out_count = g_pcm_len;
    return g_pcm_buf;
}

void hush_audio_unlock_pcm(void) {
    LeaveCriticalSection(&g_pcm_cs);
}

int32_t hush_audio_copy_pcm_range(int32_t offset, float* out_buf, int32_t max_count) {
    ensure_audio_init();
    if (!out_buf || max_count <= 0 || offset < 0) return 0;
    EnterCriticalSection(&g_pcm_cs);
    int32_t avail = (g_pcm_buf && offset < g_pcm_len) ? (g_pcm_len - offset) : 0;
    int32_t n = avail < max_count ? avail : max_count;
    if (n > 0) {
        memcpy(out_buf, g_pcm_buf + offset, (size_t)n * sizeof(float));
    }
    LeaveCriticalSection(&g_pcm_cs);
    return n;
}

static CRITICAL_SECTION g_chime_cs;
static volatile LONG    g_chime_cs_init = 0;
static volatile LONG    g_chime_gen = 0;
static uint8_t*         g_chime_mem = NULL;

typedef struct {
    char  path[MAX_PATH * 2];
    float volume;
    LONG  gen;
    int   control;
} ChimeJob;

static void write_u16_le(uint8_t* p, uint16_t v) {
    p[0] = (uint8_t)(v & 0xFF);
    p[1] = (uint8_t)((v >> 8) & 0xFF);
}
static void write_u32_le(uint8_t* p, uint32_t v) {
    p[0] = (uint8_t)(v & 0xFF);
    p[1] = (uint8_t)((v >> 8) & 0xFF);
    p[2] = (uint8_t)((v >> 16) & 0xFF);
    p[3] = (uint8_t)((v >> 24) & 0xFF);
}

/* Build a clean 44.1kHz mono PCM16 WAV buffer in memory for synthesized studio cues */
static uint8_t* build_synth_chime_wav(const char* name, float gain) {
    const uint32_t sr = 44100;
    int is_stop = (strstr(name, "_stop") != NULL);
    float dur = 0.14f;
    if (strncmp(name, "glass", 5) == 0) dur = 0.16f;
    else if (strncmp(name, "chime", 5) == 0) dur = 0.22f;
    else if (strncmp(name, "drop", 4) == 0) dur = 0.12f;
    else if (strncmp(name, "pulse", 5) == 0) dur = 0.11f;
    else if (strncmp(name, "whisper", 7) == 0) dur = 0.18f;

    uint32_t n = (uint32_t)(dur * (float)sr);
    uint32_t data_bytes = n * 2;
    uint8_t* wav = (uint8_t*)malloc(44 + data_bytes);
    if (!wav) return NULL;

    memcpy(wav + 0,  "RIFF", 4);
    write_u32_le(wav + 4, 36 + data_bytes);
    memcpy(wav + 8,  "WAVE", 4);
    memcpy(wav + 12, "fmt ", 4);
    write_u32_le(wav + 16, 16);
    write_u16_le(wav + 20, 1); /* PCM */
    write_u16_le(wav + 22, 1); /* mono */
    write_u32_le(wav + 24, sr);
    write_u32_le(wav + 28, sr * 2);
    write_u16_le(wav + 32, 2);
    write_u16_le(wav + 34, 16);
    memcpy(wav + 36, "data", 4);
    write_u32_le(wav + 40, data_bytes);

    int16_t* pcm = (int16_t*)(wav + 44);
    const float two_pi = 6.283185307f;
    float phase1 = 0.0f, phase2 = 0.0f;

    for (uint32_t i = 0; i < n; i++) {
        float t = (float)i / (float)sr;
        float u = (float)i / (float)n;
        float atk = (t < 0.005f) ? (t / 0.005f) : 1.0f;
        float rel = (u > 0.85f) ? ((1.0f - u) / 0.15f) : 1.0f;
        float s = 0.0f;

        if (strncmp(name, "glass", 5) == 0) {
            /* Crystalline liquid glass ping */
            float f1 = is_stop ? 784.0f : 1046.5f;
            float f2 = is_stop ? 1174.7f : 1568.0f;
            float env = atk * expf(-t * 24.0f) * rel;
            s = (0.72f * sinf(two_pi * f1 * t) + 0.28f * sinf(two_pi * f2 * t)) * env;
        } else if (strncmp(name, "drop", 4) == 0) {
            /* Organic water droplet pitch glide */
            float f0 = is_stop ? 860.0f : 520.0f;
            float f1 = is_stop ? 480.0f : 980.0f;
            float f = f0 + (f1 - f0) * (1.0f - expf(-t * 28.0f));
            phase1 += two_pi * f / (float)sr;
            float env = atk * expf(-t * 26.0f) * rel;
            s = sinf(phase1) * env;
        } else if (strncmp(name, "chime", 5) == 0) {
            /* Two-note soft harmonic fifth */
            float split = 0.065f;
            float f_a = is_stop ? 659.25f : 523.25f;
            float f_b = is_stop ? 523.25f : 783.99f;
            float e_a = atk * expf(-t * 18.0f) * rel;
            float e_b = (t > split) ? ((t - split < 0.006f ? (t - split) / 0.006f : 1.0f) * expf(-(t - split) * 16.0f) * rel) : 0.0f;
            s = 0.55f * sinf(two_pi * f_a * t) * e_a + 0.65f * sinf(two_pi * f_b * t) * e_b;
        } else if (strncmp(name, "pulse", 5) == 0) {
            /* Warm tactile low-mid sub-pulse */
            float f0 = is_stop ? 260.0f : 310.0f;
            float f1 = is_stop ? 165.0f : 420.0f;
            float f = f0 + (f1 - f0) * u;
            phase1 += two_pi * f / (float)sr;
            phase2 += two_pi * (f * 2.0f) / (float)sr;
            float env = atk * expf(-t * 32.0f) * rel;
            s = (0.80f * sinf(phase1) + 0.20f * sinf(phase2)) * env;
        } else {
            /* Whisper: ultra-gentle warm bell */
            float f1 = is_stop ? 587.33f : 739.99f;
            float env = (t < 0.012f ? t / 0.012f : 1.0f) * expf(-t * 17.0f) * rel;
            s = (0.85f * sinf(two_pi * f1 * t) + 0.15f * sinf(two_pi * f1 * 2.0f * t)) * env * 0.72f;
        }

        float v = s * gain * 28000.0f;
        if (v > 32767.0f) v = 32767.0f;
        if (v < -32768.0f) v = -32768.0f;
        pcm[i] = (int16_t)v;
    }
    return wav;
}

/* Small RAM cache for raw WAV assets so chimes never stall on disk I/O */
#define WAV_CACHE_SLOTS 4
typedef struct {
    char     path[512];
    uint8_t* raw;
    size_t   size;
} WavCacheSlot;
static WavCacheSlot g_wav_cache[WAV_CACHE_SLOTS];
static int          g_wav_cache_next = 0;

/* Load WAV file into memory (cached) and attenuate PCM samples by gain */
static uint8_t* load_scaled_wav(const char* wav_path, float gain) {
    uint8_t* buf = NULL;
    size_t fsz = 0;

    EnterCriticalSection(&g_chime_cs);
    for (int i = 0; i < WAV_CACHE_SLOTS; i++) {
        if (g_wav_cache[i].raw && strcmp(g_wav_cache[i].path, wav_path) == 0) {
            fsz = g_wav_cache[i].size;
            buf = (uint8_t*)malloc(fsz);
            if (buf) memcpy(buf, g_wav_cache[i].raw, fsz);
            break;
        }
    }
    LeaveCriticalSection(&g_chime_cs);

    if (!buf) {
        WCHAR wpath[MAX_PATH * 2];
        if (MultiByteToWideChar(CP_UTF8, 0, wav_path, -1, wpath, MAX_PATH * 2) <= 0) return NULL;
        FILE* f = _wfopen(wpath, L"rb");
        if (!f) return NULL;
        fseek(f, 0, SEEK_END);
        long sz = ftell(f);
        fseek(f, 0, SEEK_SET);
        if (sz < 44 || sz > 4 * 1024 * 1024) { fclose(f); return NULL; }
        fsz = (size_t)sz;
        buf = (uint8_t*)malloc(fsz);
        if (!buf) { fclose(f); return NULL; }
        if (fread(buf, 1, fsz, f) != fsz) { free(buf); fclose(f); return NULL; }
        fclose(f);

        if (memcmp(buf, "RIFF", 4) != 0 || memcmp(buf + 8, "WAVE", 4) != 0) {
            free(buf);
            return NULL;
        }

        uint8_t* copy = (uint8_t*)malloc(fsz);
        if (copy) {
            memcpy(copy, buf, fsz);
            EnterCriticalSection(&g_chime_cs);
            int slot = g_wav_cache_next % WAV_CACHE_SLOTS;
            g_wav_cache_next++;
            free(g_wav_cache[slot].raw);
            g_wav_cache[slot].raw = copy;
            g_wav_cache[slot].size = fsz;
            snprintf(g_wav_cache[slot].path, sizeof(g_wav_cache[slot].path), "%s", wav_path);
            LeaveCriticalSection(&g_chime_cs);
        }
    }

    uint16_t audio_fmt = 1, bps = 16;
    size_t pos = 12;
    while (pos + 8 <= fsz) {
        uint32_t csize = (uint32_t)buf[pos + 4] | ((uint32_t)buf[pos + 5] << 8)
                       | ((uint32_t)buf[pos + 6] << 16) | ((uint32_t)buf[pos + 7] << 24);
        size_t body = pos + 8;
        if (body + csize > fsz) break;
        if (memcmp(buf + pos, "fmt ", 4) == 0 && csize >= 16) {
            audio_fmt = (uint16_t)(buf[body] | (buf[body + 1] << 8));
            bps       = (uint16_t)(buf[body + 14] | (buf[body + 15] << 8));
        } else if (memcmp(buf + pos, "data", 4) == 0) {
            if (audio_fmt == 1 && bps == 16) {
                int16_t* s = (int16_t*)(buf + body);
                size_t cnt = csize / 2;
                for (size_t i = 0; i < cnt; i++) {
                    float v = (float)s[i] * gain;
                    if (v > 32767.0f) v = 32767.0f;
                    if (v < -32768.0f) v = -32768.0f;
                    s[i] = (int16_t)v;
                }
            } else if (audio_fmt == 3 && bps == 32) {
                float* s = (float*)(buf + body);
                size_t cnt = csize / 4;
                for (size_t i = 0; i < cnt; i++) {
                    float v = s[i] * gain;
                    if (v > 1.0f) v = 1.0f;
                    if (v < -1.0f) v = -1.0f;
                    s[i] = v;
                }
            }
            break;
        }
        pos = body + csize + (csize & 1U);
    }
    return buf;
}

static DWORD WINAPI chime_worker_main(LPVOID param) {
    ChimeJob* job = (ChimeJob*)param;
    if (!job) return 0;
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);

    /* Smooth perceptual curve with crisp audibility across laptop & headphone speakers */
    float v = job->volume;
    if (v < 0.0f) v = 0.0f;
    if (v > 1.0f) v = 1.0f;
    float gain = (0.16f + 0.84f * v * v) * 0.82f;

    uint8_t* next_wav = NULL;
    if (strncmp(job->path, "synth:", 6) == 0) {
        next_wav = build_synth_chime_wav(job->path + 6, gain);
    } else {
        next_wav = load_scaled_wav(job->path, gain);
    }

    if (next_wav) {
        EnterCriticalSection(&g_chime_cs);
        if (job->control) {
            /* Never cut off a dictation cue or a click already playing. */
            if (!hush_audio_is_capturing() &&
                InterlockedCompareExchange(&g_chime_gen, 0, 0) == job->gen &&
                PlaySoundW((LPCWSTR)next_wav, NULL, SND_MEMORY | SND_ASYNC | SND_NODEFAULT | SND_NOSTOP)) {
                free(g_chime_mem);
                g_chime_mem = next_wav;
            } else {
                free(next_wav);
            }
        } else if (InterlockedCompareExchange(&g_chime_gen, 0, 0) == job->gen) {
            PlaySoundW(NULL, NULL, 0);
            if (g_chime_mem) {
                free(g_chime_mem);
                g_chime_mem = NULL;
            }
            g_chime_mem = next_wav;
            PlaySoundW((LPCWSTR)g_chime_mem, NULL, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        } else {
            free(next_wav);
        }
        LeaveCriticalSection(&g_chime_cs);
    }
    free(job);
    return 0;
}

int32_t hush_audio_play_chime(const char* wav_path, float volume) {
    if (!wav_path || !wav_path[0] || volume <= 0.001f) return 0;
    if (InterlockedCompareExchange(&g_chime_cs_init, 1, 0) == 0) {
        InitializeCriticalSection(&g_chime_cs);
    }

    ChimeJob* job = (ChimeJob*)calloc(1, sizeof(ChimeJob));
    if (!job) return 0;
    snprintf(job->path, sizeof(job->path), "%s", wav_path);
    job->volume = volume;
    const char* file = strrchr(wav_path, '\\');
    job->control = file && strncmp(file + 1, "ui_", 3) == 0;
    job->gen = job->control ? InterlockedCompareExchange(&g_chime_gen, 0, 0)
                            : InterlockedIncrement(&g_chime_gen);

    HANDLE th = CreateThread(NULL, 0, chime_worker_main, job, 0, NULL);
    if (!th) {
        free(job);
        return 0;
    }
    CloseHandle(th);
    return 1;
}

/* Decode standard RIFF WAV (PCM16/24/32 or Float32, any channels/sample rate) into g_pcm_buf */
int32_t hush_audio_load_wav_for_stt(const char* wav_path, uint64_t* out_duration_ms) {
    ensure_audio_init();
    if (!wav_path || !wav_path[0]) return 0;
    WCHAR wpath[MAX_PATH * 2];
    if (MultiByteToWideChar(CP_UTF8, 0, wav_path, -1, wpath, MAX_PATH * 2) <= 0) return 0;
    FILE* f = _wfopen(wpath, L"rb");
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
        uint32_t csize = (uint32_t)ch[4] | ((uint32_t)ch[5] << 8) | ((uint32_t)ch[6] << 16) | ((uint32_t)ch[7] << 24);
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
            fseek(f, (long)(csize + (csize & 1)), SEEK_CUR);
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

    EnterCriticalSection(&g_pcm_cs);
    g_pcm_len = 0;
    LeaveCriticalSection(&g_pcm_cs);

    if (sr == TARGET_SR) {
        append_pcm_samples(mono, (int32_t)n_frames);
    } else {
        double ratio = (double)sr / (double)TARGET_SR;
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
            append_pcm_samples(resamp, (int32_t)out_n);
            free(resamp);
        }
    }
    free(mono);

    if (out_duration_ms) *out_duration_ms = hush_audio_get_duration_ms();
    return g_pcm_len > 0 ? 1 : 0;
}
