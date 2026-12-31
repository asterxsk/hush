#include "hush_native.h"

#include <windows.h>
#include <shellapi.h>
#include <winhttp.h>
#include <wincred.h>
#include <bcrypt.h>
#include <commdlg.h>
#include <psapi.h>
#include <shlobj.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <ctype.h>

static HANDLE g_single_mutex = NULL;
static HWND   g_last_external_hwnd = NULL;

static int utf8_to_wide(const char* u8, WCHAR* out, int cap) {
    if (!u8 || !out || cap <= 0) return 0;
    return MultiByteToWideChar(CP_UTF8, 0, u8, -1, out, cap);
}

static int wide_to_utf8(const WCHAR* ws, char* out, int cap) {
    if (!ws || !out || cap <= 0) return 0;
    int n = WideCharToMultiByte(CP_UTF8, 0, ws, -1, out, cap, NULL, NULL);
    if (n <= 0) { out[0] = '\0'; return 0; }
    return n - 1;
}

/* Prevent Windows 11 EcoQoS / background timer coalescing when hidden in the tray
 * so global double-tap hotkeys, audio capture, and chimes always fire with <16ms latency. */
static void disable_win_power_throttling(void) {
    typedef BOOL (WINAPI *PFN_SetProcessInformation)(HANDLE, PROCESS_INFORMATION_CLASS, LPVOID, DWORD);
    HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
    if (!k32) return;
    PFN_SetProcessInformation pSetProcInfo =
        (PFN_SetProcessInformation)GetProcAddress(k32, "SetProcessInformation");
    if (!pSetProcInfo) return;
    struct {
        ULONG Version;
        ULONG ControlMask;
        ULONG StateMask;
    } pt;
    pt.Version = 1; /* PROCESS_POWER_THROTTLING_CURRENT_VERSION */
    pt.ControlMask = 0x1 | 0x4; /* EXECUTION_SPEED | IGNORE_TIMER_RESOLUTION */
    pt.StateMask = 0; /* Disable both throttling mechanisms */
    pSetProcInfo(GetCurrentProcess(), (PROCESS_INFORMATION_CLASS)4 /* ProcessPowerThrottling */, &pt, (DWORD)sizeof(pt));
}

int32_t hush_sys_single_instance(void) {
    if (g_single_mutex) return 1;
    g_single_mutex = CreateMutexW(NULL, TRUE, L"Local\\HushBloodDictationMutex");
    if (!g_single_mutex) return 1;
    if (GetLastError() == ERROR_ALREADY_EXISTS) {
        CloseHandle(g_single_mutex);
        g_single_mutex = NULL;
        /* Bring the existing running instance to the foreground */
        UINT show_msg = RegisterWindowMessageW(L"HushRequestShow");
        if (show_msg != 0) {
            PostMessageW(HWND_BROADCAST, show_msg, 0, 0);
        }
        return 0;
    }
    disable_win_power_throttling();
    return 1;
}

void hush_sys_release_single_instance(void) {
    if (g_single_mutex) {
        ReleaseMutex(g_single_mutex);
        CloseHandle(g_single_mutex);
        g_single_mutex = NULL;
    }
}

uint64_t hush_sys_now_ms(void) {
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    ULARGE_INTEGER uli;
    uli.LowPart  = ft.dwLowDateTime;
    uli.HighPart = ft.dwHighDateTime;
    /* Windows epoch (1601) -> Unix epoch (1970) in 100ns ticks */
    return (uli.QuadPart - 116444736000000000ULL) / 10000ULL;
}

int32_t hush_sys_appdata_dir(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    WCHAR wpath[MAX_PATH * 2];
    DWORD n = GetEnvironmentVariableW(L"APPDATA", wpath, MAX_PATH * 2);
    if (n == 0 || n >= MAX_PATH * 2) {
        snprintf(out_buf, out_cap, ".");
        return 1;
    }
    char base[MAX_PATH * 3];
    wide_to_utf8(wpath, base, sizeof(base));
    return snprintf(out_buf, out_cap, "%s\\hush", base);
}

int32_t hush_sys_exe_dir(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    WCHAR wpath[MAX_PATH * 2];
    DWORD n = GetModuleFileNameW(NULL, wpath, MAX_PATH * 2);
    if (n == 0) { snprintf(out_buf, out_cap, "."); return 1; }
    WCHAR* slash = wcsrchr(wpath, L'\\');
    if (slash) *slash = L'\0';
    return wide_to_utf8(wpath, out_buf, (int)out_cap);
}

int32_t hush_sys_work_area(int32_t* out_x, int32_t* out_y, int32_t* out_w, int32_t* out_h) {
    RECT rc;
    if (!SystemParametersInfoW(SPI_GETWORKAREA, 0, &rc, 0)) {
        rc.left = 0; rc.top = 0;
        rc.right = GetSystemMetrics(SM_CXSCREEN);
        rc.bottom = GetSystemMetrics(SM_CYSCREEN);
    }
    /* Convert physical pixels into logical DIPs (96 DPI baseline) for Blood OverlayHud */
    UINT dpi = GetDpiForSystem();
    double scale = (dpi >= 96 && dpi <= 480) ? ((double)dpi / 96.0) : 1.0;
    if (out_x) *out_x = (int32_t)((double)rc.left / scale + 0.5);
    if (out_y) *out_y = (int32_t)((double)rc.top / scale + 0.5);
    if (out_w) *out_w = (int32_t)((double)(rc.right - rc.left) / scale + 0.5);
    if (out_h) *out_h = (int32_t)((double)(rc.bottom - rc.top) / scale + 0.5);
    return 1;
}

int32_t hush_sys_foreground_app(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    HWND hwnd = GetForegroundWindow();
    if (!hwnd) return 0;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (!pid) return 0;
    if (pid != GetCurrentProcessId()) {
        g_last_external_hwnd = hwnd;
    }
    HANDLE hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hp) return 0;
    WCHAR exe[MAX_PATH * 2];
    DWORD sz = MAX_PATH * 2;
    int32_t len = 0;
    if (QueryFullProcessImageNameW(hp, 0, exe, &sz)) {
        WCHAR* base = wcsrchr(exe, L'\\');
        base = base ? (base + 1) : exe;
        WCHAR* dot = wcsrchr(base, L'.');
        if (dot && _wcsicmp(dot, L".exe") == 0) *dot = L'\0';
        len = wide_to_utf8(base, out_buf, (int)out_cap);
    }
    CloseHandle(hp);
    return len;
}

/* ---- Clipboard & Paste Delivery ---- */
static int set_clipboard_utf8(const char* utf8) {
    int wlen = MultiByteToWideChar(CP_UTF8, 0, utf8, -1, NULL, 0);
    if (wlen <= 0) return 0;
    for (int attempt = 0; attempt < 6; attempt++) {
        if (OpenClipboard(NULL)) {
            EmptyClipboard();
            HGLOBAL hmem = GlobalAlloc(GMEM_MOVEABLE, (size_t)wlen * sizeof(WCHAR));
            if (hmem) {
                WCHAR* dst = (WCHAR*)GlobalLock(hmem);
                if (dst) {
                    MultiByteToWideChar(CP_UTF8, 0, utf8, -1, dst, wlen);
                    GlobalUnlock(hmem);
                    SetClipboardData(CF_UNICODETEXT, hmem);
                } else {
                    GlobalFree(hmem);
                }
            }
            CloseClipboard();
            return 1;
        }
        Sleep(15);
    }
    return 0;
}

