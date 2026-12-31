#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include <strings.h>
#include <ctype.h>
#include <unistd.h>
#include <fcntl.h>
#include <dirent.h>
#include <dlfcn.h>
#include <pthread.h>
#include <sys/stat.h>
#include <sys/file.h>
#include <sys/wait.h>

#include <alsa/asoundlib.h>
#include <curl/curl.h>
#include <openssl/evp.h>

#include "../hush_native.h"
#include "../hush_dsp_posix.h"
#include "../hush_noise_posix.h"

/* ============================================================================
 * 1. Global Hotkey Engine (X11 dynamic dlopen polling fallback)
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
static volatile int32_t g_hk_active = 0;
static volatile int32_t g_hk_running = 0;
static volatile int32_t g_hk_cancel_armed = 0;
static volatile int32_t g_hk_capture_target = -1;
static pthread_t        g_hk_thread;

typedef struct {
    int32_t need_super;
    int32_t need_ctrl;
    int32_t need_alt;
    int32_t need_shift;
    unsigned long keysym;
    int32_t valid;
} LinuxShortcut;

static LinuxShortcut g_sc_trans = {0};
static LinuxShortcut g_sc_cancel = {0};
static LinuxShortcut g_sc_paste = {0};
static LinuxShortcut g_sc_mute = {0};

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

static unsigned long keysym_for_token(const char* tok) {
    if (strcasecmp(tok, "space") == 0) return 0x0020;
    if (strcasecmp(tok, "esc") == 0 || strcasecmp(tok, "escape") == 0) return 0xff1b;
    if (strcasecmp(tok, "tab") == 0) return 0xff09;
    if (strcasecmp(tok, "enter") == 0 || strcasecmp(tok, "return") == 0) return 0xff0d;
    if (strlen(tok) == 1) return (unsigned long)tolower((unsigned char)tok[0]);
    if ((tok[0] == 'f' || tok[0] == 'F') && tok[1]) {
        int fn = atoi(tok + 1);
        if (fn >= 1 && fn <= 12) return (unsigned long)(0xffbe + fn - 1);
    }
    return 0;
}

static LinuxShortcut parse_linux_shortcut(const char* spec) {
    LinuxShortcut sc;
    memset(&sc, 0, sizeof(sc));
    if (!spec || !spec[0]) return sc;
    char buf[128];
    snprintf(buf, sizeof(buf), "%s", spec);
    char* save = NULL;
    for (char* tok = strtok_r(buf, "+", &save); tok; tok = strtok_r(NULL, "+", &save)) {
        while (*tok == ' ') tok++;
        size_t len = strlen(tok);
        while (len > 0 && tok[len - 1] == ' ') tok[--len] = '\0';
        if (strcasecmp(tok, "win") == 0 || strcasecmp(tok, "super") == 0 || strcasecmp(tok, "meta") == 0 || strcasecmp(tok, "cmd") == 0) {
            sc.need_super = 1;
        } else if (strcasecmp(tok, "ctrl") == 0 || strcasecmp(tok, "control") == 0 || strcasecmp(tok, "ctrl_left") == 0 || strcasecmp(tok, "ctrl_right") == 0) {
            sc.need_ctrl = 1;
        } else if (strcasecmp(tok, "alt") == 0 || strcasecmp(tok, "option") == 0 || strcasecmp(tok, "right_alt") == 0 || strcasecmp(tok, "left_alt") == 0 || strcasecmp(tok, "alt_right") == 0 || strcasecmp(tok, "alt_left") == 0) {
            sc.need_alt = 1;
        } else if (strcasecmp(tok, "shift") == 0 || strcasecmp(tok, "shift_left") == 0 || strcasecmp(tok, "shift_right") == 0) {
            sc.need_shift = 1;
        } else {
            sc.keysym = keysym_for_token(tok);
        }
    }
    sc.valid = (sc.need_super || sc.need_ctrl || sc.need_alt || sc.need_shift || sc.keysym != 0) ? 1 : 0;
    return sc;
}

typedef void* (*pfn_XOpenDisplay)(const char*);
typedef int   (*pfn_XCloseDisplay)(void*);
typedef int   (*pfn_XQueryKeymap)(void*, char[32]);
typedef unsigned int (*pfn_XKeysymToKeycode)(void*, unsigned long);

static int key_is_down(const char km[32], unsigned int kc) {
    if (kc == 0 || kc >= 256) return 0;
    return (km[kc >> 3] & (1 << (kc & 7))) != 0;
}

static void* linux_hk_thread(void* arg) {
    (void)arg;
    void* libx11 = dlopen("libX11.so.6", RTLD_LAZY);
    if (!libx11) return NULL;
    pfn_XOpenDisplay     fn_open  = (pfn_XOpenDisplay)dlsym(libx11, "XOpenDisplay");
    pfn_XCloseDisplay    fn_close = (pfn_XCloseDisplay)dlsym(libx11, "XCloseDisplay");
    pfn_XQueryKeymap     fn_qm    = (pfn_XQueryKeymap)dlsym(libx11, "XQueryKeymap");
    pfn_XKeysymToKeycode fn_k2c   = (pfn_XKeysymToKeycode)dlsym(libx11, "XKeysymToKeycode");
    if (!fn_open || !fn_close || !fn_qm || !fn_k2c) { dlclose(libx11); return NULL; }

    void* dpy = fn_open(NULL);
    if (!dpy) { dlclose(libx11); return NULL; }

    unsigned int kc_lctrl = fn_k2c(dpy, 0xffe3), kc_rctrl = fn_k2c(dpy, 0xffe4);
    unsigned int kc_lalt  = fn_k2c(dpy, 0xffe9), kc_ralt  = fn_k2c(dpy, 0xffea);
    unsigned int kc_lshf  = fn_k2c(dpy, 0xffe1), kc_rshf  = fn_k2c(dpy, 0xffe2);
    unsigned int kc_lsup  = fn_k2c(dpy, 0xffeb), kc_rsup  = fn_k2c(dpy, 0xffec);
    unsigned int kc_esc   = fn_k2c(dpy, 0xff1b);

    static const struct { const char* tok; unsigned long sym; } cap_keys[] = {
        {"space", 0x0020}, {"tab", 0xff09}, {"enter", 0xff0d},
        {"a",'a'},{"b",'b'},{"c",'c'},{"d",'d'},{"e",'e'},{"f",'f'},{"g",'g'},{"h",'h'},{"i",'i'},
        {"j",'j'},{"k",'k'},{"l",'l'},{"m",'m'},{"n",'n'},{"o",'o'},{"p",'p'},{"q",'q'},{"r",'r'},
        {"s",'s'},{"t",'t'},{"u",'u'},{"v",'v'},{"w",'w'},{"x",'x'},{"y",'y'},{"z",'z'},
        {"0",'0'},{"1",'1'},{"2",'2'},{"3",'3'},{"4",'4'},{"5",'5'},{"6",'6'},{"7",'7'},{"8",'8'},{"9",'9'},
        {"f1",0xffbe},{"f2",0xffbf},{"f3",0xffc0},{"f4",0xffc1},{"f5",0xffc2},{"f6",0xffc3},
        {"f7",0xffc4},{"f8",0xffc5},{"f9",0xffc6},{"f10",0xffc7},{"f11",0xffc8},{"f12",0xffc9},
    };
    const size_t n_cap_keys = sizeof(cap_keys) / sizeof(cap_keys[0]);

    g_hk_active = 1;
    int prev_trans = 0, prev_cancel = 0, prev_paste = 0, prev_mute = 0;
    char prev_km[32];
    memset(prev_km, 0, sizeof(prev_km));

    while (g_hk_running) {
        char km[32];
        memset(km, 0, sizeof(km));
        fn_qm(dpy, km);

        int ctrl  = key_is_down(km, kc_lctrl) || key_is_down(km, kc_rctrl);
        int alt   = key_is_down(km, kc_lalt)  || key_is_down(km, kc_ralt);
        int shift = key_is_down(km, kc_lshf)  || key_is_down(km, kc_rshf);
        int super = key_is_down(km, kc_lsup)  || key_is_down(km, kc_rsup);

        if (g_hk_capture_target >= 0) {
            if (key_is_down(km, kc_esc) && !key_is_down(prev_km, kc_esc)) {
                int32_t t = g_hk_capture_target;
                g_hk_capture_target = -1;
                hk_push(HUSH_HK_CAPTURE_CANCEL, t, "");
            } else {
                for (size_t i = 0; i < n_cap_keys; i++) {
                    unsigned int kc = fn_k2c(dpy, cap_keys[i].sym);
                    if (key_is_down(km, kc) && !key_is_down(prev_km, kc)) {
                        char desc[128] = {0};
                        if (ctrl)  strcat(desc, "ctrl+");
                        if (alt)   strcat(desc, "alt+");
                        if (shift) strcat(desc, "shift+");
                        if (super) strcat(desc, "win+");
                        strcat(desc, cap_keys[i].tok);
                        int32_t t = g_hk_capture_target;
                        g_hk_capture_target = -1;
                        hk_push(HUSH_HK_CAPTURE_DONE, t, desc);
                        break;
                    }
                }
            }
            memcpy(prev_km, km, sizeof(km));
            usleep(12000);
            continue;
        }

        int t_now = g_sc_trans.valid
            && (!g_sc_trans.need_ctrl  || ctrl)
            && (!g_sc_trans.need_alt   || alt)
            && (!g_sc_trans.need_shift || shift)
            && (!g_sc_trans.need_super || super)
            && (g_sc_trans.keysym == 0 || key_is_down(km, fn_k2c(dpy, g_sc_trans.keysym)));

        if (t_now && !prev_trans) hk_push(HUSH_HK_TRANSCRIBE_DOWN, 0, NULL);
        else if (!t_now && prev_trans) hk_push(HUSH_HK_TRANSCRIBE_UP, 0, NULL);
        prev_trans = t_now;

        int c_now = g_hk_cancel_armed && g_sc_cancel.valid
            && (!g_sc_cancel.need_ctrl  || ctrl)
            && (!g_sc_cancel.need_alt   || alt)
            && (!g_sc_cancel.need_shift || shift)
            && (!g_sc_cancel.need_super || super)
            && (g_sc_cancel.keysym == 0 || key_is_down(km, fn_k2c(dpy, g_sc_cancel.keysym)));
        if (c_now && !prev_cancel) hk_push(HUSH_HK_CANCEL, 0, NULL);
        prev_cancel = c_now;

        int p_now = g_sc_paste.valid
            && (!g_sc_paste.need_ctrl  || ctrl)
            && (!g_sc_paste.need_alt   || alt)
            && (!g_sc_paste.need_shift || shift)
            && (!g_sc_paste.need_super || super)
            && (g_sc_paste.keysym == 0 || key_is_down(km, fn_k2c(dpy, g_sc_paste.keysym)));
        if (p_now && !prev_paste) hk_push(HUSH_HK_PASTE_LAST, 0, NULL);
        prev_paste = p_now;

        int m_now = g_sc_mute.valid
            && (!g_sc_mute.need_ctrl  || ctrl)
            && (!g_sc_mute.need_alt   || alt)
            && (!g_sc_mute.need_shift || shift)
            && (!g_sc_mute.need_super || super)
            && (g_sc_mute.keysym == 0 || key_is_down(km, fn_k2c(dpy, g_sc_mute.keysym)));
        if (m_now && !prev_mute) hk_push(HUSH_HK_MUTE, 0, NULL);
        prev_mute = m_now;

        memcpy(prev_km, km, sizeof(km));
        usleep(12000);
    }

    g_hk_active = 0;
    fn_close(dpy);
    dlclose(libx11);
    return NULL;
}

int32_t hush_hotkey_init(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side) {
    (void)alt_side;
    g_sc_trans  = parse_linux_shortcut(transcribe);
    g_sc_cancel = parse_linux_shortcut(cancel);
    g_sc_paste  = parse_linux_shortcut(paste_last);
    if (!g_hk_running) {
        g_hk_running = 1;
        pthread_create(&g_hk_thread, NULL, linux_hk_thread, NULL);
    }
    return 1;
}

void hush_hotkey_shutdown(void) {
    if (g_hk_running) {
        g_hk_running = 0;
        pthread_join(g_hk_thread, NULL);
    }
}

void hush_hotkey_update(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side) {
    (void)alt_side;
    g_sc_trans  = parse_linux_shortcut(transcribe);
    g_sc_cancel = parse_linux_shortcut(cancel);
    g_sc_paste  = parse_linux_shortcut(paste_last);
}

void hush_hotkey_set_mute(const char* shortcut) {
    g_sc_mute = parse_linux_shortcut(shortcut);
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
 * 2. ALSA 16 kHz Mono Audio Capture + Chimes
 * ========================================================================== */

