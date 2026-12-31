#include "hush_native.h"

#include <windows.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <ctype.h>

#define HUSH_SYNTHETIC_TAG   ((ULONG_PTR)0x48555348ULL)
#define MAX_CHORD_KEYS       3
#define EVENT_RING_CAP       64
#define WM_APP_MASK_KEY      (WM_APP + 10)
#define WM_APP_REFRESH_HOOK  (WM_APP + 11)

/* Key specification kinds */
#define SPEC_EXACT      0
#define SPEC_ANY_CTRL   1
#define SPEC_ANY_ALT    2
#define SPEC_ANY_SHIFT  3
#define SPEC_ANY_WIN    4

typedef struct {
    uint8_t kind;
    uint16_t vk;
} KeySpec;

typedef struct {
    int32_t count;
    KeySpec keys[MAX_CHORD_KEYS];
} ParsedShortcut;

typedef struct {
    int32_t kind;
    int32_t target;
    uint64_t time_ms;
    char text[64];
} HotkeyRingItem;

/* Lock-free single-producer (hook thread) -> single-consumer (UI thread) ring */
static HotkeyRingItem g_ring[EVENT_RING_CAP];
static volatile LONG  g_ring_head = 0;
static volatile LONG  g_ring_tail = 0;

static CRITICAL_SECTION g_cfg_cs;
static volatile LONG    g_cs_inited = 0;

static ParsedShortcut g_sc_transcribe;
static ParsedShortcut g_sc_cancel;
static ParsedShortcut g_sc_paste_last;
static ParsedShortcut g_sc_mute;
static uint16_t g_mute_modifier_pending;
static volatile LONG  g_alt_side = 0; /* 0=either, 1=left, 2=right */
static volatile LONG  g_cancel_armed = 0;
static volatile LONG  g_capture_active = 0;
static volatile LONG  g_capture_target = 0;
static volatile LONG  g_hook_active = 0;

/* Hook-thread-only state (ZERO locking on hot path!) */
static uint8_t  g_pressed[256];
static uint8_t  g_cap_swallow[256];
static uint8_t  g_act_swallow[256];
static uint16_t g_cap_chord[MAX_CHORD_KEYS];
static int32_t  g_cap_count = 0;
static uint8_t  g_transcribe_active = 0;
static uint8_t  g_solo_mod_active = 0;
static uint16_t g_solo_mod_vk = 0;
static uint8_t  g_altgr_swallow_lctrl = 0;
static uint8_t  g_altgr_paired_lctrl = 0;
static DWORD    g_last_lctrl_ms = 0;
static uint8_t  g_win_chord_masked = 0;

static HANDLE g_hook_thread = NULL;
static DWORD  g_hook_tid = 0;
static volatile LONG g_ui_tid = 0;
static HANDLE g_ready_evt = NULL;

static void ring_push(int32_t kind, int32_t target, uint64_t time_ms, const char* text) {
    LONG head = g_ring_head;
    LONG next = (head + 1) % EVENT_RING_CAP;
    if (next == g_ring_tail) {
        return; /* drop oldest overflow cleanly rather than blocking hook */
    }
    g_ring[head].kind = kind;
    g_ring[head].target = target;
    g_ring[head].time_ms = time_ms;
    if (text) {
        size_t n = strlen(text);
        if (n >= sizeof(g_ring[head].text)) n = sizeof(g_ring[head].text) - 1;
        memcpy(g_ring[head].text, text, n);
        g_ring[head].text[n] = '\0';
    } else {
        g_ring[head].text[0] = '\0';
    }
    MemoryBarrier();
    g_ring_head = next;
    DWORD ui_tid = (DWORD)InterlockedCompareExchange(&g_ui_tid, 0, 0);
    if (ui_tid != 0) {
        PostThreadMessageW(ui_tid, WM_NULL, 0, 0);
    }
}

static uint16_t norm_vk(uint16_t vk) {
    if (vk == VK_CONTROL) return VK_LCONTROL;
    if (vk == VK_MENU)    return VK_LMENU;
    if (vk == VK_SHIFT)   return VK_LSHIFT;
    return vk;
}

static int is_modifier_vk(uint16_t vk) {
    return vk == VK_LCONTROL || vk == VK_RCONTROL || vk == VK_CONTROL ||
           vk == VK_LMENU    || vk == VK_RMENU    || vk == VK_MENU    ||
           vk == VK_LSHIFT   || vk == VK_RSHIFT   || vk == VK_SHIFT   ||
           vk == VK_LWIN     || vk == VK_RWIN;
}

static int is_win_vk(uint16_t vk) {
    return vk == VK_LWIN || vk == VK_RWIN;
}