static WCHAR* get_clipboard_wide(void) {
    if (!OpenClipboard(NULL)) return NULL;
    WCHAR* copy = NULL;
    HANDLE h = GetClipboardData(CF_UNICODETEXT);
    if (h) {
        const WCHAR* src = (const WCHAR*)GlobalLock(h);
        if (src) {
            size_t len = wcslen(src);
            copy = (WCHAR*)malloc((len + 1) * sizeof(WCHAR));
            if (copy) memcpy(copy, src, (len + 1) * sizeof(WCHAR));
            GlobalUnlock(h);
        }
    }
    CloseClipboard();
    return copy;
}

static void restore_clipboard_wide(const WCHAR* saved) {
    for (int attempt = 0; attempt < 4; attempt++) {
        if (OpenClipboard(NULL)) {
            EmptyClipboard();
            if (saved) {
                size_t len = wcslen(saved) + 1;
                HGLOBAL hmem = GlobalAlloc(GMEM_MOVEABLE, len * sizeof(WCHAR));
                if (hmem) {
                    WCHAR* dst = (WCHAR*)GlobalLock(hmem);
                    if (dst) {
                        memcpy(dst, saved, len * sizeof(WCHAR));
                        GlobalUnlock(hmem);
                        SetClipboardData(CF_UNICODETEXT, hmem);
                    } else {
                        GlobalFree(hmem);
                    }
                }
            }
            CloseClipboard();
            return;
        }
        Sleep(15);
    }
}

int32_t hush_sys_copy_clipboard(const char* utf8_text) {
    if (!utf8_text) return 0;
    return set_clipboard_utf8(utf8_text) ? 1 : 0;
}

static void wait_modifiers_up(void) {
    static const int mods[] = {
        VK_LMENU, VK_RMENU, VK_LCONTROL, VK_RCONTROL,
        VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN
    };
    ULONGLONG start = GetTickCount64();
    while (GetTickCount64() - start < 320) {
        int down = 0;
        for (size_t i = 0; i < sizeof(mods)/sizeof(mods[0]); i++) {
            if (GetAsyncKeyState(mods[i]) & 0x8000) { down = 1; break; }
        }
        if (!down) return;
        Sleep(10);
    }
}

static INPUT make_vk_input(WORD vk, int keyup) {
    INPUT in;
    memset(&in, 0, sizeof(in));
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = (WORD)MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
    in.ki.dwFlags = keyup ? KEYEVENTF_KEYUP : 0;
    if (vk == VK_INSERT) in.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
    in.ki.dwExtraInfo = (ULONG_PTR)0x48555348ULL;
    return in;
}

static void send_paste_chord(const WORD* mods, int nmods, WORD key) {
    INPUT buf[8];
    int n = 0;
    for (int i = 0; i < nmods; i++) buf[n++] = make_vk_input(mods[i], 0);
    if (n > 0) { SendInput((UINT)n, buf, sizeof(INPUT)); Sleep(10); }
    INPUT kv[2] = { make_vk_input(key, 0), make_vk_input(key, 1) };
    SendInput(2, kv, sizeof(INPUT));
    Sleep(10);
    n = 0;
    for (int i = nmods - 1; i >= 0; i--) buf[n++] = make_vk_input(mods[i], 1);
    if (n > 0) SendInput((UINT)n, buf, sizeof(INPUT));
}

static void type_unicode(const char* utf8) {
    int wlen = MultiByteToWideChar(CP_UTF8, 0, utf8, -1, NULL, 0);
    if (wlen <= 1) return;
    WCHAR* ws = (WCHAR*)malloc((size_t)wlen * sizeof(WCHAR));
    if (!ws) return;
    MultiByteToWideChar(CP_UTF8, 0, utf8, -1, ws, wlen);
    for (int i = 0; i < wlen - 1; i++) {
        INPUT pair[2];
        memset(pair, 0, sizeof(pair));
        pair[0].type = INPUT_KEYBOARD;
        pair[0].ki.wScan = ws[i];
        pair[0].ki.dwFlags = KEYEVENTF_UNICODE;
        pair[0].ki.dwExtraInfo = (ULONG_PTR)0x48555348ULL;
        pair[1].type = INPUT_KEYBOARD;
        pair[1].ki.wScan = ws[i];
        pair[1].ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
        pair[1].ki.dwExtraInfo = (ULONG_PTR)0x48555348ULL;
        SendInput(2, pair, sizeof(INPUT));
    }
    free(ws);
}

int32_t hush_sys_deliver_text(const char* utf8_text, int32_t paste_method, int32_t restore_clipboard,
                              int32_t delay_ms, int32_t after_ms, int32_t auto_submit, int32_t submit_key) {
    if (!utf8_text || !utf8_text[0]) return 1;
    if (paste_method == 4) {
        return set_clipboard_utf8(utf8_text) ? 2 : 0; /* CopiedOnly */
    }
    /* If user clicked HUD Tick button, ensure focus returns to the target app before pasting */
    {
        HWND cur_fg = GetForegroundWindow();
        DWORD fg_pid = 0;
        if (cur_fg) GetWindowThreadProcessId(cur_fg, &fg_pid);
        if ((!cur_fg || fg_pid == GetCurrentProcessId()) && g_last_external_hwnd && IsWindow(g_last_external_hwnd)) {
            SetForegroundWindow(g_last_external_hwnd);
            Sleep(35);
        }
    }
    wait_modifiers_up();

    if (paste_method == 3) {
        type_unicode(utf8_text);
    } else {
        WCHAR* saved = restore_clipboard ? get_clipboard_wide() : NULL;
        if (!set_clipboard_utf8(utf8_text)) {
            free(saved);
            return 0;
        }
        if (delay_ms > 0) Sleep((DWORD)delay_ms);
        if (paste_method == 1) {
            WORD m[2] = { VK_LCONTROL, VK_LSHIFT };
            send_paste_chord(m, 2, 'V');
        } else if (paste_method == 2) {
            WORD m[1] = { VK_LSHIFT };
            send_paste_chord(m, 1, VK_INSERT);
        } else {
            WORD m[1] = { VK_LCONTROL };
            send_paste_chord(m, 1, 'V');
        }
        DWORD wait_ms = (DWORD)(after_ms < 220 ? 220 : after_ms);
        if (restore_clipboard) {
            Sleep(wait_ms);
            restore_clipboard_wide(saved);
        } else if (after_ms > 0) {
            Sleep((DWORD)after_ms);
        }
        free(saved);
    }

    if (auto_submit) {
        Sleep(25);
        if (submit_key == 1) {
            WORD m[1] = { VK_LCONTROL };
            send_paste_chord(m, 1, VK_RETURN);
        } else if (submit_key == 2) {
            WORD m[1] = { VK_LSHIFT };
            send_paste_chord(m, 1, VK_RETURN);
        } else {
            send_paste_chord(NULL, 0, VK_RETURN);
        }
    }
    return 1;
}

