#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>
#import <Security/Security.h>
#import <Carbon/Carbon.h>
#import <CommonCrypto/CommonDigest.h>

#include <mach-o/dyld.h>
#include <sys/stat.h>
#include <sys/file.h>
#include <dirent.h>
#include <fcntl.h>
#include <unistd.h>
#include <ctype.h>

#include "../hush_native.h"
#include "../hush_dsp_posix.h"
#include "../hush_noise_posix.h"

/* ============================================================================
 * 1. Global Hotkey Engine (CGEventTap on background CFRunLoop)
 * ========================================================================== */

typedef struct {
    int32_t  kind;
    int32_t  target;
    uint64_t time_ms;
    char     text[128];
} HkEv;

#define HK_Q_CAP 64
static pthread_mutex_t g_hk_mtx = PTHREAD_MUTEX_INITIALIZER;
static HkEv            g_hk_q[HK_Q_CAP];
static int32_t         g_hk_head = 0;
static int32_t         g_hk_tail = 0;

typedef struct {
    int32_t need_cmd;
    int32_t need_ctrl;
    int32_t need_alt;
    int32_t need_shift;
    int32_t keycode; /* -1 = modifier-only */
    int32_t valid;
} MacShortcut;

static MacShortcut g_sc_trans = {0};
static MacShortcut g_sc_cancel = {0};
static MacShortcut g_sc_paste = {0};
static MacShortcut g_sc_mute = {0};
static int32_t     g_hk_cancel_armed = 0;
static int32_t     g_hk_capture_target = -1;
static int32_t     g_hk_trans_down = 0;
static int32_t     g_hk_mute_down = 0;
static int32_t     g_hk_mute_mod_armed = 0;
static int32_t     g_hk_active = 0;
static pthread_t   g_hk_thread;
static int32_t     g_hk_running = 0;
static CFRunLoopRef g_hk_loop = NULL;

static void hk_push(int32_t kind, int32_t target, const char* text) {
    pthread_mutex_lock(&g_hk_mtx);
    int32_t next = (g_hk_tail + 1) % HK_Q_CAP;
    if (next != g_hk_head) {
        HkEv* e = &g_hk_q[g_hk_tail];
        e->kind = kind;
        e->target = target;
        e->time_ms = hush_posix_now_ms();
        if (text) snprintf(e->text, sizeof(e->text), "%s", text);
        else e->text[0] = '\0';
        g_hk_tail = next;
    }
    pthread_mutex_unlock(&g_hk_mtx);
}

static int32_t mac_keycode_for_token(const char* tok) {
    if (strcasecmp(tok, "space") == 0) return kVK_Space;
    if (strcasecmp(tok, "esc") == 0 || strcasecmp(tok, "escape") == 0) return kVK_Escape;
    if (strcasecmp(tok, "tab") == 0) return kVK_Tab;
    if (strcasecmp(tok, "enter") == 0 || strcasecmp(tok, "return") == 0) return kVK_Return;
    if (strcasecmp(tok, "f1") == 0) return kVK_F1;
    if (strcasecmp(tok, "f2") == 0) return kVK_F2;
    if (strcasecmp(tok, "f3") == 0) return kVK_F3;
    if (strcasecmp(tok, "f4") == 0) return kVK_F4;
    if (strcasecmp(tok, "f5") == 0) return kVK_F5;
    if (strcasecmp(tok, "f6") == 0) return kVK_F6;
    if (strcasecmp(tok, "f7") == 0) return kVK_F7;
    if (strcasecmp(tok, "f8") == 0) return kVK_F8;
    if (strcasecmp(tok, "f9") == 0) return kVK_F9;
    if (strcasecmp(tok, "f10") == 0) return kVK_F10;
    if (strcasecmp(tok, "f11") == 0) return kVK_F11;
    if (strcasecmp(tok, "f12") == 0) return kVK_F12;
    if (strlen(tok) == 1) {
        char c = (char)tolower((unsigned char)tok[0]);
        switch (c) {
            case 'a': return kVK_ANSI_A; case 'b': return kVK_ANSI_B; case 'c': return kVK_ANSI_C;
            case 'd': return kVK_ANSI_D; case 'e': return kVK_ANSI_E; case 'f': return kVK_ANSI_F;
            case 'g': return kVK_ANSI_G; case 'h': return kVK_ANSI_H; case 'i': return kVK_ANSI_I;
            case 'j': return kVK_ANSI_J; case 'k': return kVK_ANSI_K; case 'l': return kVK_ANSI_L;
            case 'm': return kVK_ANSI_M; case 'n': return kVK_ANSI_N; case 'o': return kVK_ANSI_O;
            case 'p': return kVK_ANSI_P; case 'q': return kVK_ANSI_Q; case 'r': return kVK_ANSI_R;
            case 's': return kVK_ANSI_S; case 't': return kVK_ANSI_T; case 'u': return kVK_ANSI_U;
            case 'v': return kVK_ANSI_V; case 'w': return kVK_ANSI_W; case 'x': return kVK_ANSI_X;
            case 'y': return kVK_ANSI_Y; case 'z': return kVK_ANSI_Z;
            case '0': return kVK_ANSI_0; case '1': return kVK_ANSI_1; case '2': return kVK_ANSI_2;
            case '3': return kVK_ANSI_3; case '4': return kVK_ANSI_4; case '5': return kVK_ANSI_5;
            case '6': return kVK_ANSI_6; case '7': return kVK_ANSI_7; case '8': return kVK_ANSI_8;
            case '9': return kVK_ANSI_9;
            default: break;
        }
    }
    return -1;
}