static int is_bindable_vk(uint16_t vk) {
    return vk >= 0x08 && vk != 0xE8 && vk < 0xFF;
}

static int is_altgr_fake_lctrl(uint16_t vk, DWORD scan) {
    return vk == VK_LCONTROL && (scan == 0x21D || (scan & 0x200) != 0);
}

static int mod_sort_rank(uint16_t vk) {
    if (vk == VK_LCONTROL || vk == VK_RCONTROL || vk == VK_CONTROL) return 0;
    if (vk == VK_LMENU    || vk == VK_RMENU    || vk == VK_MENU)    return 1;
    if (vk == VK_LSHIFT   || vk == VK_RSHIFT   || vk == VK_SHIFT)   return 2;
    if (vk == VK_LWIN     || vk == VK_RWIN)                         return 3;
    return 4;
}

static int spec_matches_vk(KeySpec sp, uint16_t vk) {
    switch (sp.kind) {
        case SPEC_ANY_CTRL:  return vk == VK_LCONTROL || vk == VK_RCONTROL || vk == VK_CONTROL;
        case SPEC_ANY_ALT:   return vk == VK_LMENU    || vk == VK_RMENU    || vk == VK_MENU;
        case SPEC_ANY_SHIFT: return vk == VK_LSHIFT   || vk == VK_RSHIFT   || vk == VK_SHIFT;
        case SPEC_ANY_WIN:   return vk == VK_LWIN     || vk == VK_RWIN;
        default:             return vk == sp.vk;
    }
}

static int spec_uses_alt_or_win(KeySpec sp) {
    if (sp.kind == SPEC_ANY_ALT || sp.kind == SPEC_ANY_WIN) return 1;
    if (sp.kind == SPEC_EXACT) {
        return sp.vk == VK_LMENU || sp.vk == VK_RMENU || sp.vk == VK_MENU ||
               sp.vk == VK_LWIN  || sp.vk == VK_RWIN;
    }
    return 0;
}

static int sc_contains_vk(const ParsedShortcut* sc, uint16_t vk) {
    for (int i = 0; i < sc->count; i++) {
        if (spec_matches_vk(sc->keys[i], vk)) return 1;
    }
    return 0;
}

static int sc_uses_alt_or_win(const ParsedShortcut* sc) {
    for (int i = 0; i < sc->count; i++) {
        if (spec_uses_alt_or_win(sc->keys[i])) return 1;
    }
    return 0;
}

static int sc_is_solo_modifier(const ParsedShortcut* sc) {
    if (sc->count != 1) return 0;
    KeySpec sp = sc->keys[0];
    if (sp.kind != SPEC_EXACT) return 1;
    return is_modifier_vk(sp.vk);
}

static int spec_satisfied(KeySpec sp) {
    switch (sp.kind) {
        case SPEC_ANY_CTRL:  return g_pressed[VK_LCONTROL] || g_pressed[VK_RCONTROL] || g_pressed[VK_CONTROL];
        case SPEC_ANY_ALT:   return g_pressed[VK_LMENU]    || g_pressed[VK_RMENU]    || g_pressed[VK_MENU];
        case SPEC_ANY_SHIFT: return g_pressed[VK_LSHIFT]   || g_pressed[VK_RSHIFT]   || g_pressed[VK_SHIFT];
        case SPEC_ANY_WIN:   return g_pressed[VK_LWIN]     || g_pressed[VK_RWIN];
        default:             return sp.vk < 256 ? g_pressed[sp.vk] : 0;
    }
}

static int sc_satisfied(const ParsedShortcut* sc) {
    if (sc->count <= 0) return 0;
    for (int i = 0; i < sc->count; i++) {
        if (!spec_satisfied(sc->keys[i])) return 0;
    }
    return 1;
}

static int sc_matches_exact(const ParsedShortcut* sc, uint16_t trigger_vk) {
    if (sc->count <= 0) return 0;
    if (!sc_contains_vk(sc, trigger_vk)) return 0;
    if (!sc_satisfied(sc)) return 0;
    for (int vk = 1; vk < 256; vk++) {
        if (g_pressed[vk] && !sc_contains_vk(sc, (uint16_t)vk)) {
            /* Self-heal stale g_pressed entries from missed key-ups (AltGr/UAC/focus shifts) */
            if ((GetAsyncKeyState(vk) & 0x8000) == 0) {
                g_pressed[vk] = 0;
            } else {
                return 0;
            }
        }
    }
    return 1;
}