int32_t hush_sys_set_autostart(int32_t enabled, int32_t start_hidden) {
    HKEY hkey = NULL;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                      0, KEY_SET_VALUE, &hkey) != ERROR_SUCCESS) {
        return 0;
    }
    if (!enabled) {
        RegDeleteValueW(hkey, L"Hush");
        RegCloseKey(hkey);
        return 1;
    }
    WCHAR exe[MAX_PATH * 2];
    if (GetModuleFileNameW(NULL, exe, MAX_PATH * 2) == 0) {
        RegCloseKey(hkey);
        return 0;
    }
    WCHAR cmd[MAX_PATH * 2 + 32];
    if (start_hidden) {
        swprintf(cmd, MAX_PATH * 2 + 32, L"\"%s\" --hidden", exe);
    } else {
        swprintf(cmd, MAX_PATH * 2 + 32, L"\"%s\"", exe);
    }
    LSTATUS st = RegSetValueExW(hkey, L"Hush", 0, REG_SZ, (const BYTE*)cmd,
                                (DWORD)((wcslen(cmd) + 1) * sizeof(WCHAR)));
    RegCloseKey(hkey);
    return st == ERROR_SUCCESS ? 1 : 0;
}

int32_t hush_sys_open_path(const char* utf8_path) {
    if (!utf8_path || !utf8_path[0]) return 0;
    WCHAR wp[1024];
    if (utf8_to_wide(utf8_path, wp, 1024) <= 0) return 0;
    HINSTANCE r = ShellExecuteW(NULL, L"open", wp, NULL, NULL, SW_SHOWNORMAL);
    return ((intptr_t)r > 32) ? 1 : 0;
}

int32_t hush_sys_delete_file(const char* utf8_path) {
    if (!utf8_path || !utf8_path[0]) return 0;
    WCHAR wp[1024];
    if (utf8_to_wide(utf8_path, wp, 1024) <= 0) return 0;
    return DeleteFileW(wp) ? 1 : 0;
}