static const char* mac_token_for_keycode(int64_t kc) {
    switch (kc) {
        case kVK_Space: return "space";
        case kVK_Tab: return "tab";
        case kVK_Return: return "enter";
        case kVK_F1: return "f1"; case kVK_F2: return "f2"; case kVK_F3: return "f3"; case kVK_F4: return "f4";
        case kVK_F5: return "f5"; case kVK_F6: return "f6"; case kVK_F7: return "f7"; case kVK_F8: return "f8";
        case kVK_F9: return "f9"; case kVK_F10: return "f10"; case kVK_F11: return "f11"; case kVK_F12: return "f12";
        case kVK_ANSI_A: return "a"; case kVK_ANSI_B: return "b"; case kVK_ANSI_C: return "c"; case kVK_ANSI_D: return "d";
        case kVK_ANSI_E: return "e"; case kVK_ANSI_F: return "f"; case kVK_ANSI_G: return "g"; case kVK_ANSI_H: return "h";
        case kVK_ANSI_I: return "i"; case kVK_ANSI_J: return "j"; case kVK_ANSI_K: return "k"; case kVK_ANSI_L: return "l";
        case kVK_ANSI_M: return "m"; case kVK_ANSI_N: return "n"; case kVK_ANSI_O: return "o"; case kVK_ANSI_P: return "p";
        case kVK_ANSI_Q: return "q"; case kVK_ANSI_R: return "r"; case kVK_ANSI_S: return "s"; case kVK_ANSI_T: return "t";
        case kVK_ANSI_U: return "u"; case kVK_ANSI_V: return "v"; case kVK_ANSI_W: return "w"; case kVK_ANSI_X: return "x";
        case kVK_ANSI_Y: return "y"; case kVK_ANSI_Z: return "z";
        case kVK_ANSI_0: return "0"; case kVK_ANSI_1: return "1"; case kVK_ANSI_2: return "2"; case kVK_ANSI_3: return "3";
        case kVK_ANSI_4: return "4"; case kVK_ANSI_5: return "5"; case kVK_ANSI_6: return "6"; case kVK_ANSI_7: return "7";
        case kVK_ANSI_8: return "8"; case kVK_ANSI_9: return "9";
        default: return NULL;
    }
}

static MacShortcut parse_mac_shortcut(const char* spec) {
    MacShortcut sc;
    memset(&sc, 0, sizeof(sc));
    sc.keycode = -1;
    if (!spec || !spec[0]) return sc;
    char buf[128];
    snprintf(buf, sizeof(buf), "%s", spec);
    char* save = NULL;
    for (char* tok = strtok_r(buf, "+", &save); tok; tok = strtok_r(NULL, "+", &save)) {
        while (*tok == ' ') tok++;
        size_t len = strlen(tok);
        while (len > 0 && tok[len - 1] == ' ') tok[--len] = '\0';
        if (strcasecmp(tok, "cmd") == 0 || strcasecmp(tok, "win") == 0 || strcasecmp(tok, "super") == 0 || strcasecmp(tok, "meta") == 0) {
            sc.need_cmd = 1;
        } else if (strcasecmp(tok, "ctrl") == 0 || strcasecmp(tok, "control") == 0 || strcasecmp(tok, "ctrl_left") == 0 || strcasecmp(tok, "ctrl_right") == 0) {
            sc.need_ctrl = 1;
        } else if (strcasecmp(tok, "alt") == 0 || strcasecmp(tok, "option") == 0 || strcasecmp(tok, "opt") == 0 || strcasecmp(tok, "right_alt") == 0 || strcasecmp(tok, "left_alt") == 0 || strcasecmp(tok, "alt_right") == 0 || strcasecmp(tok, "alt_left") == 0) {
            sc.need_alt = 1;
        } else if (strcasecmp(tok, "shift") == 0 || strcasecmp(tok, "shift_left") == 0 || strcasecmp(tok, "shift_right") == 0) {
            sc.need_shift = 1;
        } else {
            sc.keycode = mac_keycode_for_token(tok);
        }
    }
    sc.valid = (sc.need_cmd || sc.need_ctrl || sc.need_alt || sc.need_shift || sc.keycode >= 0) ? 1 : 0;
    return sc;
}

static int mods_match(MacShortcut sc, CGEventFlags flags) {
    if (!sc.valid) return 0;
    if (sc.need_cmd   && !(flags & kCGEventFlagMaskCommand))   return 0;
    if (sc.need_ctrl  && !(flags & kCGEventFlagMaskControl))   return 0;
    if (sc.need_alt   && !(flags & kCGEventFlagMaskAlternate)) return 0;
    if (sc.need_shift && !(flags & kCGEventFlagMaskShift))     return 0;
    return 1;
}

static CGEventRef mac_event_tap_cb(CGEventTapProxy proxy, CGEventType type, CGEventRef event, void* ud) {
    (void)proxy; (void)ud;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        return event;
    }
    CGEventFlags flags = CGEventGetFlags(event);
    int64_t kc = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);

    if (g_hk_capture_target >= 0 && type == kCGEventKeyDown) {
        if (kc == kVK_Escape) {
            int32_t t = g_hk_capture_target;
            g_hk_capture_target = -1;
            hk_push(HUSH_HK_CAPTURE_CANCEL, t, "");
            return NULL;
        }
        const char* tok = mac_token_for_keycode(kc);
        if (!tok) return NULL;
        char desc[128] = {0};
        if (flags & kCGEventFlagMaskControl)   strcat(desc, "ctrl+");
        if (flags & kCGEventFlagMaskAlternate) strcat(desc, "alt+");
        if (flags & kCGEventFlagMaskShift)     strcat(desc, "shift+");
        if (flags & kCGEventFlagMaskCommand)   strcat(desc, "cmd+");
        strcat(desc, tok);
        int32_t t = g_hk_capture_target;
        g_hk_capture_target = -1;
        hk_push(HUSH_HK_CAPTURE_DONE, t, desc);
        return NULL;
    }

    if (type == kCGEventKeyDown) {
        g_hk_mute_mod_armed = 0;
        if (g_hk_cancel_armed && g_sc_cancel.valid && g_sc_cancel.keycode == kc && mods_match(g_sc_cancel, flags)) {
            hk_push(HUSH_HK_CANCEL, 0, NULL);
            return NULL;
        }
        if (g_sc_mute.valid && g_sc_mute.keycode >= 0 && g_sc_mute.keycode == kc && mods_match(g_sc_mute, flags)) {
            if (!g_hk_mute_down) {
                g_hk_mute_down = 1;
                hk_push(HUSH_HK_MUTE, 0, NULL);
            }
            return NULL;
        }
        if (g_sc_paste.valid && g_sc_paste.keycode == kc && mods_match(g_sc_paste, flags)) {
            hk_push(HUSH_HK_PASTE_LAST, 0, NULL);
            return NULL;
        }
        if (g_sc_trans.valid && g_sc_trans.keycode >= 0 && g_sc_trans.keycode == kc && mods_match(g_sc_trans, flags)) {
            if (!g_hk_trans_down) {
                g_hk_trans_down = 1;
                hk_push(HUSH_HK_TRANSCRIBE_DOWN, 0, NULL);
            }
            return NULL;
        }
    } else if (type == kCGEventKeyUp) {
        if (g_hk_mute_down && g_sc_mute.keycode >= 0 && g_sc_mute.keycode == kc) {
            g_hk_mute_down = 0;
            return NULL;
        }
        if (g_hk_trans_down && g_sc_trans.keycode >= 0 && g_sc_trans.keycode == kc) {
            g_hk_trans_down = 0;
            hk_push(HUSH_HK_TRANSCRIBE_UP, 0, NULL);
            return NULL;
        }
    } else if (type == kCGEventFlagsChanged) {
        if (g_sc_mute.valid && g_sc_mute.keycode < 0) {
            int matched = mods_match(g_sc_mute, flags);
            if (matched && !g_hk_mute_down) {
                g_hk_mute_down = 1;
                g_hk_mute_mod_armed = 1;
            } else if (!matched && g_hk_mute_down) {
                g_hk_mute_down = 0;
                if (g_hk_mute_mod_armed) {
                    g_hk_mute_mod_armed = 0;
                    hk_push(HUSH_HK_MUTE, 0, NULL);
                }
            }
        }
        if (g_sc_trans.valid && g_sc_trans.keycode < 0) {
            int matched = mods_match(g_sc_trans, flags);
            if (matched && !g_hk_trans_down) {
                g_hk_trans_down = 1;
                hk_push(HUSH_HK_TRANSCRIBE_DOWN, 0, NULL);
            } else if (!matched && g_hk_trans_down) {
                g_hk_trans_down = 0;
                hk_push(HUSH_HK_TRANSCRIBE_UP, 0, NULL);
            }
        } else if (g_hk_trans_down && !mods_match(g_sc_trans, flags)) {
            g_hk_trans_down = 0;
            hk_push(HUSH_HK_TRANSCRIBE_UP, 0, NULL);
        }
    }
    return event;
}