#define MAX_AUDIO_DEVS 32
typedef struct {
    char name[256];
    int32_t flags;
} LinuxAudioDev;

static LinuxAudioDev    g_devs[MAX_AUDIO_DEVS];
static int32_t          g_dev_count = 0;
static volatile int32_t g_capturing = 0;
static pthread_t        g_cap_thread;
static int32_t          g_cap_thread_active = 0;
static char             g_cap_dev_name[128] = "default";

int32_t hush_audio_refresh_devices(void) {
    g_dev_count = 0;
    snprintf(g_devs[0].name, sizeof(g_devs[0].name), "default");
    g_devs[0].flags = 1;
    g_dev_count = 1;

    void** hints = NULL;
    if (snd_device_name_hint(-1, "pcm", &hints) == 0 && hints) {
        for (void** p = hints; *p && g_dev_count < MAX_AUDIO_DEVS; p++) {
            char* name = snd_device_name_get_hint(*p, "NAME");
            char* ioid = snd_device_name_get_hint(*p, "IOID");
            if (name && strcmp(name, "default") != 0 && strcmp(name, "null") != 0 && (!ioid || strcmp(ioid, "Input") == 0)) {
                snprintf(g_devs[g_dev_count].name, sizeof(g_devs[g_dev_count].name), "%s", name);
                g_devs[g_dev_count].flags = strcasestr(name, "blue") ? 2 : 0;
                g_dev_count++;
            }
            if (name) free(name);
            if (ioid) free(ioid);
        }
        snd_device_name_free_hint(hints);
    }
    return g_dev_count;
}