int32_t hush_sys_pick_audio_file(char* out_buf, uint64_t out_cap) {
    if (!out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    WCHAR file[1024] = {0};
    OPENFILENAMEW ofn;
    memset(&ofn, 0, sizeof(ofn));
    ofn.lStructSize = sizeof(ofn);
    ofn.lpstrFilter = L"WAV Audio (*.wav)\0*.wav\0All Files (*.*)\0*.*\0";
    ofn.lpstrFile = file;
    ofn.nMaxFile = 1024;
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if (!GetOpenFileNameW(&ofn)) return 0;
    return wide_to_utf8(file, out_buf, (int)out_cap);
}

int32_t hush_sys_scan_gguf_dir(const char* dir_path, char* out_buf, uint64_t out_cap) {
    if (!dir_path || !dir_path[0] || !out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    char pat[1024];
    snprintf(pat, sizeof(pat), "%s\\*.gguf", dir_path);
    WCHAR wpat[1024];
    if (utf8_to_wide(pat, wpat, 1024) <= 0) return 0;

    WIN32_FIND_DATAW fd;
    HANDLE hf = FindFirstFileW(wpat, &fd);
    if (hf == INVALID_HANDLE_VALUE) return 0;

    uint32_t pos = 0;
    do {
        if (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) continue;
        char name[512];
        wide_to_utf8(fd.cFileName, name, sizeof(name));
        /* Skip VAD weights and partial downloads */
        if (strstr(name, "silero-vad") || strstr(name, "silero_vad") || strstr(name, ".part")) continue;
        uint64_t sz = ((uint64_t)fd.nFileSizeHigh << 32) | (uint64_t)fd.nFileSizeLow;
        int w = snprintf(out_buf + pos, out_cap - pos, "%s|%llu\n", name, (unsigned long long)sz);
        if (w <= 0 || pos + (uint32_t)w >= out_cap) break;
        pos += (uint32_t)w;
    } while (FindNextFileW(hf, &fd));
    FindClose(hf);
    return (int32_t)pos;
}

/* ---- Native Win32 System Tray ---- */
#define WM_HUSH_TRAY (WM_APP + 42)
#define IDM_OPEN     1001
#define IDM_DICTATE  1002
#define IDM_PASTE    1003
#define IDM_QUIT     1004
#define IDM_NOISE    1005
#define IDM_MASTER   1006
#define IDM_LIGHT    1007
#define IDM_QUALITY  1008
#define IDM_MUTE     1009
#define IDM_MIC      2000

/* Only load the copy shipped beside Hush. Keep it loaded until process exit:
   ONNX Runtime owns thread-local destructors. */
typedef int32_t (*NoiseCommand)(int32_t, int32_t, int32_t, char *, uint64_t);
static NoiseCommand noise_command;

int32_t hush_noise(int32_t op, int32_t index, int32_t value, char *out, uint64_t cap) {
    if (cap) out[0] = 0;
    if (op == 19) {
        WCHAR command[1024];
        DWORD bytes = sizeof(command);
        if (RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                         L"Hush", RRF_RT_REG_SZ, NULL, command, &bytes) != ERROR_SUCCESS) return 0;
        return wcsstr(command, L"--hidden") ? 2 : 1;
    }
    if (op == 0 && !noise_command) {
        WCHAR path[2048];
        DWORD n = GetModuleFileNameW(NULL, path, 2000);
        if (n && n < 2000) {
            WCHAR *file = wcsrchr(path, L'\\');
            if (file) {
                wcscpy(file + 1, L"noise\\hush_noise.dll");
                HMODULE dll = LoadLibraryExW(path, NULL, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
                if (dll) noise_command = (NoiseCommand)GetProcAddress(dll, "hush_noise_command");
            }
        }
    }
    return noise_command ? noise_command(op, index, value, out, cap) : -1;
}

static void tray_noise_menu(HMENU parent) {
    if (!noise_command) return;
    HMENU menu = CreatePopupMenu();
    char text[1024];
    WCHAR label[1024];
    int count = hush_noise(1, 0, 0, text, sizeof(text));
    utf8_to_wide(text, label, 1024);
    AppendMenuW(menu, MF_GRAYED, 0, label);
    int flags = hush_noise(10, 0, 0, NULL, 0);
    AppendMenuW(menu, (flags & 1) ? MF_CHECKED : MF_STRING, IDM_MASTER, L"Enabled");
    AppendMenuW(menu, (flags & 2) ? MF_STRING : MF_CHECKED, IDM_LIGHT, L"Light");
    AppendMenuW(menu, (flags & 2) ? MF_CHECKED : MF_STRING, IDM_QUALITY, L"Quality");
    AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
    for (int i = 0; i < count; ++i) {
        int bits = hush_noise(11, i, 0, text, sizeof(text));
        if (!(bits & 2)) continue;
        utf8_to_wide(text, label, 1024);
        int token = hush_noise(16, i, 0, NULL, 0);
        int mix = hush_noise(12, i, 0, text, sizeof(text));
        HMENU mic = CreatePopupMenu();
        WCHAR status[256];
        utf8_to_wide(text, status, 256);
        AppendMenuW(mic, MF_GRAYED, 0, status);
        AppendMenuW(mic, (bits & 16) ? MF_CHECKED : MF_STRING, IDM_MIC + token * 10, L"Enabled");
        for (int j = 0; j <= 4; ++j) {
            swprintf(status, 256, L"Strength %d%%", j * 25);
            AppendMenuW(mic, (mix == j * 25) ? MF_CHECKED : MF_STRING, IDM_MIC + token * 10 + j + 1, status);
        }
        AppendMenuW(menu, MF_POPUP, (UINT_PTR)mic, label);
    }
    AppendMenuW(menu, MF_STRING, IDM_NOISE, L"Manage microphones...");
    AppendMenuW(parent, MF_POPUP, (UINT_PTR)menu, L"Noise Suppression");
}

static HWND          g_tray_hwnd = NULL;
static HANDLE        g_tray_thread = NULL;
static volatile LONG g_tray_action = HUSH_TRAY_NONE;
static WCHAR         g_tray_icon_path[512];
static UINT          g_wm_quit_msg = 0;
static UINT          g_wm_show_msg = 0;

static LRESULT CALLBACK tray_wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if ((g_wm_quit_msg != 0 && msg == g_wm_quit_msg) || msg == WM_CLOSE) {
        InterlockedExchange(&g_tray_action, HUSH_TRAY_QUIT);
        return 0;
    }
    if (g_wm_show_msg != 0 && msg == g_wm_show_msg) {
        InterlockedExchange(&g_tray_action, HUSH_TRAY_SHOW);
        return 0;
    }
    if (msg == WM_HUSH_TRAY) {
        if (lp == WM_LBUTTONUP || lp == WM_LBUTTONDBLCLK) {
            InterlockedExchange(&g_tray_action, HUSH_TRAY_SHOW);
        } else if (lp == WM_RBUTTONUP || lp == WM_CONTEXTMENU) {
            HMENU menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, IDM_OPEN,    L"Open Hush");
            AppendMenuW(menu, MF_STRING, IDM_DICTATE, L"Start / Stop Dictation");
            tray_noise_menu(menu);
            int mute_state = hush_mic_mute(0);
            AppendMenuW(menu, mute_state == -1 ? MF_GRAYED : MF_STRING, IDM_MUTE,
                        mute_state == 1 ? L"Unmute All Microphones" : L"Mute All Microphones");
            AppendMenuW(menu, MF_STRING, IDM_PASTE,   L"Paste Last Dictation");
            AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
            AppendMenuW(menu, MF_STRING, IDM_QUIT,    L"Quit Hush");
            POINT pt;
            GetCursorPos(&pt);
            SetForegroundWindow(hwnd);
            UINT cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, NULL);
            DestroyMenu(menu);
            if (cmd == IDM_MUTE) InterlockedExchange(&g_tray_action, 6);
            if (cmd == IDM_NOISE) InterlockedExchange(&g_tray_action, 5);
            if (cmd == IDM_MASTER) hush_noise(2, 0, 0, NULL, 0);
            if (cmd == IDM_LIGHT || cmd == IDM_QUALITY) hush_noise(3, 0, cmd == IDM_QUALITY, NULL, 0);
            if (cmd >= IDM_MIC) {
                int action = (cmd - IDM_MIC) % 10;
                hush_noise(action ? 8 : 7, (cmd - IDM_MIC) / 10, (action - 1) * 25, NULL, 0);
            }
            if (cmd == IDM_OPEN)    InterlockedExchange(&g_tray_action, HUSH_TRAY_SHOW);
            if (cmd == IDM_DICTATE) InterlockedExchange(&g_tray_action, HUSH_TRAY_DICTATE);
            if (cmd == IDM_PASTE)   InterlockedExchange(&g_tray_action, HUSH_TRAY_PASTE_LAST);
            if (cmd == IDM_QUIT)    InterlockedExchange(&g_tray_action, HUSH_TRAY_QUIT);
        }
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static DWORD WINAPI tray_thread_main(LPVOID unused) {
    (void)unused;
    g_wm_quit_msg = RegisterWindowMessageW(L"HushRequestQuit");
    g_wm_show_msg = RegisterWindowMessageW(L"HushRequestShow");

    WNDCLASSW wc;
    memset(&wc, 0, sizeof(wc));
    wc.lpfnWndProc = tray_wnd_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"HushBloodTrayClass";
    RegisterClassW(&wc);

    g_tray_hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, wc.lpszClassName, L"HushTray", WS_POPUP, 0, 0, 0, 0, NULL, NULL, wc.hInstance, NULL);
    if (!g_tray_hwnd) return 1;

    HICON hicon = NULL;
    if (g_tray_icon_path[0]) {
        hicon = (HICON)LoadImageW(NULL, g_tray_icon_path, IMAGE_ICON, 32, 32, LR_LOADFROMFILE);
    }
    if (!hicon) hicon = LoadIconW(GetModuleHandleW(NULL), MAKEINTRESOURCEW(1));
    if (!hicon) hicon = LoadIconW(NULL, IDI_APPLICATION);

    NOTIFYICONDATAW nid;
    memset(&nid, 0, sizeof(nid));
    nid.cbSize = sizeof(nid);
    nid.hWnd = g_tray_hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_HUSH_TRAY;
    nid.hIcon = hicon;
    wcsncpy(nid.szTip, L"Hush — Private Local Dictation", 127);
    Shell_NotifyIconW(NIM_ADD, &nid);

    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    Shell_NotifyIconW(NIM_DELETE, &nid);
    if (hicon) DestroyIcon(hicon);
    DestroyWindow(g_tray_hwnd);
    g_tray_hwnd = NULL;
    return 0;
}

int32_t hush_sys_tray_init(const char* icon_path) {
    if (g_tray_thread) return 1;
    g_tray_icon_path[0] = 0;
    if (icon_path && icon_path[0]) utf8_to_wide(icon_path, g_tray_icon_path, 512);
    g_tray_thread = CreateThread(NULL, 0, tray_thread_main, NULL, 0, NULL);
    return g_tray_thread ? 1 : 0;
}

void hush_sys_tray_set_state(int32_t state, const char* tooltip) {
    (void)state;
    if (!g_tray_hwnd || !tooltip) return;
    NOTIFYICONDATAW nid;
    memset(&nid, 0, sizeof(nid));
    nid.cbSize = sizeof(nid);
    nid.hWnd = g_tray_hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_TIP;
    utf8_to_wide(tooltip, nid.szTip, 127);
    Shell_NotifyIconW(NIM_MODIFY, &nid);
}

int32_t hush_sys_tray_poll(void) {
    return (int32_t)InterlockedExchange(&g_tray_action, HUSH_TRAY_NONE);
}

void hush_sys_tray_shutdown(void) {
    if (g_tray_hwnd) PostMessageW(g_tray_hwnd, WM_QUIT, 0, 0);
    if (g_tray_thread) {
        WaitForSingleObject(g_tray_thread, 1000);
        CloseHandle(g_tray_thread);
        g_tray_thread = NULL;
    }
}