static uint16_t token_to_vk(const char* tok) {
    if (strcmp(tok, "space") == 0) return VK_SPACE;
    if (strcmp(tok, "escape") == 0 || strcmp(tok, "esc") == 0) return VK_ESCAPE;
    if (strcmp(tok, "enter") == 0 || strcmp(tok, "return") == 0) return VK_RETURN;
    if (strcmp(tok, "tab") == 0) return VK_TAB;
    if (strcmp(tok, "backspace") == 0) return VK_BACK;
    if (strcmp(tok, "delete") == 0 || strcmp(tok, "del") == 0) return VK_DELETE;
    if (strcmp(tok, "insert") == 0 || strcmp(tok, "ins") == 0) return VK_INSERT;
    if (strcmp(tok, "home") == 0) return VK_HOME;
    if (strcmp(tok, "end") == 0) return VK_END;
    if (strcmp(tok, "pageup") == 0) return VK_PRIOR;
    if (strcmp(tok, "pagedown") == 0) return VK_NEXT;
    if (strcmp(tok, "up") == 0) return VK_UP;
    if (strcmp(tok, "down") == 0) return VK_DOWN;
    if (strcmp(tok, "left") == 0) return VK_LEFT;
    if (strcmp(tok, "right") == 0) return VK_RIGHT;
    if (strcmp(tok, "capslock") == 0) return VK_CAPITAL;
    if (strcmp(tok, "pause") == 0) return VK_PAUSE;
    if (strcmp(tok, "printscreen") == 0) return VK_SNAPSHOT;
    if (strcmp(tok, "backquote") == 0 || strcmp(tok, "grave") == 0) return 0xC0;
    if (strcmp(tok, "minus") == 0) return 0xBD;
    if (strcmp(tok, "equal") == 0) return 0xBB;
    if (strcmp(tok, "comma") == 0) return 0xBC;
    if (strcmp(tok, "period") == 0) return 0xBE;
    if (strcmp(tok, "slash") == 0) return 0xBF;
    if (strcmp(tok, "semicolon") == 0) return 0xBA;
    if (strcmp(tok, "quote") == 0) return 0xDE;
    if (strcmp(tok, "bracketleft") == 0) return 0xDB;
    if (strcmp(tok, "bracketright") == 0) return 0xDD;
    if (strcmp(tok, "backslash") == 0) return 0xDC;
    if (tok[0] == 'f' && isdigit((unsigned char)tok[1])) {
        int n = atoi(tok + 1);
        if (n >= 1 && n <= 24) return (uint16_t)(VK_F1 + (n - 1));
    }
    if (tok[0] != '\0' && tok[1] == '\0') {
        unsigned char c = (unsigned char)toupper((unsigned char)tok[0]);
        if ((c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')) return (uint16_t)c;
    }
    if (strncmp(tok, "vk_0x", 5) == 0) {
        unsigned int v = 0;
        if (sscanf(tok + 5, "%x", &v) == 1 && v < 256) return (uint16_t)v;
    }
    return 0;
}

static int parse_shortcut(const char* raw, int32_t alt_side, ParsedShortcut* out) {
    memset(out, 0, sizeof(*out));
    if (!raw || !raw[0]) return 0;

    char buf[128];
    size_t len = strlen(raw);
    if (len >= sizeof(buf)) len = sizeof(buf) - 1;
    for (size_t i = 0; i < len; i++) buf[i] = (char)tolower((unsigned char)raw[i]);
    buf[len] = '\0';

    char* p = buf;
    while (*p && out->count < MAX_CHORD_KEYS) {
        while (*p == '+' || *p == ' ' || *p == '\t') p++;
        if (!*p) break;
        char* start = p;
        while (*p && *p != '+') p++;
        char* end = p;
        while (end > start && (end[-1] == ' ' || end[-1] == '\t')) end--;
        char saved = *end;
        *end = '\0';

        KeySpec sp;
        sp.kind = SPEC_EXACT;
        sp.vk = 0;
        if (strcmp(start, "ctrl") == 0 || strcmp(start, "control") == 0) {
            sp.kind = SPEC_ANY_CTRL;
        } else if (strcmp(start, "alt") == 0 || strcmp(start, "option") == 0) {
            if (alt_side == 1)      { sp.kind = SPEC_EXACT; sp.vk = VK_LMENU; }
            else if (alt_side == 2) { sp.kind = SPEC_EXACT; sp.vk = VK_RMENU; }
            else                    { sp.kind = SPEC_ANY_ALT; }
        } else if (strcmp(start, "shift") == 0) {
            sp.kind = SPEC_ANY_SHIFT;
        } else if (strcmp(start, "win") == 0 || strcmp(start, "super") == 0 || strcmp(start, "meta") == 0 || strcmp(start, "cmd") == 0) {
            sp.kind = SPEC_ANY_WIN;
        } else if (strcmp(start, "alt_left") == 0 || strcmp(start, "lalt") == 0) {
            sp.vk = VK_LMENU;
        } else if (strcmp(start, "alt_right") == 0 || strcmp(start, "ralt") == 0) {
            sp.vk = VK_RMENU;
        } else if (strcmp(start, "ctrl_left") == 0 || strcmp(start, "lctrl") == 0) {
            sp.vk = VK_LCONTROL;
        } else if (strcmp(start, "ctrl_right") == 0 || strcmp(start, "rctrl") == 0) {
            sp.vk = VK_RCONTROL;
        } else if (strcmp(start, "shift_left") == 0 || strcmp(start, "lshift") == 0) {
            sp.vk = VK_LSHIFT;
        } else if (strcmp(start, "shift_right") == 0 || strcmp(start, "rshift") == 0) {
            sp.vk = VK_RSHIFT;
        } else if (strcmp(start, "win_left") == 0 || strcmp(start, "lwin") == 0) {
            sp.vk = VK_LWIN;
        } else if (strcmp(start, "win_right") == 0 || strcmp(start, "rwin") == 0) {
            sp.vk = VK_RWIN;
        } else {
            sp.vk = token_to_vk(start);
        }
        *end = saved;

        if (sp.kind != SPEC_EXACT || sp.vk != 0) {
            out->keys[out->count++] = sp;
        }
    }
    return out->count > 0;
}

static const char* vk_to_token(uint16_t vk, char* scratch, size_t cap) {
    switch (vk) {
        case VK_SPACE:    return "space";
        case VK_ESCAPE:   return "escape";
        case VK_RETURN:   return "enter";
        case VK_TAB:      return "tab";
        case VK_BACK:     return "backspace";
        case VK_DELETE:   return "delete";
        case VK_INSERT:   return "insert";
        case VK_HOME:     return "home";
        case VK_END:      return "end";
        case VK_PRIOR:    return "pageup";
        case VK_NEXT:     return "pagedown";
        case VK_UP:       return "up";
        case VK_DOWN:     return "down";
        case VK_LEFT:     return "left";
        case VK_RIGHT:    return "right";
        case VK_CAPITAL:  return "capslock";
        case VK_PAUSE:    return "pause";
        case VK_SNAPSHOT: return "printscreen";
        case 0xC0:        return "backquote";
        case 0xBD:        return "minus";
        case 0xBB:        return "equal";
        case 0xBC:        return "comma";
        case 0xBE:        return "period";
        case 0xBF:        return "slash";
        case 0xBA:        return "semicolon";
        case 0xDE:        return "quote";
        case 0xDB:        return "bracketleft";
        case 0xDD:        return "bracketright";
        case 0xDC:        return "backslash";
        default: break;
    }
    if (vk >= VK_F1 && vk <= VK_F24) {
        snprintf(scratch, cap, "f%u", (unsigned)(vk - VK_F1 + 1));
        return scratch;
    }
    if ((vk >= '0' && vk <= '9') || (vk >= 'A' && vk <= 'Z')) {
        scratch[0] = (char)tolower((int)vk);
        scratch[1] = '\0';
        return scratch;
    }
    snprintf(scratch, cap, "vk_0x%02x", (unsigned)vk);
    return scratch;
}

static void format_chord(const uint16_t* chord, int32_t count, char* out, size_t cap) {
    out[0] = '\0';
    if (count <= 0) return;

    uint16_t ord[MAX_CHORD_KEYS];
    int32_t n = count > MAX_CHORD_KEYS ? MAX_CHORD_KEYS : count;
    for (int i = 0; i < n; i++) ord[i] = chord[i];
    for (int i = 0; i < n; i++) {
        for (int j = i + 1; j < n; j++) {
            if (mod_sort_rank(ord[j]) < mod_sort_rank(ord[i])) {
                uint16_t t = ord[i]; ord[i] = ord[j]; ord[j] = t;
            }
        }
    }

    char scratch[16];
    if (n == 1) {
        const char* s = NULL;
        switch (ord[0]) {
            case VK_LMENU:    s = "alt_left"; break;
            case VK_RMENU:    s = "alt_right"; break;
            case VK_LCONTROL: s = "ctrl_left"; break;
            case VK_RCONTROL: s = "ctrl_right"; break;
            case VK_LSHIFT:   s = "shift_left"; break;
            case VK_RSHIFT:   s = "shift_right"; break;
            case VK_LWIN:     s = "win_left"; break;
            case VK_RWIN:     s = "win_right"; break;
            default:          s = vk_to_token(ord[0], scratch, sizeof(scratch)); break;
        }
        snprintf(out, cap, "%s", s);
        return;
    }

    size_t pos = 0;
    for (int i = 0; i < n; i++) {
        const char* tok = NULL;
        switch (ord[i]) {
            case VK_LCONTROL: case VK_RCONTROL: case VK_CONTROL: tok = "ctrl"; break;
            case VK_LMENU:    case VK_RMENU:    case VK_MENU:    tok = "alt"; break;
            case VK_LSHIFT:   case VK_RSHIFT:   case VK_SHIFT:   tok = "shift"; break;
            case VK_LWIN:     case VK_RWIN:                      tok = "win"; break;
            default: tok = vk_to_token(ord[i], scratch, sizeof(scratch)); break;
        }
        if (i > 0 && pos + 1 < cap) out[pos++] = '+';
        size_t tl = strlen(tok);
        if (pos + tl >= cap) tl = cap - 1 - pos;
        memcpy(out + pos, tok, tl);
        pos += tl;
        out[pos] = '\0';
    }
}

/* Inject unassigned VK 0xE8 so Windows never triggers Start Menu or Alt menu bar
 * when releasing Win or Alt after a swallowed chord like Win+Space or Alt+Space. */
static void send_mask_key_sync(void) {
    INPUT in[2];
    memset(in, 0, sizeof(in));
    in[0].type = INPUT_KEYBOARD;
    in[0].ki.wVk = 0xE8;
    in[0].ki.dwExtraInfo = HUSH_SYNTHETIC_TAG;
    in[1].type = INPUT_KEYBOARD;
    in[1].ki.wVk = 0xE8;
    in[1].ki.dwFlags = KEYEVENTF_KEYUP;
    in[1].ki.dwExtraInfo = HUSH_SYNTHETIC_TAG;
    SendInput(2, in, sizeof(INPUT));
}

static LRESULT CALLBACK ll_keyboard_proc(int code, WPARAM wparam, LPARAM lparam) {
    if (code < 0) {
        return CallNextHookEx(NULL, code, wparam, lparam);
    }

    const KBDLLHOOKSTRUCT* kb = (const KBDLLHOOKSTRUCT*)lparam;
    int injected = (kb->flags & LLKHF_INJECTED) != 0;
    if (injected && kb->dwExtraInfo == HUSH_SYNTHETIC_TAG) {
        return CallNextHookEx(NULL, code, wparam, lparam);
    }

    int is_down = (wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN);
    int is_up   = (wparam == WM_KEYUP   || wparam == WM_SYSKEYUP);
    uint16_t raw_vk = (uint16_t)(kb->vkCode & 0xFF);
    DWORD scan = kb->scanCode;
    DWORD ts = kb->time;
    uint64_t now_ms = (uint64_t)GetTickCount64();

    int capturing = (int)InterlockedCompareExchange(&g_capture_active, 0, 0);
    if (injected && !capturing && !g_cap_swallow[raw_vk]) {
        return CallNextHookEx(NULL, code, wparam, lparam);
    }

    /* Strip Windows AltGr synthetic VK_LCONTROL (scanCode 0x21D / bit 0x200) */
    if (is_altgr_fake_lctrl(raw_vk, scan)) {
        if (is_down) {
            if (capturing || g_altgr_swallow_lctrl) {
                g_altgr_swallow_lctrl = 1;
                return 1;
            }
            return CallNextHookEx(NULL, code, wparam, lparam);
        }
        if (is_up) {
            int sw = g_altgr_swallow_lctrl;
            g_altgr_swallow_lctrl = 0;
            return sw ? 1 : CallNextHookEx(NULL, code, wparam, lparam);
        }
    }

    uint16_t vk = norm_vk(raw_vk);

    /* Secondary timestamp-paired AltGr guard (<= 25 ms between LCtrl & RMENU) */
    if (is_down && vk == VK_LCONTROL && !g_pressed[VK_LCONTROL]) {
        g_last_lctrl_ms = ts;
    } else if (is_down && vk == VK_RMENU && g_pressed[VK_LCONTROL] && (ts - g_last_lctrl_ms) <= 25) {
        g_pressed[VK_LCONTROL] = 0;
        g_altgr_paired_lctrl = 1;
        /* Remove stray LCtrl from capture chord if present */
        for (int i = 0; i < g_cap_count; i++) {
            if (g_cap_chord[i] == VK_LCONTROL) {
                for (int j = i + 1; j < g_cap_count; j++) g_cap_chord[j - 1] = g_cap_chord[j];
                g_cap_count--;
                break;
            }
        }
    } else if (is_up && vk == VK_LCONTROL && g_altgr_paired_lctrl) {
        g_altgr_paired_lctrl = 0;
        int sw = g_cap_swallow[raw_vk];
        g_cap_swallow[raw_vk] = 0;
        g_pressed[VK_LCONTROL] = 0;
        return sw ? 1 : CallNextHookEx(NULL, code, wparam, lparam);
    }

    /* ---- CAPTURE MODE: swallow ALL keys (including Win+Space!) so OS never sees them ---- */
    if (capturing) {
        int32_t target = (int32_t)InterlockedCompareExchange(&g_capture_target, 0, 0);
        if (is_down) {
            g_cap_swallow[raw_vk] = 1;
            g_pressed[vk] = 1;

            if (vk == VK_ESCAPE && g_cap_count == 0) {
                InterlockedExchange(&g_capture_active, 0);
                g_cap_count = 0;
                ring_push(HUSH_HK_CAPTURE_CANCEL, target, now_ms, NULL);
                return 1;
            }
            if (is_bindable_vk(vk)) {
                int exists = 0;
                for (int i = 0; i < g_cap_count; i++) {
                    if (g_cap_chord[i] == vk) { exists = 1; break; }
                }
                if (!exists && g_cap_count < MAX_CHORD_KEYS) {
                    g_cap_chord[g_cap_count++] = vk;
                    char formatted[64];
                    format_chord(g_cap_chord, g_cap_count, formatted, sizeof(formatted));
                    if (g_cap_count >= MAX_CHORD_KEYS) {
                        InterlockedExchange(&g_capture_active, 0);
                        g_cap_count = 0;
                        ring_push(HUSH_HK_CAPTURE_DONE, target, now_ms, formatted);
                    } else {
                        ring_push(HUSH_HK_CAPTURE_PREVIEW, target, now_ms, formatted);
                    }
                }
            }
            return 1;
        }
        if (is_up) {
            g_cap_swallow[raw_vk] = 0;
            g_pressed[vk] = 0;
            if (g_cap_count > 0) {
                int in_chord = 0;
                for (int i = 0; i < g_cap_count; i++) {
                    if (g_cap_chord[i] == vk) { in_chord = 1; break; }
                }
                if (in_chord) {
                    char formatted[64];
                    format_chord(g_cap_chord, g_cap_count, formatted, sizeof(formatted));
                    InterlockedExchange(&g_capture_active, 0);
                    g_cap_count = 0;
                    ring_push(HUSH_HK_CAPTURE_DONE, target, now_ms, formatted);
                }
            }
            return 1;
        }
        return 1;
    }

    /* Release leftover keys swallowed during a just-finished capture */
    if (g_cap_swallow[raw_vk]) {
        if (is_up) {
            g_cap_swallow[raw_vk] = 0;
            g_pressed[vk] = 0;
        }
        return 1;
    }

    /* Snapshot shortcuts without blocking (TryEnterCriticalSection -> fallback safe) */
    ParsedShortcut sc_tr, sc_cn, sc_pl, sc_mute;
    EnterCriticalSection(&g_cfg_cs);
    sc_tr = g_sc_transcribe;
    sc_cn = g_sc_cancel;
    sc_pl = g_sc_paste_last;
    sc_mute = g_sc_mute;
    LeaveCriticalSection(&g_cfg_cs);

    if (is_down) {
        /* Swallow auto-repeat of an actively swallowed trigger key (e.g., Space in Win+Space!) */
        if (g_act_swallow[raw_vk]) {
            return 1;
        }

        g_pressed[vk] = 1;

        /* Defer modifier-only mute until release to avoid triggering on Alt+Tab. */
        if (g_mute_modifier_pending && vk != g_mute_modifier_pending) g_mute_modifier_pending = 0;
        if (sc_matches_exact(&sc_mute, vk)) {
            if (is_modifier_vk(vk)) {
                g_mute_modifier_pending = vk;
                return CallNextHookEx(NULL, code, wparam, lparam);
            }
            g_act_swallow[raw_vk] = 1;
            if (sc_uses_alt_or_win(&sc_mute)) {
                g_win_chord_masked = 1;
                PostThreadMessageW(g_hook_tid, WM_APP_MASK_KEY, 0, 0);
            }
            ring_push(HUSH_HK_MUTE, 0, now_ms, NULL);
            return 1;
        }

        /* If a solo modifier hotkey was active and another key is now pressed (e.g. Alt+Tab,
         * Win+Space when solo Win is bound), immediately cancel solo activation! */
        if (g_solo_mod_active && vk != g_solo_mod_vk) {
            g_solo_mod_active = 0;
            g_transcribe_active = 0;
            ring_push(HUSH_HK_SOLO_CANCEL, 0, now_ms, NULL);
            return CallNextHookEx(NULL, code, wparam, lparam);
        }

        /* 1. Cancel shortcut (only when armed) */
        if (InterlockedCompareExchange(&g_cancel_armed, 0, 0) && sc_matches_exact(&sc_cn, vk)) {
            ring_push(HUSH_HK_CANCEL, 0, now_ms, NULL);
            if (!is_modifier_vk(vk)) {
                g_act_swallow[raw_vk] = 1;
                if (sc_uses_alt_or_win(&sc_cn)) {
                    g_win_chord_masked = 1;
                    PostThreadMessageW(g_hook_tid, WM_APP_MASK_KEY, 0, 0);
                }
                return 1;
            }
            return CallNextHookEx(NULL, code, wparam, lparam);
        }

        /* 2. Paste Last shortcut (default Ctrl+Alt+V) */
        if (sc_matches_exact(&sc_pl, vk)) {
            ring_push(HUSH_HK_PASTE_LAST, 0, now_ms, NULL);
            if (!is_modifier_vk(vk)) {
                g_act_swallow[raw_vk] = 1;
                if (sc_uses_alt_or_win(&sc_pl)) {
                    g_win_chord_masked = 1;
                    PostThreadMessageW(g_hook_tid, WM_APP_MASK_KEY, 0, 0);
                }
                return 1;
            }
            return CallNextHookEx(NULL, code, wparam, lparam);
        }

        /* 3. Transcribe shortcut (including Win+Space with full Windows switcher suppression!) */
        if (sc_matches_exact(&sc_tr, vk)) {
            if (!g_transcribe_active) {
                g_transcribe_active = 1;
                if (sc_is_solo_modifier(&sc_tr)) {
                    g_solo_mod_active = 1;
                    g_solo_mod_vk = vk;
                }
                ring_push(HUSH_HK_TRANSCRIBE_DOWN, 0, now_ms, NULL);
            }
            if (!is_modifier_vk(vk)) {
                /* CRITICAL for Win+Space / Alt+Space:
                 * Swallow VK_SPACE BEFORE Windows Shell/TSF Input Switcher ever sees it,
                 * AND inject the 0xE8 mask key so releasing Win does NOT open Start Menu! */
                g_act_swallow[raw_vk] = 1;
                if (sc_uses_alt_or_win(&sc_tr)) {
                    g_win_chord_masked = 1;
                    send_mask_key_sync();
                }
                return 1;
            } else if (sc_uses_alt_or_win(&sc_tr)) {
                /* Solo Alt / Solo Win: mask menu activation on release */
                PostThreadMessageW(g_hook_tid, WM_APP_MASK_KEY, 0, 0);
            }
            return CallNextHookEx(NULL, code, wparam, lparam);
        }
    } else if (is_up) {
        g_pressed[vk] = 0;

        if (g_mute_modifier_pending && sc_contains_vk(&sc_mute, vk)) {
            g_mute_modifier_pending = 0;
            if (sc_uses_alt_or_win(&sc_mute)) send_mask_key_sync();
            ring_push(HUSH_HK_MUTE, 0, now_ms, NULL);
        }

        /* If Win is released right after Win+Space was handled, ensure Start Menu stays suppressed */
        if (is_win_vk(vk) && g_win_chord_masked) {
            g_win_chord_masked = 0;
            send_mask_key_sync();
        }

        int swallow = 0;
        if (g_act_swallow[raw_vk]) {
            g_act_swallow[raw_vk] = 0;
            swallow = 1;
        }

        if (g_transcribe_active && !sc_satisfied(&sc_tr)) {
            g_transcribe_active = 0;
            g_solo_mod_active = 0;
            ring_push(HUSH_HK_TRANSCRIBE_UP, 0, now_ms, NULL);
        }

        if (swallow) return 1;
    }

    return CallNextHookEx(NULL, code, wparam, lparam);
}

static DWORD WINAPI hook_thread_main(LPVOID unused) {
    (void)unused;
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    g_hook_tid = GetCurrentThreadId();

    MSG msg;
    PeekMessageW(&msg, NULL, 0, 0, PM_NOREMOVE);

    HMODULE hmod = GetModuleHandleW(NULL);
    HHOOK hhook = SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard_proc, hmod, 0);
    if (!hhook) {
        hhook = SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard_proc, NULL, 0);
    }
    InterlockedExchange(&g_hook_active, hhook ? 1 : 0);
    if (g_ready_evt) SetEvent(g_ready_evt);
    if (!hhook) return 1;

    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        if (msg.message == WM_APP_MASK_KEY) {
            send_mask_key_sync();
            continue;
        }
        if (msg.message == WM_APP_REFRESH_HOOK) {
            if (hhook) UnhookWindowsHookEx(hhook);
            hhook = SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard_proc, hmod, 0);
            if (!hhook) hhook = SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard_proc, NULL, 0);
            InterlockedExchange(&g_hook_active, hhook ? 1 : 0);
            continue;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    InterlockedExchange(&g_hook_active, 0);
    if (hhook) UnhookWindowsHookEx(hhook);
    return 0;
}