static void* mac_hotkey_thread_main(void* arg) {
    (void)arg;
    CGEventMask mask = CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp) | CGEventMaskBit(kCGEventFlagsChanged);
    CFMachPortRef tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault, mask, mac_event_tap_cb, NULL);
    if (!tap) {
        g_hk_active = 0;
        return NULL;
    }
    CFRunLoopSourceRef src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0);
    g_hk_loop = CFRunLoopGetCurrent();
    CFRunLoopAddSource(g_hk_loop, src, kCFRunLoopCommonModes);
    CGEventTapEnable(tap, true);
    g_hk_active = 1;
    CFRunLoopRun();
    g_hk_active = 0;
    CFRelease(src);
    CFRelease(tap);
    g_hk_loop = NULL;
    return NULL;
}

int32_t hush_hotkey_init(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side) {
    (void)alt_side;
    g_sc_trans  = parse_mac_shortcut(transcribe);
    g_sc_cancel = parse_mac_shortcut(cancel);
    g_sc_paste  = parse_mac_shortcut(paste_last);
    if (!g_hk_running) {
        g_hk_running = 1;
        pthread_create(&g_hk_thread, NULL, mac_hotkey_thread_main, NULL);
    }
    return 1;
}

void hush_hotkey_shutdown(void) {
    if (g_hk_running) {
        if (g_hk_loop) CFRunLoopStop(g_hk_loop);
        pthread_join(g_hk_thread, NULL);
        g_hk_running = 0;
    }
}

void hush_hotkey_update(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side) {
    (void)alt_side;
    g_sc_trans  = parse_mac_shortcut(transcribe);
    g_sc_cancel = parse_mac_shortcut(cancel);
    g_sc_paste  = parse_mac_shortcut(paste_last);
}

void hush_hotkey_set_mute(const char* shortcut) {
    g_sc_mute = parse_mac_shortcut(shortcut);
    g_hk_mute_down = 0;
    g_hk_mute_mod_armed = 0;
}

void hush_hotkey_set_cancel_armed(int32_t armed) { g_hk_cancel_armed = armed ? 1 : 0; }
void hush_hotkey_start_capture(int32_t target)   { g_hk_capture_target = target; }
void hush_hotkey_stop_capture(void)              { g_hk_capture_target = -1; }
int32_t hush_hotkey_is_active(void)              { return g_hk_active; }

int32_t hush_hotkey_poll(int32_t* out_target, uint64_t* out_time_ms, char* out_text, uint64_t out_cap) {
    pthread_mutex_lock(&g_hk_mtx);
    if (g_hk_head == g_hk_tail) {
        pthread_mutex_unlock(&g_hk_mtx);
        return HUSH_HK_NONE;
    }
    HkEv e = g_hk_q[g_hk_head];
    g_hk_head = (g_hk_head + 1) % HK_Q_CAP;
    pthread_mutex_unlock(&g_hk_mtx);
    if (out_target)  *out_target = e.target;
    if (out_time_ms) *out_time_ms = e.time_ms;
    if (out_text && out_cap > 0) snprintf(out_text, out_cap, "%s", e.text);
    return e.kind;
}

/* ============================================================================
 * 2. CoreAudio / AudioQueue 16 kHz Mono Capture + Chimes
 * ========================================================================== */

#define MAX_AUDIO_DEVS 32
typedef struct {
    char          name[256];
    int32_t       flags;
    AudioDeviceID dev_id;
} MacAudioDev;

static MacAudioDev      g_devs[MAX_AUDIO_DEVS];
static int32_t          g_dev_count = 0;
static AudioQueueRef    g_aq = NULL;
static AudioQueueBufferRef g_aq_bufs[3];
static volatile int32_t g_capturing = 0;

int32_t hush_audio_refresh_devices(void) {
    g_dev_count = 0;
    AudioObjectPropertyAddress prop = {
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    UInt32 dataSize = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &prop, 0, NULL, &dataSize) != noErr || dataSize == 0) {
        snprintf(g_devs[0].name, sizeof(g_devs[0].name), "Default Microphone");
        g_devs[0].flags = 1;
        g_dev_count = 1;
        return 1;
    }
    AudioDeviceID defaultId = 0;
    UInt32 defSize = sizeof(defaultId);
    AudioObjectPropertyAddress defProp = {
        kAudioHardwarePropertyDefaultInputDevice,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    AudioObjectGetPropertyData(kAudioObjectSystemObject, &defProp, 0, NULL, &defSize, &defaultId);

    UInt32 count = dataSize / sizeof(AudioDeviceID);
    AudioDeviceID* ids = (AudioDeviceID*)malloc(dataSize);
    if (!ids) return 0;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &prop, 0, NULL, &dataSize, ids) == noErr) {
        for (UInt32 i = 0; i < count && g_dev_count < MAX_AUDIO_DEVS; i++) {
            AudioObjectPropertyAddress inProp = {
                kAudioDevicePropertyStreamConfiguration,
                kAudioDevicePropertyScopeInput,
                kAudioObjectPropertyElementMain
            };
            UInt32 cfgSize = 0;
            if (AudioObjectGetPropertyDataSize(ids[i], &inProp, 0, NULL, &cfgSize) != noErr || cfgSize == 0) continue;
            AudioBufferList* abl = (AudioBufferList*)malloc(cfgSize);
            if (!abl) continue;
            UInt32 inCh = 0;
            if (AudioObjectGetPropertyData(ids[i], &inProp, 0, NULL, &cfgSize, abl) == noErr) {
                for (UInt32 b = 0; b < abl->mNumberBuffers; b++) inCh += abl->mBuffers[b].mNumberChannels;
            }
            free(abl);
            if (inCh == 0) continue;

            CFStringRef cfName = NULL;
            UInt32 nameSize = sizeof(cfName);
            AudioObjectPropertyAddress nameProp = {
                kAudioObjectPropertyName,
                kAudioObjectPropertyScopeGlobal,
                kAudioObjectPropertyElementMain
            };
            if (AudioObjectGetPropertyData(ids[i], &nameProp, 0, NULL, &nameSize, &cfName) == noErr && cfName) {
                CFStringGetCString(cfName, g_devs[g_dev_count].name, sizeof(g_devs[g_dev_count].name), kCFStringEncodingUTF8);
                CFRelease(cfName);
                int32_t fl = (ids[i] == defaultId) ? 1 : 0;
                if (strcasestr(g_devs[g_dev_count].name, "airpods") || strcasestr(g_devs[g_dev_count].name, "bluetooth")) {
                    fl |= 2;
                }
                g_devs[g_dev_count].flags = fl;
                g_devs[g_dev_count].dev_id = ids[i];
                g_dev_count++;
            }
        }
    }
    free(ids);
    return g_dev_count;
}