/* ---- Background WinHTTP Model Downloader with Pause/Resume & BCrypt SHA-256 Verification ---- */
static volatile LONG     g_dl_state = HUSH_DL_IDLE;
static volatile LONG     g_dl_cancel = 0;
static volatile LONG     g_dl_pause = 0;
static volatile uint64_t g_dl_received = 0;
static volatile uint64_t g_dl_total = 0;
static volatile uint64_t g_dl_bps = 0;
static char              g_dl_err[512];
static WCHAR             g_dl_last_part[1040];
static HANDLE            g_dl_thread = NULL;

typedef struct {
    char url[1024];
    char dest[1024];
    char sha256[128];
} DownloadJob;

static void ensure_parent_dir(const WCHAR* wdest) {
    WCHAR tmp[1024];
    wcsncpy(tmp, wdest, 1023);
    tmp[1023] = 0;
    WCHAR* slash = wcsrchr(tmp, L'\\');
    if (slash) {
        *slash = 0;
        SHCreateDirectoryExW(NULL, tmp, NULL);
    }
}

static DWORD WINAPI download_worker_main(LPVOID param) {
    DownloadJob* job = (DownloadJob*)param;
    g_dl_err[0] = '\0';
    g_dl_bps = 0;

    WCHAR wurl[1024], wdest[1024], wpart[1040];
    utf8_to_wide(job->url, wurl, 1024);
    utf8_to_wide(job->dest, wdest, 1024);
    swprintf(wpart, 1040, L"%s.part", wdest);
    wcsncpy(g_dl_last_part, wpart, 1039);
    g_dl_last_part[1039] = 0;
    ensure_parent_dir(wdest);

    /* Check for existing partial file to resume via HTTP Range */
    uint64_t existing_bytes = 0;
    WIN32_FILE_ATTRIBUTE_DATA fad;
    if (GetFileAttributesExW(wpart, GetFileExInfoStandard, &fad) &&
        !(fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY)) {
        existing_bytes = ((uint64_t)fad.nFileSizeHigh << 32) | (uint64_t)fad.nFileSizeLow;
    }

    URL_COMPONENTS uc;
    memset(&uc, 0, sizeof(uc));
    uc.dwStructSize = sizeof(uc);
    WCHAR host[256] = {0}, path[768] = {0};
    uc.lpszHostName = host; uc.dwHostNameLength = 256;
    uc.lpszUrlPath  = path; uc.dwUrlPathLength  = 768;

    if (!WinHttpCrackUrl(wurl, 0, 0, &uc)) {
        snprintf(g_dl_err, sizeof(g_dl_err), "Invalid download URL");
        InterlockedExchange(&g_dl_state, HUSH_DL_ERROR);
        free(job);
        return 0;
    }

    HINTERNET hSession = WinHttpOpen(L"Hush/1.0", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                                     WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    HINTERNET hConnect = hSession ? WinHttpConnect(hSession, host, uc.nPort, 0) : NULL;
    DWORD flags = (uc.nScheme == INTERNET_SCHEME_HTTPS) ? WINHTTP_FLAG_SECURE : 0;
    HINTERNET hRequest = hConnect ? WinHttpOpenRequest(hConnect, L"GET", path, NULL,
                                                       WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags) : NULL;

    BCRYPT_ALG_HANDLE hAlg = NULL;
    BCRYPT_HASH_HANDLE hHash = NULL;
    FILE* outf = NULL;

    if (hRequest && existing_bytes > 0) {
        WCHAR range_hdr[128];
        swprintf(range_hdr, 128, L"Range: bytes=%llu-\r\n", (unsigned long long)existing_bytes);
        WinHttpAddRequestHeaders(hRequest, range_hdr, (DWORD)-1, WINHTTP_ADDREQ_FLAG_ADD);
    }

    if (!hRequest || !WinHttpSendRequest(hRequest, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 0) ||
        !WinHttpReceiveResponse(hRequest, NULL)) {
        snprintf(g_dl_err, sizeof(g_dl_err), "HTTP download connection failed (err %lu)", GetLastError());
        goto fail;
    }

    DWORD status = 0, st_sz = sizeof(status);
    WinHttpQueryHeaders(hRequest, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, NULL, &status, &st_sz, NULL);
    int resuming = (status == 206 && existing_bytes > 0);
    if (status == 416 && existing_bytes > 0) {
        /* Already fully downloaded on disk — jump straight to SHA-256 verification */
        resuming = 1;
    } else if (status < 200 || status >= 300) {
        snprintf(g_dl_err, sizeof(g_dl_err), "Server returned HTTP %lu", status);
        goto fail;
    }

    WCHAR cl_buf[64] = {0};
    DWORD cl_sz = sizeof(cl_buf);
    uint64_t content_len = 0;
    if (WinHttpQueryHeaders(hRequest, WINHTTP_QUERY_CONTENT_LENGTH, NULL, cl_buf, &cl_sz, NULL)) {
        content_len = _wcstoui64(cl_buf, NULL, 10);
    }

    if (BCryptOpenAlgorithmProvider(&hAlg, BCRYPT_SHA256_ALGORITHM, NULL, 0) != 0 ||
        BCryptCreateHash(hAlg, &hHash, NULL, 0, NULL, 0, 0) != 0) {
        snprintf(g_dl_err, sizeof(g_dl_err), "SHA-256 init failed");
        goto fail;
    }

    uint8_t* buf = (uint8_t*)malloc(131072);
    if (!buf) {
        snprintf(g_dl_err, sizeof(g_dl_err), "Out of memory");
        goto fail;
    }

    if (resuming) {
        g_dl_received = existing_bytes;
        if (content_len > 0) g_dl_total = existing_bytes + content_len;
        /* Hash existing bytes on disk so final SHA-256 verification covers the entire file */
        FILE* rf = _wfopen(wpart, L"rb");
        if (!rf) {
            free(buf);
            snprintf(g_dl_err, sizeof(g_dl_err), "Could not read partial file to resume");
            goto fail;
        }
        size_t rd = 0;
        while ((rd = fread(buf, 1, 131072, rf)) > 0) {
            BCryptHashData(hHash, buf, (ULONG)rd, 0);
        }
        fclose(rf);
        outf = _wfopen(wpart, L"ab");
    } else {
        g_dl_received = 0;
        if (content_len > 0) g_dl_total = content_len;
        outf = _wfopen(wpart, L"wb");
    }

    if (!outf) {
        free(buf);
        snprintf(g_dl_err, sizeof(g_dl_err), "Could not open destination file for writing");
        goto fail;
    }

    uint64_t session_bytes = 0;
    ULONGLONG t_start = GetTickCount64();
    DWORD avail = 0;
    while (status != 416 && WinHttpQueryDataAvailable(hRequest, &avail) && avail > 0) {
        if (InterlockedCompareExchange(&g_dl_cancel, 0, 0)) {
            free(buf);
            fclose(outf); outf = NULL;
            DeleteFileW(wpart);
            g_dl_received = 0;
            g_dl_bps = 0;
            InterlockedExchange(&g_dl_state, HUSH_DL_IDLE);
            goto cleanup;
        }
        if (InterlockedCompareExchange(&g_dl_pause, 0, 0)) {
            free(buf);
            fclose(outf); outf = NULL;
            g_dl_bps = 0;
            InterlockedExchange(&g_dl_state, HUSH_DL_PAUSED);
            goto cleanup;
        }
        DWORD to_read = avail > 131072 ? 131072 : avail;
        DWORD got = 0;
        if (!WinHttpReadData(hRequest, buf, to_read, &got)) {
            free(buf);
            snprintf(g_dl_err, sizeof(g_dl_err), "Network read interrupted");
            goto fail;
        }
        if (got == 0) break;
        if (fwrite(buf, 1, got, outf) != got) {
            free(buf);
            snprintf(g_dl_err, sizeof(g_dl_err), "Disk write failed");
            goto fail;
        }
        BCryptHashData(hHash, buf, got, 0);
        g_dl_received += got;
        session_bytes += got;
        ULONGLONG elapsed = GetTickCount64() - t_start;
        if (elapsed > 100) g_dl_bps = (session_bytes * 1000ULL) / elapsed;
    }
    free(buf);
    fclose(outf); outf = NULL;

    if (InterlockedCompareExchange(&g_dl_cancel, 0, 0)) {
        DeleteFileW(wpart);
        g_dl_received = 0;
        g_dl_bps = 0;
        InterlockedExchange(&g_dl_state, HUSH_DL_IDLE);
        goto cleanup;
    }
    if (InterlockedCompareExchange(&g_dl_pause, 0, 0)) {
        g_dl_bps = 0;
        InterlockedExchange(&g_dl_state, HUSH_DL_PAUSED);
        goto cleanup;
    }

    InterlockedExchange(&g_dl_state, HUSH_DL_VERIFYING);
    uint8_t digest[32];
    BCryptFinishHash(hHash, digest, 32, 0);
    char hex[65];
    for (int i = 0; i < 32; i++) sprintf(hex + i * 2, "%02x", digest[i]);
    hex[64] = '\0';

    if (job->sha256[0] && _stricmp(hex, job->sha256) != 0) {
        DeleteFileW(wpart);
        snprintf(g_dl_err, sizeof(g_dl_err), "SHA-256 checksum mismatch");
        goto fail;
    }

    MoveFileExW(wpart, wdest, MOVEFILE_REPLACE_EXISTING);
    g_dl_last_part[0] = 0;
    InterlockedExchange(&g_dl_state, HUSH_DL_DONE);
    goto cleanup;

fail:
    if (outf) { fclose(outf); outf = NULL; }
    if (!InterlockedCompareExchange(&g_dl_pause, 0, 0)) {
        DeleteFileW(wpart);
    }
    InterlockedExchange(&g_dl_state, HUSH_DL_ERROR);

cleanup:
    if (hHash) BCryptDestroyHash(hHash);
    if (hAlg)  BCryptCloseAlgorithmProvider(hAlg, 0);
    if (hRequest) WinHttpCloseHandle(hRequest);
    if (hConnect) WinHttpCloseHandle(hConnect);
    if (hSession) WinHttpCloseHandle(hSession);
    free(job);
    return 0;
}

int32_t hush_sys_download_start(const char* url, const char* dest_path, const char* expected_sha256) {
    if (!url || !dest_path) return 0;
    if (InterlockedCompareExchange(&g_dl_state, HUSH_DL_RUNNING, HUSH_DL_IDLE) != HUSH_DL_IDLE &&
        InterlockedCompareExchange(&g_dl_state, HUSH_DL_RUNNING, HUSH_DL_DONE) != HUSH_DL_DONE &&
        InterlockedCompareExchange(&g_dl_state, HUSH_DL_RUNNING, HUSH_DL_ERROR) != HUSH_DL_ERROR &&
        InterlockedCompareExchange(&g_dl_state, HUSH_DL_RUNNING, HUSH_DL_PAUSED) != HUSH_DL_PAUSED) {
        return 0;
    }
    if (g_dl_thread) { WaitForSingleObject(g_dl_thread, 2000); CloseHandle(g_dl_thread); g_dl_thread = NULL; }
    InterlockedExchange(&g_dl_cancel, 0);
    InterlockedExchange(&g_dl_pause, 0);

    DownloadJob* job = (DownloadJob*)calloc(1, sizeof(DownloadJob));
    if (!job) { InterlockedExchange(&g_dl_state, HUSH_DL_IDLE); return 0; }
    snprintf(job->url, sizeof(job->url), "%s", url);
    snprintf(job->dest, sizeof(job->dest), "%s", dest_path);
    if (expected_sha256) snprintf(job->sha256, sizeof(job->sha256), "%s", expected_sha256);

    g_dl_thread = CreateThread(NULL, 0, download_worker_main, job, 0, NULL);
    return g_dl_thread ? 1 : 0;
}

void hush_sys_download_pause(void) {
    InterlockedExchange(&g_dl_pause, 1);
}

void hush_sys_download_cancel(void) {
    InterlockedExchange(&g_dl_cancel, 1);
    if (InterlockedCompareExchange(&g_dl_state, HUSH_DL_IDLE, HUSH_DL_PAUSED) == HUSH_DL_PAUSED) {
        if (g_dl_last_part[0]) {
            DeleteFileW(g_dl_last_part);
            g_dl_last_part[0] = 0;
        }
        g_dl_received = 0;
        g_dl_bps = 0;
    }
}

int32_t hush_sys_download_poll(uint64_t* out_received, uint64_t* out_total, uint64_t* out_bps,
                               char* out_err, uint64_t err_cap) {
    if (out_received) *out_received = g_dl_received;
    if (out_total)    *out_total    = g_dl_total;
    if (out_bps)      *out_bps      = g_dl_bps;
    if (out_err && err_cap > 0) snprintf(out_err, err_cap, "%s", g_dl_err);
    return (int32_t)InterlockedCompareExchange(&g_dl_state, 0, 0);
}

/* ---- Native WinHTTP HTTPS JSON POST (for Cloud Cleanup APIs) ---- */
int32_t hush_sys_http_post_json(const char* url, const char* auth_header,
                                const char* extra_hdr_name, const char* extra_hdr_val,
                                const char* json_body, int32_t timeout_ms,
                                char* out_body, uint64_t out_cap, int32_t* out_status) {
    if (!url || !json_body || !out_body || out_cap == 0) return 0;
    out_body[0] = '\0';
    if (out_status) *out_status = 0;

    WCHAR wurl[1024];
    utf8_to_wide(url, wurl, 1024);
    URL_COMPONENTS uc;
    memset(&uc, 0, sizeof(uc));
    uc.dwStructSize = sizeof(uc);
    WCHAR host[256] = {0}, path[768] = {0};
    uc.lpszHostName = host; uc.dwHostNameLength = 256;
    uc.lpszUrlPath  = path; uc.dwUrlPathLength  = 768;
    if (!WinHttpCrackUrl(wurl, 0, 0, &uc)) return 0;

    HINTERNET hSession = WinHttpOpen(L"Hush/1.0", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                                     WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!hSession) return 0;
    int t = timeout_ms > 500 ? timeout_ms : 8000;
    WinHttpSetTimeouts(hSession, t, t, t, t);

    HINTERNET hConnect = WinHttpConnect(hSession, host, uc.nPort, 0);
    DWORD flags = (uc.nScheme == INTERNET_SCHEME_HTTPS) ? WINHTTP_FLAG_SECURE : 0;
    HINTERNET hRequest = hConnect ? WinHttpOpenRequest(hConnect, L"POST", path, NULL,
                                                       WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags) : NULL;
    int32_t ok = 0;
    if (hRequest) {
        char hdrs[1024];
        int hlen = snprintf(hdrs, sizeof(hdrs), "Content-Type: application/json\r\n");
        if (auth_header && auth_header[0]) {
            hlen += snprintf(hdrs + hlen, sizeof(hdrs) - (size_t)hlen, "%s\r\n", auth_header);
        }
        if (extra_hdr_name && extra_hdr_name[0] && extra_hdr_val && extra_hdr_val[0]) {
            hlen += snprintf(hdrs + hlen, sizeof(hdrs) - (size_t)hlen, "%s: %s\r\n", extra_hdr_name, extra_hdr_val);
        }
        WCHAR whdrs[1024];
        utf8_to_wide(hdrs, whdrs, 1024);

        DWORD body_len = (DWORD)strlen(json_body);
        if (WinHttpSendRequest(hRequest, whdrs, (DWORD)-1, (LPVOID)json_body, body_len, body_len, 0) &&
            WinHttpReceiveResponse(hRequest, NULL)) {
            DWORD status = 0, st_sz = sizeof(status);
            WinHttpQueryHeaders(hRequest, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, NULL, &status, &st_sz, NULL);
            if (out_status) *out_status = (int32_t)status;

            uint32_t pos = 0;
            DWORD avail = 0;
            while (WinHttpQueryDataAvailable(hRequest, &avail) && avail > 0 && pos + 1 < out_cap) {
                DWORD want = avail;
                if (want > out_cap - 1 - pos) want = out_cap - 1 - pos;
                DWORD got = 0;
                if (!WinHttpReadData(hRequest, out_body + pos, want, &got) || got == 0) break;
                pos += got;
            }
            out_body[pos] = '\0';
            ok = (status >= 200 && status < 300) ? 1 : 0;
        }
        WinHttpCloseHandle(hRequest);
    }
    if (hConnect) WinHttpCloseHandle(hConnect);
    WinHttpCloseHandle(hSession);
    return ok;
}

/* ---- Windows Credential Manager (API Keys) ---- */
int32_t hush_sys_secret_set(const char* name, const char* value) {
    if (!name || !value) return 0;
    char full[128];
    snprintf(full, sizeof(full), "Hush:%s", name);
    WCHAR wtarget[128];
    utf8_to_wide(full, wtarget, 128);

    CREDENTIALW cred;
    memset(&cred, 0, sizeof(cred));
    cred.Type = CRED_TYPE_GENERIC;
    cred.TargetName = wtarget;
    cred.CredentialBlobSize = (DWORD)strlen(value);
    cred.CredentialBlob = (LPBYTE)value;
    cred.Persist = CRED_PERSIST_LOCAL_MACHINE;
    cred.UserName = L"hush";
    return CredWriteW(&cred, 0) ? 1 : 0;
}

int32_t hush_sys_secret_get(const char* name, char* out_buf, uint64_t out_cap) {
    if (!name || !out_buf || out_cap == 0) return 0;
    out_buf[0] = '\0';
    char full[128];
    snprintf(full, sizeof(full), "Hush:%s", name);
    WCHAR wtarget[128];
    utf8_to_wide(full, wtarget, 128);

    PCREDENTIALW pcred = NULL;
    if (!CredReadW(wtarget, CRED_TYPE_GENERIC, 0, &pcred) || !pcred) return 0;
    uint32_t n = pcred->CredentialBlobSize;
    if (n >= out_cap) n = out_cap - 1;
    memcpy(out_buf, pcred->CredentialBlob, n);
    out_buf[n] = '\0';
    CredFree(pcred);
    return (int32_t)n;
}

int32_t hush_sys_secret_delete(const char* name) {
    if (!name) return 0;
    char full[128];
    snprintf(full, sizeof(full), "Hush:%s", name);
    WCHAR wtarget[128];
    utf8_to_wide(full, wtarget, 128);
    return CredDeleteW(wtarget, CRED_TYPE_GENERIC, 0) ? 1 : 0;
}

/* ---- Custom Frameless Native Titlebar & Window Controls ---- */

typedef struct {
    int cxLeftWidth;
    int cxRightWidth;
    int cyTopHeight;
    int cyBottomHeight;
} HUSH_MARGINS;

typedef HRESULT (WINAPI *PFN_DwmExtendFrameIntoClientArea)(HWND, const HUSH_MARGINS*);
typedef HRESULT (WINAPI *PFN_DwmSetWindowAttribute)(HWND, DWORD, LPCVOID, DWORD);
typedef UINT    (WINAPI *PFN_GetDpiForWindow)(HWND);
typedef int     (WINAPI *PFN_GetSystemMetricsForDpi)(int, UINT);

static HWND    g_main_hwnd = NULL;
static WNDPROC g_orig_main_wndproc = NULL;
static int32_t g_titlebar_h = 38;
static int32_t g_controls_w = 132;

static UINT hush_get_hwnd_dpi(HWND hwnd) {
    HMODULE u32 = GetModuleHandleW(L"user32.dll");
    if (u32) {
        PFN_GetDpiForWindow fn = (PFN_GetDpiForWindow)GetProcAddress(u32, "GetDpiForWindow");
        if (fn) {
            UINT d = fn(hwnd);
            if (d >= 72) return d;
        }
    }
    return 96;
}

static int hush_get_metric_dpi(int idx, UINT dpi) {
    HMODULE u32 = GetModuleHandleW(L"user32.dll");
    if (u32) {
        PFN_GetSystemMetricsForDpi fn = (PFN_GetSystemMetricsForDpi)GetProcAddress(u32, "GetSystemMetricsForDpi");
        if (fn) return fn(idx, dpi);
    }
    return GetSystemMetrics(idx);
}

static void apply_dwm_frame(HWND hwnd, int32_t dark_mode) {
    if (!hwnd) return;
    HMODULE dwm = LoadLibraryW(L"dwmapi.dll");
    if (!dwm) return;
    PFN_DwmSetWindowAttribute set_attr = (PFN_DwmSetWindowAttribute)GetProcAddress(dwm, "DwmSetWindowAttribute");
    PFN_DwmExtendFrameIntoClientArea extend_frame = (PFN_DwmExtendFrameIntoClientArea)GetProcAddress(dwm, "DwmExtendFrameIntoClientArea");

    if (set_attr) {
        DWORD dark = dark_mode ? 1 : 0;
        set_attr(hwnd, 20 /* DWMWA_USE_IMMERSIVE_DARK_MODE */, &dark, sizeof(dark));
        DWORD corner = 2 /* DWMWCP_ROUND */;
        set_attr(hwnd, 33 /* DWMWA_WINDOW_CORNER_PREFERENCE */, &corner, sizeof(corner));
        COLORREF border = dark_mode ? RGB(42, 42, 48) : RGB(212, 212, 216);
        set_attr(hwnd, 34 /* DWMWA_BORDER_COLOR */, &border, sizeof(border));
    }
    if (extend_frame) {
        /* 1px top sheet preserves native Windows 11 DWM drop shadow & rounded border cleanly */
        HUSH_MARGINS m = { 0, 0, 1, 0 };
        extend_frame(hwnd, &m);
    }
}

static LRESULT CALLBACK hush_main_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCCALCSIZE && wp == TRUE) {
        NCCALCSIZE_PARAMS* ncp = (NCCALCSIZE_PARAMS*)lp;
        if (IsZoomed(hwnd)) {
            UINT dpi = hush_get_hwnd_dpi(hwnd);
            int pad = hush_get_metric_dpi(SM_CXPADDEDBORDER, dpi);
            int fx = hush_get_metric_dpi(SM_CXSIZEFRAME, dpi) + pad;
            int fy = hush_get_metric_dpi(SM_CYSIZEFRAME, dpi) + pad;
            ncp->rgrc[0].left   += fx;
            ncp->rgrc[0].right  -= fx;
            ncp->rgrc[0].top    += fy;
            ncp->rgrc[0].bottom -= fy;
        }
        return 0;
    }

    if (msg == WM_NCHITTEST) {
        POINT pt = { (int)(short)LOWORD(lp), (int)(short)HIWORD(lp) };
        RECT rc;
        GetWindowRect(hwnd, &rc);
        UINT dpi = hush_get_hwnd_dpi(hwnd);
        float scale = (float)dpi / 96.0f;

        int title_h = (int)((float)g_titlebar_h * scale + 0.5f);
        int ctrl_w  = (int)((float)g_controls_w * scale + 0.5f);

        if (!IsZoomed(hwnd)) {
            int b = (int)(6.0f * scale + 0.5f);
            int top_b = (pt.x >= rc.right - ctrl_w) ? (int)(3.0f * scale + 0.5f) : b;
            int on_l = pt.x <  rc.left   + b;
            int on_r = pt.x >= rc.right  - b;
            int on_t = pt.y <  rc.top    + top_b;
            int on_b = pt.y >= rc.bottom - b;

            if (on_t && on_l) return HTTOPLEFT;
            if (on_t && on_r) return HTTOPRIGHT;
            if (on_b && on_l) return HTBOTTOMLEFT;
            if (on_b && on_r) return HTBOTTOMRIGHT;
            if (on_l) return HTLEFT;
            if (on_r) return HTRIGHT;
            if (on_t) return HTTOP;
            if (on_b) return HTBOTTOM;
        }

        if (pt.y >= rc.top && pt.y < rc.top + title_h) {
            if (pt.x >= rc.right - ctrl_w) {
                return HTCLIENT;
            }
            return HTCAPTION;
        }
        return HTCLIENT;
    }

    if (msg == WM_NCACTIVATE) {
        /* Suppress legacy Win32 non-client caption repaint flash on focus change */
        return TRUE;
    }

    if (msg == WM_NCDESTROY) {
        WNDPROC orig = g_orig_main_wndproc;
        if (orig) {
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, (LONG_PTR)orig);
            g_orig_main_wndproc = NULL;
            g_main_hwnd = NULL;
            return CallWindowProcW(orig, hwnd, msg, wp, lp);
        }
    }

    return g_orig_main_wndproc ? CallWindowProcW(g_orig_main_wndproc, hwnd, msg, wp, lp)
                               : DefWindowProcW(hwnd, msg, wp, lp);
}