int32_t hush_hotkey_init(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side) {
    InterlockedExchange(&g_ui_tid, (LONG)GetCurrentThreadId());
    if (InterlockedCompareExchange(&g_cs_inited, 1, 0) == 0) {
        InitializeCriticalSection(&g_cfg_cs);
    }
    if (g_hook_thread) {
        hush_hotkey_update(transcribe, cancel, paste_last, alt_side);
        return (int32_t)InterlockedCompareExchange(&g_hook_active, 0, 0);
    }
    memset(g_pressed, 0, sizeof(g_pressed));
    memset(g_cap_swallow, 0, sizeof(g_cap_swallow));
    memset(g_act_swallow, 0, sizeof(g_act_swallow));
    g_ring_head = 0;
    g_ring_tail = 0;
    g_transcribe_active = 0;
    g_solo_mod_active = 0;
    g_win_chord_masked = 0;

    hush_hotkey_update(transcribe, cancel, paste_last, alt_side);
    g_ready_evt = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_hook_thread = CreateThread(NULL, 0, hook_thread_main, NULL, 0, NULL);
    if (g_ready_evt) {
        WaitForSingleObject(g_ready_evt, 600);
        CloseHandle(g_ready_evt);
        g_ready_evt = NULL;
    }
    return (int32_t)InterlockedCompareExchange(&g_hook_active, 0, 0);
}