int32_t hush_audio_device_count(void) { return g_dev_count; }
int32_t hush_audio_device_name(int32_t idx, char* out_buf, uint64_t out_cap) {
    if (idx < 0 || idx >= g_dev_count || !out_buf || out_cap == 0) return 0;
    snprintf(out_buf, out_cap, "%s", g_devs[idx].name);
    return (int32_t)strlen(out_buf);
}
int32_t hush_audio_device_flags(int32_t idx) {
    return (idx >= 0 && idx < g_dev_count) ? g_devs[idx].flags : 0;
}

static void* alsa_cap_thread(void* arg) {
    (void)arg;
    snd_pcm_t* pcm = NULL;
    const char* dev = g_cap_dev_name[0] ? g_cap_dev_name : "default";
    if (snd_pcm_open(&pcm, dev, SND_PCM_STREAM_CAPTURE, 0) < 0) {
        if (strcmp(dev, "default") != 0) {
            if (snd_pcm_open(&pcm, "default", SND_PCM_STREAM_CAPTURE, 0) < 0) {
                g_capturing = 0;
                return NULL;
            }
        } else {
            g_capturing = 0;
            return NULL;
        }
    }

    int use_float = 1;
    if (snd_pcm_set_params(pcm, SND_PCM_FORMAT_FLOAT_LE, SND_PCM_ACCESS_RW_INTERLEAVED, 1, HUSH_TARGET_SR, 1, 40000) < 0) {
        use_float = 0;
        if (snd_pcm_set_params(pcm, SND_PCM_FORMAT_S16_LE, SND_PCM_ACCESS_RW_INTERLEAVED, 1, HUSH_TARGET_SR, 1, 40000) < 0) {
            snd_pcm_close(pcm);
            g_capturing = 0;
            return NULL;
        }
    }

    float fbuf[256];
    int16_t sbuf[256];
    while (g_capturing) {
        snd_pcm_sframes_t got = use_float ? snd_pcm_readi(pcm, fbuf, 256) : snd_pcm_readi(pcm, sbuf, 256);
        if (got < 0) {
            snd_pcm_recover(pcm, (int)got, 1);
            continue;
        }
        if (got > 0) {
            if (!use_float) {
                for (snd_pcm_sframes_t i = 0; i < got; i++) fbuf[i] = (float)sbuf[i] / 32768.0f;
            }
            hush_noise_posix_process(fbuf, (int32_t)got);
        }
    }

    snd_pcm_close(pcm);
    g_live_level = 0.0f;
    return NULL;
}