typedef struct {
    DWORD pid;
    HWND  found;
} FindMainCtx;

static BOOL CALLBACK enum_find_main_cb(HWND hwnd, LPARAM lp) {
    FindMainCtx* ctx = (FindMainCtx*)lp;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid != ctx->pid) return TRUE;
    WCHAR title[64];
    title[0] = 0;
    GetWindowTextW(hwnd, title, 64);
    if (wcscmp(title, L"Hush") == 0) {
        LONG_PTR style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        if ((style & WS_OVERLAPPEDWINDOW) != 0 || (style & WS_CAPTION) != 0) {
            ctx->found = hwnd;
            return FALSE;
        }
    }
    return TRUE;
}

int32_t hush_win_attach_custom_titlebar(int32_t titlebar_h_px, int32_t controls_w_px, int32_t dark_mode) {
    if (titlebar_h_px > 0) g_titlebar_h = titlebar_h_px;
    if (controls_w_px > 0) g_controls_w = controls_w_px;

    if (g_main_hwnd && IsWindow(g_main_hwnd) && g_orig_main_wndproc) {
        apply_dwm_frame(g_main_hwnd, dark_mode);
        return 1;
    }

    FindMainCtx ctx;
    ctx.pid = GetCurrentProcessId();
    ctx.found = NULL;
    EnumWindows(enum_find_main_cb, (LPARAM)&ctx);
    if (!ctx.found) return 0;

    g_main_hwnd = ctx.found;
    g_orig_main_wndproc = (WNDPROC)SetWindowLongPtrW(g_main_hwnd, GWLP_WNDPROC, (LONG_PTR)hush_main_wndproc);
    {
        HMODULE hm = GetModuleHandleW(NULL);
        HICON hbig = (HICON)LoadImageW(hm, MAKEINTRESOURCEW(1), IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR);
        HICON hsm  = (HICON)LoadImageW(hm, MAKEINTRESOURCEW(1), IMAGE_ICON, 16, 16, LR_DEFAULTCOLOR);
        if (hbig) SendMessageW(g_main_hwnd, WM_SETICON, ICON_BIG, (LPARAM)hbig);
        if (hsm)  SendMessageW(g_main_hwnd, WM_SETICON, ICON_SMALL, (LPARAM)hsm);
    }
    apply_dwm_frame(g_main_hwnd, dark_mode);
    SetWindowPos(g_main_hwnd, NULL, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    return 1;
}

void hush_win_set_dark_frame(int32_t dark_mode) {
    if (g_main_hwnd && IsWindow(g_main_hwnd)) {
        apply_dwm_frame(g_main_hwnd, dark_mode);
    }
}

void hush_win_minimize(void) {
    if (g_main_hwnd && IsWindow(g_main_hwnd)) {
        ShowWindow(g_main_hwnd, SW_MINIMIZE);
    }
}

void hush_win_toggle_maximize(void) {
    if (g_main_hwnd && IsWindow(g_main_hwnd)) {
        ShowWindow(g_main_hwnd, IsZoomed(g_main_hwnd) ? SW_RESTORE : SW_MAXIMIZE);
    }
}

int32_t hush_win_is_maximized(void) {
    if (g_main_hwnd && IsWindow(g_main_hwnd)) {
        return IsZoomed(g_main_hwnd) ? 1 : 0;
    }
    return 0;
}