void hush_hotkey_shutdown(void) {
    InterlockedExchange(&g_capture_active, 0);
    if (g_hook_tid != 0) {
        PostThreadMessageW(g_hook_tid, WM_QUIT, 0, 0);
    }
    if (g_hook_thread) {
        WaitForSingleObject(g_hook_thread, 1000);
        CloseHandle(g_hook_thread);
        g_hook_thread = NULL;
        g_hook_tid = 0;
    }
}

void hush_hotkey_update(const char* transcribe, const char* cancel, const char* paste_last, int32_t alt_side) {
    if (!g_cs_inited) return;
    InterlockedExchange(&g_alt_side, alt_side);
    EnterCriticalSection(&g_cfg_cs);
    parse_shortcut(transcribe, alt_side, &g_sc_transcribe);
    parse_shortcut(cancel, 0, &g_sc_cancel);
    parse_shortcut(paste_last, 0, &g_sc_paste_last);
    LeaveCriticalSection(&g_cfg_cs);
}

void hush_hotkey_set_mute(const char *shortcut) {
    if (!g_cs_inited) return;
    EnterCriticalSection(&g_cfg_cs);
    parse_shortcut(shortcut, 0, &g_sc_mute);
    LeaveCriticalSection(&g_cfg_cs);
}

void hush_hotkey_set_cancel_armed(int32_t armed) {
    InterlockedExchange(&g_cancel_armed, armed ? 1 : 0);
}