void hush_audio_warmup(const char* preferred_name, int32_t avoid_bluetooth) {
    (void)preferred_name; (void)avoid_bluetooth;
}

int32_t hush_audio_start_capture(const char* preferred_name, int32_t avoid_bluetooth, int32_t other_audio_mode) {
    (void)avoid_bluetooth; (void)other_audio_mode;
    if (g_capturing) hush_audio_stop_capture();
    hush_pcm_clear();
    hush_dsp_reset();
    if (preferred_name && preferred_name[0] && strcasecmp(preferred_name, "default") != 0) {
        snprintf(g_cap_dev_name, sizeof(g_cap_dev_name), "%s", preferred_name);
    } else {
        snprintf(g_cap_dev_name, sizeof(g_cap_dev_name), "default");
    }
    hush_noise_posix_capture_start(g_cap_dev_name);
    g_capturing = 1;
    if (pthread_create(&g_cap_thread, NULL, alsa_cap_thread, NULL) == 0) {
        g_cap_thread_active = 1;
        return 1;
    }
    g_capturing = 0;
    hush_noise_posix_capture_stop();
    return 0;
}

int32_t hush_audio_stop_capture(void) {
    g_capturing = 0;
    if (g_cap_thread_active) {
        pthread_join(g_cap_thread, NULL);
        g_cap_thread_active = 0;
    }
    hush_noise_posix_capture_stop();
    g_live_level = 0.0f;
    return 1;
}

int32_t hush_audio_is_capturing(void) { return g_capturing; }

int32_t hush_audio_play_chime(const char* wav_path, float volume) {
    if (!wav_path || !wav_path[0] || volume <= 0.001f) return 0;
    if (strncmp(wav_path, "synth:", 6) == 0) return 1;
    if (access(wav_path, R_OK) != 0) return 0;
    while (waitpid(-1, NULL, WNOHANG) > 0) {}
    float clamped = volume > 1.0f ? 1.0f : volume;
    int pa_vol = (int)(clamped * 65536.0f);
    if (pa_vol < 1) pa_vol = 1;
    char vol_arg[32];
    snprintf(vol_arg, sizeof(vol_arg), "--volume=%d", pa_vol);
    pid_t pid = fork();
    if (pid == 0) {
        pid_t grand = fork();
        if (grand == 0) {
            int devnull = open("/dev/null", O_WRONLY);
            if (devnull >= 0) { dup2(devnull, 1); dup2(devnull, 2); close(devnull); }
            execlp("paplay", "paplay", vol_arg, wav_path, (char*)NULL);
            execlp("aplay", "aplay", "-q", wav_path, (char*)NULL);
            _exit(127);
        }
        _exit(0);
    }
    if (pid > 0) {
        waitpid(pid, NULL, 0);
        return 1;
    }
    return 0;
}