int32_t hush_audio_device_count(void) { return g_dev_count; }

int32_t hush_audio_device_name(int32_t idx, char* out_buf, uint64_t out_cap) {
    if (idx < 0 || idx >= g_dev_count || !out_buf || out_cap == 0) return 0;
    snprintf(out_buf, out_cap, "%s", g_devs[idx].name);
    return (int32_t)strlen(out_buf);
}

int32_t hush_audio_device_flags(int32_t idx) {
    if (idx < 0 || idx >= g_dev_count) return 0;
    return g_devs[idx].flags;
}

static void mac_aq_input_cb(void* ud, AudioQueueRef aq, AudioQueueBufferRef buf,
                            const AudioTimeStamp* ts, UInt32 n_pkts, const AudioStreamPacketDescription* desc) {
    (void)ud; (void)ts; (void)n_pkts; (void)desc;
    if (g_capturing && buf->mAudioDataByteSize > 0) {
        int32_t n = (int32_t)(buf->mAudioDataByteSize / sizeof(float));
        const float* samples = (const float*)buf->mAudioData;
        hush_noise_posix_process(samples, n);
    }
    if (g_capturing) {
        AudioQueueEnqueueBuffer(aq, buf, 0, NULL);
    }
}

void hush_audio_warmup(const char* preferred_name, int32_t avoid_bluetooth) {
    (void)preferred_name; (void)avoid_bluetooth;
}

int32_t hush_audio_start_capture(const char* preferred_name, int32_t avoid_bluetooth, int32_t other_audio_mode) {
    (void)avoid_bluetooth; (void)other_audio_mode;
    if (g_capturing) hush_audio_stop_capture();
    hush_pcm_clear();
    hush_dsp_reset();

    if (g_dev_count == 0) hush_audio_refresh_devices();
    const char* active_name = NULL;
    AudioDeviceID chosen_id = 0;
    if (preferred_name && preferred_name[0] && strcasecmp(preferred_name, "default") != 0) {
        for (int32_t i = 0; i < g_dev_count; i++) {
            if (strcasecmp(g_devs[i].name, preferred_name) == 0) {
                active_name = g_devs[i].name;
                chosen_id = g_devs[i].dev_id;
                break;
            }
        }
    }
    if (!active_name) {
        for (int32_t i = 0; i < g_dev_count; i++) {
            if (g_devs[i].flags & 1) { active_name = g_devs[i].name; break; }
        }
    }
    hush_noise_posix_capture_start(active_name);

    AudioStreamBasicDescription fmt;
    memset(&fmt, 0, sizeof(fmt));
    fmt.mSampleRate       = (Float64)HUSH_TARGET_SR;
    fmt.mFormatID         = kAudioFormatLinearPCM;
    fmt.mFormatFlags      = kLinearPCMFormatFlagIsFloat | kLinearPCMFormatFlagIsPacked;
    fmt.mBitsPerChannel   = 32;
    fmt.mChannelsPerFrame = 1;
    fmt.mBytesPerFrame    = 4;
    fmt.mFramesPerPacket  = 1;
    fmt.mBytesPerPacket   = 4;

    if (AudioQueueNewInput(&fmt, mac_aq_input_cb, NULL, NULL, kCFRunLoopCommonModes, 0, &g_aq) != noErr || !g_aq) {
        hush_noise_posix_capture_stop();
        return 0;
    }
    if (chosen_id != 0) {
        CFStringRef uid = NULL;
        UInt32 uidSize = sizeof(uid);
        AudioObjectPropertyAddress uidProp = {
            kAudioDevicePropertyDeviceUID,
            kAudioObjectPropertyScopeGlobal,
            kAudioObjectPropertyElementMain
        };
        if (AudioObjectGetPropertyData(chosen_id, &uidProp, 0, NULL, &uidSize, &uid) == noErr && uid) {
            AudioQueueSetProperty(g_aq, kAudioQueueProperty_CurrentDevice, &uid, sizeof(uid));
            CFRelease(uid);
        }
    }
    UInt32 bufBytes = 512 * sizeof(float);
    for (int i = 0; i < 3; i++) {
        AudioQueueAllocateBuffer(g_aq, bufBytes, &g_aq_bufs[i]);
        AudioQueueEnqueueBuffer(g_aq, g_aq_bufs[i], 0, NULL);
    }
    g_capturing = 1;
    if (AudioQueueStart(g_aq, NULL) != noErr) {
        g_capturing = 0;
        AudioQueueDispose(g_aq, true);
        g_aq = NULL;
        hush_noise_posix_capture_stop();
        return 0;
    }
    return 1;
}

int32_t hush_audio_stop_capture(void) {
    if (!g_capturing && !g_aq) return 0;
    g_capturing = 0;
    if (g_aq) {
        AudioQueueStop(g_aq, true);
        AudioQueueDispose(g_aq, true);
        g_aq = NULL;
    }
    hush_noise_posix_capture_stop();
    g_live_level = 0.0f;
    return 1;
}

int32_t hush_audio_is_capturing(void) { return g_capturing; }

