/* Offline Windows regression test. Compile with gcc tests/mute_hotkey.c -luser32.
   Drive the hook directly, without registering it or changing any audio device. */
#include <assert.h>
#include <windows.h>
#define CallNextHookEx(h, n, w, l) 0
#include "../native/hush_hotkey.c"

static void key(UINT vk, int down) {
    KBDLLHOOKSTRUCT kb = {0};
    kb.vkCode = vk;
    kb.time = GetTickCount();
    ll_keyboard_proc(HC_ACTION, down ? WM_KEYDOWN : WM_KEYUP, (LPARAM)&kb);
}

static void chord(void) {
    key(VK_LCONTROL, 1);
    key(VK_LSHIFT, 1);
    key('M', 1);
    key('M', 1);
    key('M', 0);
    key(VK_LSHIFT, 0);
    key(VK_LCONTROL, 0);
}

int main(void) {
    InitializeCriticalSection(&g_cfg_cs);
    g_cs_inited = 1;
    hush_hotkey_update("win+space", "escape", "ctrl+alt+v", 0);
    chord();
    assert(g_ring_head == 0);
    hush_hotkey_start_capture(3);
    chord();
    assert(g_ring_head == 3);
    assert(g_ring[2].kind == HUSH_HK_CAPTURE_DONE && g_ring[2].target == 3);
    assert(strcmp(g_ring[2].text, "ctrl+shift+m") == 0);
    hush_hotkey_set_mute(g_ring[2].text);
    chord();
    assert(g_ring_head == 4 && g_ring[3].kind == HUSH_HK_MUTE);
    hush_hotkey_set_mute("");
    chord();
    assert(g_ring_head == 4);
    hush_hotkey_set_mute("shift_left");
    key(VK_LSHIFT, 1);
    key('A', 1);
    key('A', 0);
    key(VK_LSHIFT, 0);
    assert(g_ring_head == 4);
    key(VK_LSHIFT, 1);
    key(VK_LSHIFT, 0);
    assert(g_ring_head == 5 && g_ring[4].kind == HUSH_HK_MUTE);
    DeleteCriticalSection(&g_cfg_cs);
    puts("PASS: unassigned, capture, toggle, repeat, clear and modifier chords");
}