/* ============================================================================
 * 3. System / Clipboard / Paste / libcurl Downloads / OpenSSL SHA-256 / Secrets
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
    const char* xdg = getenv("XDG_DATA_HOME");
    const char* home = getenv("HOME");
    if (xdg && xdg[0]) snprintf(out_buf, out_cap, "%s/hush", xdg);
    else if (home && home[0]) snprintf(out_buf, out_cap, "%s/.local/share/hush", home);
    else snprintf(out_buf, out_cap, "/tmp/hush");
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
    char exe[1024];
    ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);
    if (n <= 0) {
        snprintf(out_buf, out_cap, "/usr/share/hush");
        return (int32_t)strlen(out_buf);
    }
    exe[n] = '\0';
    char* slash = strrchr(exe, '/');
    if (slash) *slash = '\0';

    char probe[1100];
    snprintf(probe, sizeof(probe), "%s/assets", exe);
    struct stat st;
    if (stat(probe, &st) == 0 && S_ISDIR(st.st_mode)) {
        snprintf(out_buf, out_cap, "%s", exe);
        return (int32_t)strlen(out_buf);
    }
    if (stat("/usr/share/hush/assets", &st) == 0 && S_ISDIR(st.st_mode)) {
        snprintf(out_buf, out_cap, "/usr/share/hush");
        return (int32_t)strlen(out_buf);
    }
    snprintf(out_buf, out_cap, "%s", exe);
    return (int32_t)strlen(out_buf);
}

int32_t hush_sys_work_area(int32_t* out_x, int32_t* out_y, int32_t* out_w, int32_t* out_h) {
    if (out_x) *out_x = 0;
    if (out_y) *out_y = 0;
    if (out_w) *out_w = 1920;
    if (out_h) *out_h = 1040;
    return 1;
}

int32_t hush_sys_foreground_app(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    return 0;
}

static int run_pipe_stdin(const char* cmd, const char* data) {
    FILE* p = popen(cmd, "w");
    if (!p) return 0;
    size_t len = strlen(data);
    fwrite(data, 1, len, p);
    return pclose(p) == 0 ? 1 : 0;
}

int32_t hush_sys_copy_clipboard(const char* utf8_text) {
    if (!utf8_text) return 0;
    if (getenv("WAYLAND_DISPLAY")) {
        if (run_pipe_stdin("wl-copy 2>/dev/null", utf8_text)) return 1;
    }
    if (run_pipe_stdin("xclip -selection clipboard 2>/dev/null", utf8_text)) return 1;
    if (run_pipe_stdin("xsel --clipboard --input 2>/dev/null", utf8_text)) return 1;
    return 0;
}

int32_t hush_sys_deliver_text(const char* utf8_text, int32_t paste_method, int32_t restore_clipboard,
                              int32_t delay_ms, int32_t after_ms, int32_t auto_submit, int32_t submit_key) {
    (void)restore_clipboard; (void)after_ms;
    if (!utf8_text || !utf8_text[0]) return 0;
    hush_sys_copy_clipboard(utf8_text);
    if (paste_method == 4) return 1;
    if (delay_ms > 0) usleep((useconds_t)delay_ms * 1000);

    const char* key_cmd = "xdotool key --clearmodifiers ctrl+v 2>/dev/null";
    if (paste_method == 1) key_cmd = "xdotool key --clearmodifiers ctrl+shift+v 2>/dev/null";
    else if (paste_method == 2) key_cmd = "xdotool key --clearmodifiers shift+Insert 2>/dev/null";
    (void)system(key_cmd);

    if (auto_submit) {
        usleep(45000);
        if (submit_key == 1)      (void)system("xdotool key --clearmodifiers ctrl+Return 2>/dev/null");
        else if (submit_key == 2) (void)system("xdotool key --clearmodifiers shift+Return 2>/dev/null");
        else                      (void)system("xdotool key --clearmodifiers Return 2>/dev/null");
    }
    return 1;
}

int32_t hush_sys_set_autostart(int32_t enabled, int32_t start_hidden) {
    const char* home = getenv("HOME");
    if (!home) return 0;
    char dir[512], desktop[600];
    snprintf(dir, sizeof(dir), "%s/.config/autostart", home);
    ensure_dir_p(dir);
    snprintf(desktop, sizeof(desktop), "%s/hush.desktop", dir);
    if (!enabled) {
        unlink(desktop);
        return 1;
    }
    char exe[1024];
    ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);
    if (n <= 0) snprintf(exe, sizeof(exe), "/usr/bin/hush");
    else exe[n] = '\0';
    FILE* f = fopen(desktop, "w");
    if (!f) return 0;
    fprintf(f, "[Desktop Entry]\nType=Application\nName=Hush\nExec=%s%s\nIcon=hush\nX-GNOME-Autostart-enabled=true\n",
            exe, start_hidden ? " --hidden" : "");
    fclose(f);
    return 1;
}

int32_t hush_sys_open_path(const char* utf8_path) {
    if (!utf8_path || !utf8_path[0]) return 0;
    pid_t pid = fork();
    if (pid == 0) {
        execlp("xdg-open", "xdg-open", utf8_path, (char*)NULL);
        _exit(127);
    }
    return pid > 0 ? 1 : 0;
}

int32_t hush_sys_delete_file(const char* utf8_path) {
    if (!utf8_path || !utf8_path[0]) return 0;
    return unlink(utf8_path) == 0 ? 1 : 0;
}

int32_t hush_sys_pick_audio_file(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    FILE* p = popen("zenity --file-selection --title='Select audio file' --file-filter='Audio | *.wav *.mp3 *.flac *.ogg *.m4a' 2>/dev/null", "r");
    if (!p) return 0;
    if (fgets(out_buf, (int)out_cap, p)) {
        size_t len = strlen(out_buf);
        while (len > 0 && (out_buf[len - 1] == '\n' || out_buf[len - 1] == '\r')) out_buf[--len] = '\0';
    }
    pclose(p);
    return (int32_t)strlen(out_buf);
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

/* ---- Tray Stub ---- */
int32_t hush_sys_tray_init(const char* icon_path) { (void)icon_path; return 1; }
void    hush_sys_tray_set_state(int32_t state, const char* tooltip) { (void)state; (void)tooltip; }
/* ---- Universal Microphone Mute (PipeWire/PulseAudio pactl + ALSA mixer fallback) ---- */
static int linux_source_is_safe_name(const char* s) {
    if (!s || !s[0]) return 0;
    for (const char* p = s; *p; p++) {
        unsigned char c = (unsigned char)*p;
        if (!(isalnum(c) || c == '.' || c == '_' || c == '-' || c == ':')) return 0;
    }
    return 1;
}