int32_t hush_audio_play_chime(const char* wav_path, float volume) {
    if (!wav_path || !wav_path[0] || volume <= 0.001f) return 0;
    if (strncmp(wav_path, "synth:", 6) == 0) return 1;
    @autoreleasepool {
        NSString* path = [NSString stringWithUTF8String:wav_path];
        NSSound* snd = [[NSSound alloc] initWithContentsOfFile:path byReference:YES];
        if (!snd) return 0;
        [snd setVolume:(volume > 1.0f ? 1.0f : volume)];
        [snd play];
    }
    return 1;
}

/* ============================================================================
 * 3. System / Tray / Clipboard / Paste / Downloads / Cloud HTTP / Keychain
 * ========================================================================== */

static int g_lock_fd = -1;

static void ensure_dir_p(const char* path) {
    char tmp[512];
    snprintf(tmp, sizeof(tmp), "%s", path);
    for (char* p = tmp + 1; *p; p++) {
        if (*p == '/') {
            *p = '\0';
            mkdir(tmp, 0755);
            *p = '/';
        }
    }
    mkdir(tmp, 0755);
}

int32_t hush_sys_appdata_dir(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    const char* home = getenv("HOME");
    if (!home) home = "/tmp";
    snprintf(out_buf, out_cap, "%s/Library/Application Support/Hush", home);
    ensure_dir_p(out_buf);
    return (int32_t)strlen(out_buf);
}

int32_t hush_sys_single_instance(void) {
    char dir[512], lp[560];
    hush_sys_appdata_dir(dir, sizeof(dir));
    snprintf(lp, sizeof(lp), "%s/.hush.lock", dir);
    g_lock_fd = open(lp, O_CREAT | O_RDWR, 0600);
    if (g_lock_fd < 0) return 1;
    if (flock(g_lock_fd, LOCK_EX | LOCK_NB) != 0) {
        close(g_lock_fd);
        g_lock_fd = -1;
        return 0;
    }
    return 1;
}

void hush_sys_release_single_instance(void) {
    if (g_lock_fd >= 0) {
        flock(g_lock_fd, LOCK_UN);
        close(g_lock_fd);
        g_lock_fd = -1;
    }
}

uint64_t hush_sys_now_ms(void) { return hush_posix_now_ms(); }

int32_t hush_sys_exe_dir(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    char raw[1024];
    uint32_t sz = sizeof(raw);
    if (_NSGetExecutablePath(raw, &sz) != 0) {
        snprintf(out_buf, out_cap, ".");
        return 1;
    }
    char resolved[1024];
    const char* p = realpath(raw, resolved) ? resolved : raw;
    char dir[1024];
    snprintf(dir, sizeof(dir), "%s", p);
    char* slash = strrchr(dir, '/');
    if (slash) *slash = '\0';

    /* Inside Hush.app/Contents/MacOS -> check ../Resources/assets */
    char probe[1100];
    snprintf(probe, sizeof(probe), "%s/../Resources/assets", dir);
    struct stat st;
    if (stat(probe, &st) == 0 && S_ISDIR(st.st_mode)) {
        char res_dir[1024];
        snprintf(probe, sizeof(probe), "%s/../Resources", dir);
        if (realpath(probe, res_dir)) {
            snprintf(out_buf, out_cap, "%s", res_dir);
            return (int32_t)strlen(out_buf);
        }
    }
    snprintf(out_buf, out_cap, "%s", dir);
    return (int32_t)strlen(out_buf);
}

int32_t hush_sys_work_area(int32_t* out_x, int32_t* out_y, int32_t* out_w, int32_t* out_h) {
    int32_t x = 0, y = 0, w = 1440, h = 900;
    @autoreleasepool {
        NSScreen* scr = [NSScreen mainScreen];
        if (scr) {
            NSRect vf = [scr visibleFrame];
            NSRect ff = [scr frame];
            x = (int32_t)vf.origin.x;
            y = (int32_t)(ff.size.height - (vf.origin.y + vf.size.height));
            w = (int32_t)vf.size.width;
            h = (int32_t)vf.size.height;
        }
    }
    if (out_x) *out_x = x;
    if (out_y) *out_y = y;
    if (out_w) *out_w = w;
    if (out_h) *out_h = h;
    return 1;
}

int32_t hush_sys_foreground_app(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    @autoreleasepool {
        NSRunningApplication* app = [[NSWorkspace sharedWorkspace] frontmostApplication];
        if (app && app.localizedName) {
            snprintf(out_buf, out_cap, "%s", [app.localizedName UTF8String]);
        }
    }
    return (int32_t)strlen(out_buf);
}

int32_t hush_sys_copy_clipboard(const char* utf8_text) {
    if (!utf8_text) return 0;
    @autoreleasepool {
        NSPasteboard* pb = [NSPasteboard generalPasteboard];
        [pb clearContents];
        [pb setString:[NSString stringWithUTF8String:utf8_text] forType:NSPasteboardTypeString];
    }
    return 1;
}

static void mac_post_key(CGKeyCode kc, CGEventFlags flags) {
    CGEventRef down = CGEventCreateKeyboardEvent(NULL, kc, true);
    CGEventRef up   = CGEventCreateKeyboardEvent(NULL, kc, false);
    if (down) { CGEventSetFlags(down, flags); CGEventPost(kCGHIDEventTap, down); CFRelease(down); }
    if (up)   { CGEventSetFlags(up, flags);   CGEventPost(kCGHIDEventTap, up);   CFRelease(up); }
}

int32_t hush_sys_deliver_text(const char* utf8_text, int32_t paste_method, int32_t restore_clipboard,
                              int32_t delay_ms, int32_t after_ms, int32_t auto_submit, int32_t submit_key) {
    if (!utf8_text || !utf8_text[0]) return 0;
    @autoreleasepool {
        NSPasteboard* pb = [NSPasteboard generalPasteboard];
        NSString* saved = restore_clipboard ? [pb stringForType:NSPasteboardTypeString] : nil;
        hush_sys_copy_clipboard(utf8_text);
        if (paste_method != 4) {
            if (delay_ms > 0) usleep((useconds_t)delay_ms * 1000);
            CGEventFlags fl = kCGEventFlagMaskCommand;
            if (paste_method == 1) fl |= kCGEventFlagMaskShift;
            mac_post_key(kVK_ANSI_V, fl);
            if (auto_submit) {
                usleep(45000);
                CGEventFlags sf = 0;
                if (submit_key == 1) sf = kCGEventFlagMaskCommand;
                else if (submit_key == 2) sf = kCGEventFlagMaskShift;
                mac_post_key(kVK_Return, sf);
            }
            if (restore_clipboard && saved) {
                usleep((useconds_t)(after_ms > 80 ? after_ms : 120) * 1000);
                [pb clearContents];
                [pb setString:saved forType:NSPasteboardTypeString];
            }
        }
    }
    return 1;
}