void hush_hotkey_start_capture(int32_t target) {
    g_cap_count = 0;
    memset(g_cap_swallow, 0, sizeof(g_cap_swallow));
    memset(g_pressed, 0, sizeof(g_pressed));
    InterlockedExchange(&g_capture_target, target);
    InterlockedExchange(&g_capture_active, 1);
    if (g_hook_tid != 0) {
        PostThreadMessageW(g_hook_tid, WM_APP_REFRESH_HOOK, 0, 0);
    }
}

void hush_hotkey_stop_capture(void) {
    InterlockedExchange(&g_capture_active, 0);
    g_cap_count = 0;
}

int32_t hush_hotkey_is_active(void) {
    return (int32_t)InterlockedCompareExchange(&g_hook_active, 0, 0);
}

int32_t hush_hotkey_poll(int32_t* out_target, uint64_t* out_time_ms, char* out_text, uint64_t out_cap) {
    if (InterlockedCompareExchange(&g_ui_tid, 0, 0) == 0) {
        InterlockedExchange(&g_ui_tid, (LONG)GetCurrentThreadId());
    }
    LONG tail = g_ring_tail;
    if (tail == g_ring_head) return HUSH_HK_NONE;
    MemoryBarrier();
    HotkeyRingItem item = g_ring[tail];
    g_ring_tail = (tail + 1) % EVENT_RING_CAP;

    if (out_target) *out_target = item.target;
    if (out_time_ms) *out_time_ms = item.time_ms;
    if (out_text && out_cap > 0) {
        size_t n = strlen(item.text);
        if (n >= out_cap) n = out_cap - 1;
        memcpy(out_text, item.text, n);
        out_text[n] = '\0';
    }
    return item.kind;
}