static int32_t linux_mic_mute_pactl(int32_t toggle) {
    FILE* p = popen("pactl list short sources 2>/dev/null", "r");
    if (!p) return -1;
    char names[MAX_AUDIO_DEVS][256];
    int32_t total = 0;
    char line[512];
    while (fgets(line, sizeof(line), p) && total < MAX_AUDIO_DEVS) {
        char* tab1 = strchr(line, '\t');
        if (!tab1) continue;
        char* name = tab1 + 1;
        char* tab2 = strchr(name, '\t');
        if (tab2) *tab2 = '\0';
        size_t len = strlen(name);
        if (len == 0 || (len > 8 && strcmp(name + len - 8, ".monitor") == 0)) continue;
        if (!linux_source_is_safe_name(name)) continue;
        snprintf(names[total], sizeof(names[total]), "%s", name);
        total++;
    }
    pclose(p);
    if (total == 0) return -1;

    int32_t muted = 0;
    for (int32_t i = 0; i < total; i++) {
        char cmd[384], out[128] = {0};
        snprintf(cmd, sizeof(cmd), "pactl get-source-mute '%s' 2>/dev/null", names[i]);
        FILE* gp = popen(cmd, "r");
        if (!gp) return -2;
        if (fgets(out, sizeof(out), gp) && strcasestr(out, "yes")) muted++;
        pclose(gp);
    }
    if (!toggle) {
        if (muted == 0) return 0;
        if (muted == total) return 1;
        return 2;
    }
    int32_t want_mute = (muted == total) ? 0 : 1;
    int32_t failed = 0;
    for (int32_t i = 0; i < total; i++) {
        char cmd[384];
        snprintf(cmd, sizeof(cmd), "pactl set-source-mute '%s' %d 2>/dev/null", names[i], want_mute);
        if (system(cmd) != 0) failed++;
    }
    return failed ? -2 : want_mute;
}

static int32_t linux_mic_mute_alsa(int32_t toggle) {
    snd_mixer_t* mixer = NULL;
    if (snd_mixer_open(&mixer, 0) < 0) return -1;
    if (snd_mixer_attach(mixer, "default") < 0
        || snd_mixer_selem_register(mixer, NULL, NULL) < 0
        || snd_mixer_load(mixer) < 0) {
        snd_mixer_close(mixer);
        return -1;
    }
    snd_mixer_elem_t* elems[MAX_AUDIO_DEVS];
    int32_t total = 0, muted = 0;
    for (snd_mixer_elem_t* e = snd_mixer_first_elem(mixer); e && total < MAX_AUDIO_DEVS; e = snd_mixer_elem_next(e)) {
        if (snd_mixer_selem_is_active(e) && snd_mixer_selem_has_capture_switch(e)) {
            int val = 1;
            if (snd_mixer_selem_get_capture_switch(e, SND_MIXER_SCHN_FRONT_LEFT, &val) == 0) {
                elems[total++] = e;
                if (val == 0) muted++;
            }
        }
    }
    if (total == 0) { snd_mixer_close(mixer); return -1; }
    if (!toggle) {
        snd_mixer_close(mixer);
        if (muted == 0) return 0;
        if (muted == total) return 1;
        return 2;
    }
    int32_t want_mute = (muted == total) ? 0 : 1;
    int32_t failed = 0;
    for (int32_t i = 0; i < total; i++) {
        if (snd_mixer_selem_set_capture_switch_all(elems[i], want_mute ? 0 : 1) < 0) failed++;
    }
    snd_mixer_close(mixer);
    return failed ? -2 : want_mute;
}

int32_t hush_mic_mute(int32_t toggle) {
    int32_t r = linux_mic_mute_pactl(toggle);
    if (r != -1) return r;
    return linux_mic_mute_alsa(toggle);
}
int32_t hush_sys_tray_poll(void) { return HUSH_TRAY_NONE; }
void    hush_sys_tray_shutdown(void) {}

/* ---- Download Manager (libcurl + OpenSSL SHA-256) ---- */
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

typedef struct {
    FILE*       fp;
    EVP_MD_CTX* md;
    uint64_t    t0;
} DlWriteCtx;

static size_t dl_write_cb(void* ptr, size_t size, size_t nmemb, void* ud) {
    if (g_dl_cancel) return 0;
    DlWriteCtx* ctx = (DlWriteCtx*)ud;
    size_t bytes = size * nmemb;
    if (ctx->md) EVP_DigestUpdate(ctx->md, ptr, bytes);
    size_t w = fwrite(ptr, 1, bytes, ctx->fp);
    pthread_mutex_lock(&g_dl_mtx);
    g_dl_rec += w;
    uint64_t dt = hush_posix_now_ms() - ctx->t0;
    if (dt > 0) g_dl_bps = (g_dl_rec * 1000ULL) / dt;
    pthread_mutex_unlock(&g_dl_mtx);
    return w;
}

static int dl_prog_cb(void* ud, curl_off_t dltotal, curl_off_t dlnow, curl_off_t ultotal, curl_off_t ulnow) {
    (void)ud; (void)dlnow; (void)ultotal; (void)ulnow;
    if (dltotal > 0) {
        pthread_mutex_lock(&g_dl_mtx);
        g_dl_tot = (uint64_t)dltotal;
        pthread_mutex_unlock(&g_dl_mtx);
    }
    return g_dl_cancel ? 1 : 0;
}