int32_t hush_sys_set_autostart(int32_t enabled, int32_t start_hidden) {
    const char* home = getenv("HOME");
    if (!home) return 0;
    char dir[512], plist[600];
    snprintf(dir, sizeof(dir), "%s/Library/LaunchAgents", home);
    ensure_dir_p(dir);
    snprintf(plist, sizeof(plist), "%s/com.hush.dictation.plist", dir);
    if (!enabled) {
        unlink(plist);
        return 1;
    }
    char raw[1024];
    uint32_t sz = sizeof(raw);
    if (_NSGetExecutablePath(raw, &sz) != 0) return 0;
    FILE* f = fopen(plist, "w");
    if (!f) return 0;
    fprintf(f,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n"
        "<plist version=\"1.0\"><dict>\n"
        "  <key>Label</key><string>com.hush.dictation</string>\n"
        "  <key>ProgramArguments</key><array><string>%s</string>%s</array>\n"
        "  <key>RunAtLoad</key><true/>\n"
        "</dict></plist>\n",
        raw, start_hidden ? "<string>--hidden</string>" : "");
    fclose(f);
    return 1;
}

int32_t hush_sys_open_path(const char* utf8_path) {
    if (!utf8_path || !utf8_path[0]) return 0;
    @autoreleasepool {
        NSURL* url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:utf8_path]];
        return [[NSWorkspace sharedWorkspace] openURL:url] ? 1 : 0;
    }
}

int32_t hush_sys_delete_file(const char* utf8_path) {
    if (!utf8_path || !utf8_path[0]) return 0;
    @autoreleasepool {
        NSString* p = [NSString stringWithUTF8String:utf8_path];
        return [[NSFileManager defaultManager] removeItemAtPath:p error:nil] ? 1 : 0;
    }
}

int32_t hush_sys_pick_audio_file(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    __block int32_t n = 0;
    dispatch_sync(dispatch_get_main_queue(), ^{
        @autoreleasepool {
            NSOpenPanel* panel = [NSOpenPanel openPanel];
            [panel setCanChooseFiles:YES];
            [panel setCanChooseDirectories:NO];
            [panel setAllowsMultipleSelection:NO];
            if ([panel runModal] == NSModalResponseOK && panel.URL.path) {
                snprintf(out_buf, out_cap, "%s", [panel.URL.path UTF8String]);
                n = (int32_t)strlen(out_buf);
            }
        }
    });
    return n;
}

int32_t hush_sys_scan_gguf_dir(const char* dir_path, char* out_buf, uint64_t out_cap) {
    if (!dir_path || !out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    DIR* d = opendir(dir_path);
    if (!d) return 0;
    size_t pos = 0;
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL) {
        size_t len = strlen(ent->d_name);
        if (len > 5 && strcasecmp(ent->d_name + len - 5, ".gguf") == 0) {
            char full[1024];
            snprintf(full, sizeof(full), "%s/%s", dir_path, ent->d_name);
            struct stat st;
            uint64_t sz = (stat(full, &st) == 0) ? (uint64_t)st.st_size : 0;
            int w = snprintf(out_buf + pos, out_cap - pos, "%s|%llu\n", ent->d_name, (unsigned long long)sz);
            if (w <= 0 || pos + (size_t)w >= out_cap) break;
            pos += (size_t)w;
        }
    }
    closedir(d);
    return (int32_t)pos;
}

/* ---- Tray (lightweight macOS menu bar stub/queue) ---- */
static volatile int32_t g_tray_event = HUSH_TRAY_NONE;
int32_t hush_sys_tray_init(const char* icon_path) { (void)icon_path; return 1; }
void    hush_sys_tray_set_state(int32_t state, const char* tooltip) { (void)state; (void)tooltip; }
/* ---- Universal Microphone Mute (CoreAudio input devices) ---- */
typedef struct {
    AudioDeviceID id;
    Float32       vol;
} MacSavedVol;
static MacSavedVol g_mac_saved_vols[MAX_AUDIO_DEVS];
static int32_t     g_mac_saved_vol_count = 0;

static void mac_save_input_vol(AudioDeviceID id, Float32 v) {
    if (v <= 0.001f) return;
    for (int32_t i = 0; i < g_mac_saved_vol_count; i++) {
        if (g_mac_saved_vols[i].id == id) { g_mac_saved_vols[i].vol = v; return; }
    }
    if (g_mac_saved_vol_count < MAX_AUDIO_DEVS) {
        g_mac_saved_vols[g_mac_saved_vol_count].id  = id;
        g_mac_saved_vols[g_mac_saved_vol_count].vol = v;
        g_mac_saved_vol_count++;
    }
}

static Float32 mac_load_input_vol(AudioDeviceID id) {
    for (int32_t i = 0; i < g_mac_saved_vol_count; i++) {
        if (g_mac_saved_vols[i].id == id) return g_mac_saved_vols[i].vol;
    }
    return 0.75f;
}

static int mac_find_input_prop(AudioDeviceID id, AudioObjectPropertySelector sel, AudioObjectPropertyAddress* out_addr) {
    AudioObjectPropertyElement elems[2] = { kAudioObjectPropertyElementMain, 1 };
    for (int e = 0; e < 2; e++) {
        AudioObjectPropertyAddress a = { sel, kAudioDevicePropertyScopeInput, elems[e] };
        if (AudioObjectHasProperty(id, &a)) {
            Boolean settable = false;
            if (AudioObjectIsPropertySettable(id, &a, &settable) == noErr && settable) {
                *out_addr = a;
                return 1;
            }
        }
    }
    return 0;
}