static void* linux_dl_thread(void* arg) {
    DlJob* job = (DlJob*)arg;
    char part[1080];
    snprintf(part, sizeof(part), "%s.part", job->dest);
    char parent[1024];
    snprintf(parent, sizeof(parent), "%s", job->dest);
    char* sl = strrchr(parent, '/');
    if (sl) { *sl = '\0'; ensure_dir_p(parent); }

    FILE* fp = fopen(part, "wb");
    if (!fp) {
        pthread_mutex_lock(&g_dl_mtx);
        snprintf(g_dl_err, sizeof(g_dl_err), "Cannot open destination file");
        g_dl_state = HUSH_DL_ERROR;
        pthread_mutex_unlock(&g_dl_mtx);
        free(job);
        return NULL;
    }

    EVP_MD_CTX* md = EVP_MD_CTX_new();
    if (md) EVP_DigestInit_ex(md, EVP_sha256(), NULL);
    DlWriteCtx wctx = { fp, md, hush_posix_now_ms() };

    CURL* curl = curl_easy_init();
    CURLcode res = CURLE_FAILED_INIT;
    if (curl) {
        curl_easy_setopt(curl, CURLOPT_URL, job->url);
        curl_easy_setopt(curl, CURLOPT_FOLLOWLOCATION, 1L);
        curl_easy_setopt(curl, CURLOPT_WRITEFUNCTION, dl_write_cb);
        curl_easy_setopt(curl, CURLOPT_WRITEDATA, &wctx);
        curl_easy_setopt(curl, CURLOPT_XFERINFOFUNCTION, dl_prog_cb);
        curl_easy_setopt(curl, CURLOPT_NOPROGRESS, 0L);
        curl_easy_setopt(curl, CURLOPT_FAILONERROR, 1L);
        res = curl_easy_perform(curl);
        curl_easy_cleanup(curl);
    }
    fclose(fp);

    if (res != CURLE_OK || g_dl_cancel) {
        unlink(part);
        if (md) EVP_MD_CTX_free(md);
        pthread_mutex_lock(&g_dl_mtx);
        snprintf(g_dl_err, sizeof(g_dl_err), "%s", g_dl_cancel ? "Cancelled" : curl_easy_strerror(res));
        g_dl_state = HUSH_DL_ERROR;
        pthread_mutex_unlock(&g_dl_mtx);
        free(job);
        return NULL;
    }

    int sha_ok = 1;
    if (job->sha256[0] && md) {
        g_dl_state = HUSH_DL_VERIFYING;
        unsigned char dig[32];
        unsigned int dlen = 0;
        EVP_DigestFinal_ex(md, dig, &dlen);
        char hex[65];
        for (int i = 0; i < 32; i++) snprintf(hex + i * 2, 3, "%02x", dig[i]);
        hex[64] = '\0';
        if (strcasecmp(hex, job->sha256) != 0) sha_ok = 0;
    }
    if (md) EVP_MD_CTX_free(md);

    if (!sha_ok) {
        unlink(part);
        pthread_mutex_lock(&g_dl_mtx);
        snprintf(g_dl_err, sizeof(g_dl_err), "SHA-256 verification failed");
        g_dl_state = HUSH_DL_ERROR;
        pthread_mutex_unlock(&g_dl_mtx);
    } else if (rename(part, job->dest) == 0) {
        g_dl_state = HUSH_DL_DONE;
    } else {
        unlink(part);
        pthread_mutex_lock(&g_dl_mtx);
        snprintf(g_dl_err, sizeof(g_dl_err), "Failed to finalize model file");
        g_dl_state = HUSH_DL_ERROR;
        pthread_mutex_unlock(&g_dl_mtx);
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
    g_dl_cancel = 0; g_dl_rec = 0; g_dl_tot = 0; g_dl_bps = 0; g_dl_err[0] = '\0';
    g_dl_state = HUSH_DL_RUNNING;
    pthread_t tid;
    if (pthread_create(&tid, NULL, linux_dl_thread, job) == 0) {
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

typedef struct {
    char*    buf;
    uint64_t cap;
    uint64_t len;
} MemBuf;

static size_t mem_write_cb(void* ptr, size_t size, size_t nmemb, void* ud) {
    MemBuf* mb = (MemBuf*)ud;
    size_t n = size * nmemb;
    if (mb->len + n >= mb->cap) n = (mb->cap > mb->len + 1) ? (mb->cap - mb->len - 1) : 0;
    if (n > 0) {
        memcpy(mb->buf + mb->len, ptr, n);
        mb->len += n;
        mb->buf[mb->len] = '\0';
    }
    return size * nmemb;
}

int32_t hush_sys_http_post_json(const char* url, const char* auth_header,
                                const char* extra_hdr_name, const char* extra_hdr_val,
                                const char* json_body, int32_t timeout_ms,
                                char* out_body, uint64_t out_cap, int32_t* out_status) {
    if (!url || !json_body || !out_body || out_cap == 0) return 0;
    out_body[0] = '\0';
    if (out_status) *out_status = 0;

    CURL* curl = curl_easy_init();
    if (!curl) return 0;
    struct curl_slist* hdrs = NULL;
    hdrs = curl_slist_append(hdrs, "Content-Type: application/json");
    if (auth_header && auth_header[0]) {
        char line[512];
        snprintf(line, sizeof(line), "Authorization: %s", auth_header);
        hdrs = curl_slist_append(hdrs, line);
    }
    if (extra_hdr_name && extra_hdr_name[0] && extra_hdr_val) {
        char line[512];
        snprintf(line, sizeof(line), "%s: %s", extra_hdr_name, extra_hdr_val);
        hdrs = curl_slist_append(hdrs, line);
    }
    MemBuf mb = { out_body, out_cap, 0 };
    curl_easy_setopt(curl, CURLOPT_URL, url);
    curl_easy_setopt(curl, CURLOPT_HTTPHEADER, hdrs);
    curl_easy_setopt(curl, CURLOPT_POSTFIELDS, json_body);
    curl_easy_setopt(curl, CURLOPT_TIMEOUT_MS, (long)(timeout_ms > 0 ? timeout_ms : 20000));
    curl_easy_setopt(curl, CURLOPT_WRITEFUNCTION, mem_write_cb);
    curl_easy_setopt(curl, CURLOPT_WRITEDATA, &mb);
    CURLcode res = curl_easy_perform(curl);
    long code = 0;
    curl_easy_getinfo(curl, CURLINFO_RESPONSE_CODE, &code);
    if (out_status) *out_status = (int32_t)code;
    curl_slist_free_all(hdrs);
    curl_easy_cleanup(curl);
    return res == CURLE_OK ? 1 : 0;
}

/* ---- Local 0600 Secrets Store (~/.config/hush/secrets.conf) ---- */
static void secrets_path(char* out, size_t cap) {
    const char* home = getenv("HOME");
    char dir[512];
    snprintf(dir, sizeof(dir), "%s/.config/hush", home ? home : "/tmp");
    ensure_dir_p(dir);
    snprintf(out, cap, "%s/secrets.conf", dir);
}

int32_t hush_sys_secret_set(const char* name, const char* value) {
    if (!name || !value) return 0;
    char p[600];
    secrets_path(p, sizeof(p));
    char lines[64][1024];
    int n = 0, replaced = 0;
    FILE* f = fopen(p, "r");
    if (f) {
        char buf[1024];
        size_t klen = strlen(name);
        while (fgets(buf, sizeof(buf), f) && n < 63) {
            if (strncmp(buf, name, klen) == 0 && buf[klen] == '=') {
                snprintf(lines[n++], sizeof(lines[0]), "%s=%s\n", name, value);
                replaced = 1;
            } else {
                snprintf(lines[n++], sizeof(lines[0]), "%s", buf);
            }
        }
        fclose(f);
    }
    if (!replaced && n < 64) snprintf(lines[n++], sizeof(lines[0]), "%s=%s\n", name, value);
    int fd = open(p, O_CREAT | O_WRONLY | O_TRUNC, 0600);
    if (fd < 0) return 0;
    f = fdopen(fd, "w");
    if (!f) { close(fd); return 0; }
    for (int i = 0; i < n; i++) fputs(lines[i], f);
    fclose(f);
    return 1;
}

int32_t hush_sys_secret_get(const char* name, char* out_buf, uint64_t out_cap) {
    if (!name || !out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    char p[600];
    secrets_path(p, sizeof(p));
    FILE* f = fopen(p, "r");
    if (!f) return 0;
    char buf[1024];
    size_t klen = strlen(name);
    int32_t ret = 0;
    while (fgets(buf, sizeof(buf), f)) {
        if (strncmp(buf, name, klen) == 0 && buf[klen] == '=') {
            char* v = buf + klen + 1;
            size_t len = strlen(v);
            while (len > 0 && (v[len - 1] == '\n' || v[len - 1] == '\r')) v[--len] = '\0';
            snprintf(out_buf, out_cap, "%s", v);
            ret = (int32_t)strlen(out_buf);
            break;
        }
    }
    fclose(f);
    return ret;
}

int32_t hush_sys_secret_delete(const char* name) {
    if (!name) return 0;
    char p[600];
    secrets_path(p, sizeof(p));
    FILE* f = fopen(p, "r");
    if (!f) return 1;
    char lines[64][1024];
    int n = 0;
    char buf[1024];
    size_t klen = strlen(name);
    while (fgets(buf, sizeof(buf), f) && n < 64) {
        if (strncmp(buf, name, klen) == 0 && buf[klen] == '=') continue;
        snprintf(lines[n++], sizeof(lines[0]), "%s", buf);
    }
    fclose(f);
    int fd = open(p, O_CREAT | O_WRONLY | O_TRUNC, 0600);
    if (fd < 0) return 0;
    f = fdopen(fd, "w");
    if (!f) { close(fd); return 0; }
    for (int i = 0; i < n; i++) fputs(lines[i], f);
    fclose(f);
    return 1;
}

/* ---- Native Window Helpers (no-op on Linux) ---- */
int32_t hush_win_attach_custom_titlebar(int32_t titlebar_h_px, int32_t controls_w_px, int32_t dark_mode) {
    (void)titlebar_h_px; (void)controls_w_px; (void)dark_mode;
    return 1;
}
void    hush_win_set_dark_frame(int32_t dark_mode) { (void)dark_mode; }
void    hush_win_minimize(void) {}
void    hush_win_toggle_maximize(void) {}
int32_t hush_win_is_maximized(void) { return 0; }