/* Return 0 live, 1 muted, 2 mixed, -1 unavailable, -2 partial failure. */
int32_t hush_mic_mute(int32_t toggle) {
    AudioObjectPropertyAddress devProp = {
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain
    };
    UInt32 dataSize = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &devProp, 0, NULL, &dataSize) != noErr || dataSize == 0) {
        return -1;
    }
    UInt32 count = dataSize / sizeof(AudioDeviceID);
    AudioDeviceID* ids = (AudioDeviceID*)malloc(dataSize);
    if (!ids) return -1;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &devProp, 0, NULL, &dataSize, ids) != noErr) {
        free(ids);
        return -1;
    }

    AudioDeviceID ctrl_ids[MAX_AUDIO_DEVS];
    int ctrl_mode[MAX_AUDIO_DEVS]; /* 1 = mute prop, 2 = volume scalar fallback */
    AudioObjectPropertyAddress ctrl_addr[MAX_AUDIO_DEVS];
    int32_t total = 0, muted = 0;

    for (UInt32 i = 0; i < count && total < MAX_AUDIO_DEVS; i++) {
        AudioObjectPropertyAddress inProp = {
            kAudioDevicePropertyStreamConfiguration,
            kAudioDevicePropertyScopeInput,
            kAudioObjectPropertyElementMain
        };
        UInt32 cfgSize = 0;
        if (AudioObjectGetPropertyDataSize(ids[i], &inProp, 0, NULL, &cfgSize) != noErr || cfgSize == 0) continue;
        AudioBufferList* abl = (AudioBufferList*)malloc(cfgSize);
        if (!abl) continue;
        UInt32 inCh = 0;
        if (AudioObjectGetPropertyData(ids[i], &inProp, 0, NULL, &cfgSize, abl) == noErr) {
            for (UInt32 b = 0; b < abl->mNumberBuffers; b++) inCh += abl->mBuffers[b].mNumberChannels;
        }
        free(abl);
        if (inCh == 0) continue;

        AudioObjectPropertyAddress addr;
        if (mac_find_input_prop(ids[i], kAudioDevicePropertyMute, &addr)) {
            UInt32 m = 0, sz = sizeof(m);
            if (AudioObjectGetPropertyData(ids[i], &addr, 0, NULL, &sz, &m) == noErr) {
                ctrl_ids[total]  = ids[i];
                ctrl_mode[total] = 1;
                ctrl_addr[total] = addr;
                if (m != 0) muted++;
                total++;
            }
        } else if (mac_find_input_prop(ids[i], kAudioDevicePropertyVolumeScalar, &addr)) {
            Float32 v = 1.0f;
            UInt32 sz = sizeof(v);
            if (AudioObjectGetPropertyData(ids[i], &addr, 0, NULL, &sz, &v) == noErr) {
                ctrl_ids[total]  = ids[i];
                ctrl_mode[total] = 2;
                ctrl_addr[total] = addr;
                if (v <= 0.001f) muted++;
                else mac_save_input_vol(ids[i], v);
                total++;
            }
        }
    }
    free(ids);

    if (total == 0) return -1;
    if (!toggle) {
        if (muted == 0) return 0;
        if (muted == total) return 1;
        return 2;
    }

    int32_t want_mute = (muted == total) ? 0 : 1;
    int32_t failed = 0;
    for (int32_t i = 0; i < total; i++) {
        if (ctrl_mode[i] == 1) {
            UInt32 m = want_mute ? 1 : 0;
            if (AudioObjectSetPropertyData(ctrl_ids[i], &ctrl_addr[i], 0, NULL, sizeof(m), &m) != noErr) {
                failed++;
            }
        } else {
            Float32 v = want_mute ? 0.0f : mac_load_input_vol(ctrl_ids[i]);
            if (AudioObjectSetPropertyData(ctrl_ids[i], &ctrl_addr[i], 0, NULL, sizeof(v), &v) != noErr) {
                failed++;
            }
        }
    }
    return failed ? -2 : want_mute;
}
int32_t hush_sys_tray_poll(void) { int32_t e = g_tray_event; g_tray_event = HUSH_TRAY_NONE; return e; }
void    hush_sys_tray_shutdown(void) {}

/* ---- Download Manager (NSURLSession + CommonCrypto SHA-256) ---- */
static pthread_mutex_t  g_dl_mtx = PTHREAD_MUTEX_INITIALIZER;
static volatile int32_t g_dl_state = HUSH_DL_IDLE;
static volatile int32_t g_dl_cancel = 0;
static uint64_t         g_dl_rec = 0, g_dl_tot = 0, g_dl_bps = 0;
static char             g_dl_err[512];

typedef struct {
    char url[1024];
    char dest[1024];
    char sha256[128];
} DlJob;

static void* mac_dl_thread(void* arg) {
    DlJob* job = (DlJob*)arg;
    @autoreleasepool {
        NSURL* url = [NSURL URLWithString:[NSString stringWithUTF8String:job->url]];
        NSURLSessionConfiguration* cfg = [NSURLSessionConfiguration ephemeralSessionConfiguration];
        NSURLSession* sess = [NSURLSession sessionWithConfiguration:cfg];
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block NSData* resultData = nil;
        __block NSError* resultErr = nil;
        NSURLSessionDataTask* task = [sess dataTaskWithURL:url completionHandler:^(NSData* data, NSURLResponse* resp, NSError* err) {
            (void)resp;
            resultData = data;
            resultErr = err;
            dispatch_semaphore_signal(sem);
        }];
        [task resume];
        dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);

        if (g_dl_cancel || resultErr || !resultData) {
            pthread_mutex_lock(&g_dl_mtx);
            snprintf(g_dl_err, sizeof(g_dl_err), "%s", resultErr ? [[resultErr localizedDescription] UTF8String] : "Download cancelled");
            g_dl_state = HUSH_DL_ERROR;
            pthread_mutex_unlock(&g_dl_mtx);
        } else {
            pthread_mutex_lock(&g_dl_mtx);
            g_dl_rec = (uint64_t)[resultData length];
            g_dl_tot = g_dl_rec;
            g_dl_state = HUSH_DL_VERIFYING;
            pthread_mutex_unlock(&g_dl_mtx);

            int ok = 1;
            if (job->sha256[0]) {
                unsigned char digest[CC_SHA256_DIGEST_LENGTH];
                CC_SHA256([resultData bytes], (CC_LONG)[resultData length], digest);
                char hex[65];
                for (int i = 0; i < 32; i++) snprintf(hex + i * 2, 3, "%02x", digest[i]);
                hex[64] = '\0';
                if (strcasecmp(hex, job->sha256) != 0) ok = 0;
            }
            if (!ok) {
                pthread_mutex_lock(&g_dl_mtx);
                snprintf(g_dl_err, sizeof(g_dl_err), "SHA-256 verification failed");
                g_dl_state = HUSH_DL_ERROR;
                pthread_mutex_unlock(&g_dl_mtx);
            } else {
                NSString* destStr = [NSString stringWithUTF8String:job->dest];
                [[NSFileManager defaultManager] createDirectoryAtPath:[destStr stringByDeletingLastPathComponent]
                                          withIntermediateDirectories:YES attributes:nil error:nil];
                if ([resultData writeToFile:destStr atomically:YES]) {
                    g_dl_state = HUSH_DL_DONE;
                } else {
                    pthread_mutex_lock(&g_dl_mtx);
                    snprintf(g_dl_err, sizeof(g_dl_err), "Failed to write file");
                    g_dl_state = HUSH_DL_ERROR;
                    pthread_mutex_unlock(&g_dl_mtx);
                }
            }
        }
        [sess invalidateAndCancel];
    }
    free(job);
    return NULL;
}

int32_t hush_sys_download_start(const char* url, const char* dest_path, const char* expected_sha256) {
    if (!url || !dest_path) return 0;
    DlJob* job = (DlJob*)calloc(1, sizeof(DlJob));
    if (!job) return 0;
    snprintf(job->url, sizeof(job->url), "%s", url);
    snprintf(job->dest, sizeof(job->dest), "%s", dest_path);
    if (expected_sha256) snprintf(job->sha256, sizeof(job->sha256), "%s", expected_sha256);
    g_dl_cancel = 0;
    g_dl_rec = 0; g_dl_tot = 0; g_dl_bps = 0;
    g_dl_err[0] = '\0';
    g_dl_state = HUSH_DL_RUNNING;
    pthread_t tid;
    if (pthread_create(&tid, NULL, mac_dl_thread, job) == 0) {
        pthread_detach(tid);
        return 1;
    }
    free(job);
    g_dl_state = HUSH_DL_ERROR;
    return 0;
}

void hush_sys_download_pause(void) { g_dl_cancel = 1; }
void hush_sys_download_cancel(void) { g_dl_cancel = 1; }

int32_t hush_sys_download_poll(uint64_t* out_received, uint64_t* out_total, uint64_t* out_bps, char* out_err, uint64_t err_cap) {
    pthread_mutex_lock(&g_dl_mtx);
    if (out_received) *out_received = g_dl_rec;
    if (out_total)    *out_total = g_dl_tot;
    if (out_bps)      *out_bps = g_dl_bps;
    if (out_err && err_cap > 0) snprintf(out_err, err_cap, "%s", g_dl_err);
    int32_t st = g_dl_state;
    pthread_mutex_unlock(&g_dl_mtx);
    return st;
}

/* ---- Cloud Cleanup HTTPS POST ---- */
int32_t hush_sys_http_post_json(const char* url, const char* auth_header,
                                const char* extra_hdr_name, const char* extra_hdr_val,
                                const char* json_body, int32_t timeout_ms,
                                char* out_body, uint64_t out_cap, int32_t* out_status) {
    if (!url || !json_body || !out_body || out_cap == 0) return 0;
    out_body[0] = '\0';
    if (out_status) *out_status = 0;
    __block int32_t ok = 0;
    @autoreleasepool {
        NSMutableURLRequest* req = [NSMutableURLRequest requestWithURL:[NSURL URLWithString:[NSString stringWithUTF8String:url]]];
        [req setHTTPMethod:@"POST"];
        [req setTimeoutInterval:(timeout_ms > 0 ? (double)timeout_ms / 1000.0 : 20.0)];
        [req setValue:@"application/json" forHTTPHeaderField:@"Content-Type"];
        if (auth_header && auth_header[0]) {
            [req setValue:[NSString stringWithUTF8String:auth_header] forHTTPHeaderField:@"Authorization"];
        }
        if (extra_hdr_name && extra_hdr_name[0] && extra_hdr_val) {
            [req setValue:[NSString stringWithUTF8String:extra_hdr_val] forHTTPHeaderField:[NSString stringWithUTF8String:extra_hdr_name]];
        }
        [req setHTTPBody:[NSData dataWithBytes:json_body length:strlen(json_body)]];

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        NSURLSessionDataTask* task = [[NSURLSession sharedSession] dataTaskWithRequest:req completionHandler:^(NSData* data, NSURLResponse* resp, NSError* err) {
            if (!err && resp) {
                if ([resp isKindOfClass:[NSHTTPURLResponse class]] && out_status) {
                    *out_status = (int32_t)[(NSHTTPURLResponse*)resp statusCode];
                }
                if (data && [data length] > 0) {
                    size_t n = [data length];
                    if (n >= out_cap) n = out_cap - 1;
                    memcpy(out_body, [data bytes], n);
                    out_body[n] = '\0';
                }
                ok = 1;
            }
            dispatch_semaphore_signal(sem);
        }];
        [task resume];
        dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);
    }
    return ok;
}

/* ---- macOS Keychain Secrets ---- */
int32_t hush_sys_secret_set(const char* name, const char* value) {
    if (!name || !value) return 0;
    @autoreleasepool {
        NSString* acct = [NSString stringWithUTF8String:name];
        NSData* data = [NSData dataWithBytes:value length:strlen(value)];
        NSDictionary* q = @{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: @"com.hush.dictation",
            (__bridge id)kSecAttrAccount: acct,
        };
        SecItemDelete((__bridge CFDictionaryRef)q);
        NSMutableDictionary* add = [q mutableCopy];
        add[(__bridge id)kSecValueData] = data;
        return SecItemAdd((__bridge CFDictionaryRef)add, NULL) == errSecSuccess ? 1 : 0;
    }
}

int32_t hush_sys_secret_get(const char* name, char* out_buf, uint64_t out_cap) {
    if (!name || !out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    @autoreleasepool {
        NSDictionary* q = @{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: @"com.hush.dictation",
            (__bridge id)kSecAttrAccount: [NSString stringWithUTF8String:name],
            (__bridge id)kSecReturnData: @YES,
            (__bridge id)kSecMatchLimit: (__bridge id)kSecMatchLimitOne,
        };
        CFTypeRef res = NULL;
        if (SecItemCopyMatching((__bridge CFDictionaryRef)q, &res) == errSecSuccess && res) {
            NSData* data = (__bridge_transfer NSData*)res;
            size_t n = [data length];
            if (n >= out_cap) n = out_cap - 1;
            memcpy(out_buf, [data bytes], n);
            out_buf[n] = '\0';
            return (int32_t)n;
        }
    }
    return 0;
}

int32_t hush_sys_secret_delete(const char* name) {
    if (!name) return 0;
    @autoreleasepool {
        NSDictionary* q = @{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: @"com.hush.dictation",
            (__bridge id)kSecAttrAccount: [NSString stringWithUTF8String:name],
        };
        return SecItemDelete((__bridge CFDictionaryRef)q) == errSecSuccess ? 1 : 0;
    }
}

/* ---- Native Window Helpers (no-op on macOS; native traffic lights handled by pkg/ui) ---- */
int32_t hush_win_attach_custom_titlebar(int32_t titlebar_h_px, int32_t controls_w_px, int32_t dark_mode) {
    (void)titlebar_h_px; (void)controls_w_px; (void)dark_mode;
    return 1;
}
void    hush_win_set_dark_frame(int32_t dark_mode) { (void)dark_mode; }
void    hush_win_minimize(void) {}
void    hush_win_toggle_maximize(void) {}
int32_t hush_win_is_maximized(void) { return 0; }
