#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    Transcribe,
    Cancel,
}

#[derive(Debug, Clone)]
pub enum HotkeyEvent {
    TranscribeDown,
    TranscribeUp,
    CancelPressed,
    Captured {
        target: CaptureTarget,
        shortcut: Option<String>,
    },
}

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread;

    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
        VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2,
        VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12, VK_HOME,
        VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PAUSE,
        VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
        VK_SPACE, VK_TAB, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
        PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
        WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    use super::{CaptureTarget, HotkeyEvent};

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct ParsedShortcut {
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
        trigger_vk: u16,
        is_solo_modifier: bool,
    }

    impl ParsedShortcut {
        fn parse(raw: &str) -> Option<Self> {
            let parts: Vec<String> = raw
                .split('+')
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .collect();
            if parts.is_empty() {
                return None;
            }
            if parts.len() == 1
                && let Some(vk) = solo_modifier_vk(&parts[0])
            {
                return Some(Self {
                    ctrl: false,
                    alt: false,
                    shift: false,
                    win: false,
                    trigger_vk: vk,
                    is_solo_modifier: true,
                });
            }

            let mut ctrl = false;
            let mut alt = false;
            let mut shift = false;
            let mut win = false;
            let mut trigger_vk = None;

            for part in &parts {
                match part.as_str() {
                    "ctrl" | "control" => ctrl = true,
                    "alt" | "option" => alt = true,
                    "shift" => shift = true,
                    "win" | "super" | "meta" | "cmd" | "command" => win = true,
                    other => {
                        if let Some(vk) = token_to_vk(other) {
                            trigger_vk = Some(vk);
                        }
                    }
                }
            }

            Some(Self {
                ctrl,
                alt,
                shift,
                win,
                trigger_vk: trigger_vk?,
                is_solo_modifier: false,
            })
        }
    }

    #[derive(Default)]
    struct HookState {
        transcribe: Option<ParsedShortcut>,
        cancel: Option<ParsedShortcut>,
        transcribe_active: bool,
        capture: Option<CaptureTarget>,
        capture_saw_non_mod: bool,
        capture_pending_solo_mod: Option<u16>,
        mod_lctrl: bool,
        mod_rctrl: bool,
        mod_lalt: bool,
        mod_ralt: bool,
        mod_lshift: bool,
        mod_rshift: bool,
        mod_lwin: bool,
        mod_rwin: bool,
    }

    impl HookState {
        fn ctrl(&self) -> bool {
            self.mod_lctrl || self.mod_rctrl
        }
        fn alt(&self) -> bool {
            self.mod_lalt || self.mod_ralt
        }
        fn shift(&self) -> bool {
            self.mod_lshift || self.mod_rshift
        }
        fn win(&self) -> bool {
            self.mod_lwin || self.mod_rwin
        }

        fn update_modifier(&mut self, vk: u16, is_down: bool) {
            match vk {
                v if v == VK_LCONTROL.0 => self.mod_lctrl = is_down,
                v if v == VK_RCONTROL.0 => self.mod_rctrl = is_down,
                v if v == VK_CONTROL.0 => {
                    self.mod_lctrl = is_down;
                    self.mod_rctrl = is_down;
                }
                v if v == VK_LMENU.0 => self.mod_lalt = is_down,
                v if v == VK_RMENU.0 => self.mod_ralt = is_down,
                v if v == VK_MENU.0 => {
                    self.mod_lalt = is_down;
                    self.mod_ralt = is_down;
                }
                v if v == VK_LSHIFT.0 => self.mod_lshift = is_down,
                v if v == VK_RSHIFT.0 => self.mod_rshift = is_down,
                v if v == VK_SHIFT.0 => {
                    self.mod_lshift = is_down;
                    self.mod_rshift = is_down;
                }
                v if v == VK_LWIN.0 => self.mod_lwin = is_down,
                v if v == VK_RWIN.0 => self.mod_rwin = is_down,
                _ => {}
            }
        }

        fn matches(&self, sc: &ParsedShortcut, vk: u16) -> bool {
            if sc.is_solo_modifier {
                return vk == sc.trigger_vk;
            }
            vk == sc.trigger_vk
                && self.ctrl() == sc.ctrl
                && self.alt() == sc.alt
                && self.shift() == sc.shift
                && self.win() == sc.win
        }

        fn format_capture(&self, vk: u16) -> Option<String> {
            let key_name = vk_to_token(vk)?;
            let mut parts = Vec::new();
            if self.ctrl() {
                parts.push("ctrl".to_string());
            }
            if self.alt() {
                parts.push("alt".to_string());
            }
            if self.shift() {
                parts.push("shift".to_string());
            }
            if self.win() {
                parts.push("win".to_string());
            }
            parts.push(key_name);
            Some(parts.join("+"))
        }
    }

    struct SharedHookCtx {
        state: Mutex<HookState>,
        cancel_armed: Arc<AtomicBool>,
        emit: Box<dyn Fn(HotkeyEvent) + Send + Sync>,
    }

    static HOOK_CTX: OnceLock<SharedHookCtx> = OnceLock::new();

    pub struct HotkeyManager {
        thread_id: Arc<AtomicU32>,
        cancel_armed: Arc<AtomicBool>,
        join: Option<thread::JoinHandle<()>>,
    }

    impl HotkeyManager {
        pub fn spawn(
            transcribe_shortcut: &str,
            cancel_shortcut: &str,
            on_event: impl Fn(HotkeyEvent) + Send + Sync + 'static,
        ) -> Self {
            let cancel_armed = Arc::new(AtomicBool::new(false));
            let _ = HOOK_CTX.set(SharedHookCtx {
                state: Mutex::new(HookState {
                    transcribe: ParsedShortcut::parse(transcribe_shortcut),
                    cancel: ParsedShortcut::parse(cancel_shortcut),
                    ..HookState::default()
                }),
                cancel_armed: Arc::clone(&cancel_armed),
                emit: Box::new(on_event),
            });

            let thread_id = Arc::new(AtomicU32::new(0));
            let tid_clone = Arc::clone(&thread_id);

            let join = thread::Builder::new()
                .name("hush-hotkey".to_string())
                .spawn(move || unsafe {
                    tid_clone.store(GetCurrentThreadId(), Ordering::SeqCst);
                    let hook =
                        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0);
                    let Ok(hhook) = hook else {
                        tracing::error!("Failed to install global keyboard hook: {hook:?}");
                        return;
                    };

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    let _ = UnhookWindowsHookEx(hhook);
                })
                .expect("spawn hush-hotkey thread");

            Self {
                thread_id,
                cancel_armed,
                join: Some(join),
            }
        }

        pub fn update_shortcuts(&self, transcribe: &str, cancel: &str) {
            if let Some(ctx) = HOOK_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.transcribe = ParsedShortcut::parse(transcribe);
                st.cancel = ParsedShortcut::parse(cancel);
                st.transcribe_active = false;
            }
        }

        pub fn set_cancel_armed(&self, armed: bool) {
            self.cancel_armed.store(armed, Ordering::SeqCst);
        }

        pub fn start_capture(&self, target: CaptureTarget) {
            if let Some(ctx) = HOOK_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.capture = Some(target);
                st.capture_saw_non_mod = false;
                st.capture_pending_solo_mod = None;
            }
        }

        pub fn stop_capture(&self) {
            if let Some(ctx) = HOOK_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.capture = None;
                st.capture_saw_non_mod = false;
                st.capture_pending_solo_mod = None;
            }
        }
    }

    impl Drop for HotkeyManager {
        fn drop(&mut self) {
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(handle) = self.join.take() {
                let _ = handle.join();
            }
        }
    }

    unsafe extern "system" fn keyboard_hook_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code < 0 {
            return unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) };
        }

        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if (kb.flags.0 & LLKHF_INJECTED.0) != 0 {
            return unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) };
        }

        let msg = wparam.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let vk = kb.vkCode as u16;

        let Some(ctx) = HOOK_CTX.get() else {
            return unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) };
        };

        let mut swallow = false;
        let mut emit_event: Option<HotkeyEvent> = None;
        let mut suppress_alt_menu = false;

        if let Ok(mut st) = ctx.state.lock() {
            let is_mod = is_modifier_vk(vk);

            if is_down {
                if let Some(target) = st.capture {
                    if vk == VK_ESCAPE.0 {
                        st.capture = None;
                        st.capture_saw_non_mod = false;
                        st.capture_pending_solo_mod = None;
                        emit_event = Some(HotkeyEvent::Captured {
                            target,
                            shortcut: None,
                        });
                        swallow = true;
                    } else if is_mod {
                        st.update_modifier(vk, true);
                        st.capture_pending_solo_mod = solo_mod_vk_to_name(vk).map(|_| vk);
                    } else if let Some(formatted) = st.format_capture(vk) {
                        st.capture = None;
                        st.capture_saw_non_mod = true;
                        st.capture_pending_solo_mod = None;
                        emit_event = Some(HotkeyEvent::Captured {
                            target,
                            shortcut: Some(formatted),
                        });
                        swallow = true;
                    }
                } else {
                    if is_mod {
                        st.update_modifier(vk, true);
                    }

                    if ctx.cancel_armed.load(Ordering::SeqCst)
                        && let Some(cancel) = st.cancel.clone()
                        && st.matches(&cancel, vk)
                    {
                        emit_event = Some(HotkeyEvent::CancelPressed);
                        swallow = true;
                    }

                    if emit_event.is_none()
                        && let Some(sc) = st.transcribe.clone()
                        && st.matches(&sc, vk)
                    {
                        if !st.transcribe_active {
                            st.transcribe_active = true;
                            emit_event = Some(HotkeyEvent::TranscribeDown);
                        }
                        if !sc.is_solo_modifier {
                            swallow = true;
                            if sc.alt {
                                suppress_alt_menu = true;
                            }
                        }
                    }
                }
            } else if is_up {
                if let Some(target) = st.capture {
                    if is_mod {
                        st.update_modifier(vk, false);
                        if !st.capture_saw_non_mod
                            && let Some(pending_vk) = st.capture_pending_solo_mod
                            && pending_vk == vk
                            && let Some(name) = solo_mod_vk_to_name(vk)
                        {
                            st.capture = None;
                            st.capture_pending_solo_mod = None;
                            emit_event = Some(HotkeyEvent::Captured {
                                target,
                                shortcut: Some(name.to_string()),
                            });
                        }
                    }
                } else {
                    if let Some(sc) = st.transcribe.clone() {
                        let released_active = if sc.is_solo_modifier {
                            vk == sc.trigger_vk
                        } else {
                            vk == sc.trigger_vk
                                || (is_mod && !modifier_still_satisfied(&st, &sc, vk))
                        };

                        let was_active = st.transcribe_active;
                        if was_active && released_active {
                            st.transcribe_active = false;
                            emit_event = Some(HotkeyEvent::TranscribeUp);
                        }
                        if !sc.is_solo_modifier && vk == sc.trigger_vk && was_active {
                            swallow = true;
                        }
                    }
                    if is_mod {
                        st.update_modifier(vk, false);
                    }
                }
            }
        }

        if suppress_alt_menu {
            thread::spawn(|| {
                send_unassigned_vk_tap();
            });
        }

        if let Some(ev) = emit_event {
            (ctx.emit)(ev);
        }

        if swallow {
            LRESULT(1)
        } else {
            unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) }
        }
    }

    fn send_unassigned_vk_tap() {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0xE8),
                        wScan: 0,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0xE8),
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    fn modifier_still_satisfied(st: &HookState, sc: &ParsedShortcut, released_vk: u16) -> bool {
        let ctrl_now = match released_vk {
            v if v == VK_LCONTROL.0 => st.mod_rctrl,
            v if v == VK_RCONTROL.0 => st.mod_lctrl,
            v if v == VK_CONTROL.0 => false,
            _ => st.ctrl(),
        };
        let alt_now = match released_vk {
            v if v == VK_LMENU.0 => st.mod_ralt,
            v if v == VK_RMENU.0 => st.mod_lalt,
            v if v == VK_MENU.0 => false,
            _ => st.alt(),
        };
        let shift_now = match released_vk {
            v if v == VK_LSHIFT.0 => st.mod_rshift,
            v if v == VK_RSHIFT.0 => st.mod_lshift,
            v if v == VK_SHIFT.0 => false,
            _ => st.shift(),
        };
        let win_now = match released_vk {
            v if v == VK_LWIN.0 => st.mod_rwin,
            v if v == VK_RWIN.0 => st.mod_lwin,
            _ => st.win(),
        };

        (!sc.ctrl || ctrl_now)
            && (!sc.alt || alt_now)
            && (!sc.shift || shift_now)
            && (!sc.win || win_now)
    }

    fn is_modifier_vk(vk: u16) -> bool {
        matches!(
            vk,
            v if v == VK_LCONTROL.0
                || v == VK_RCONTROL.0
                || v == VK_CONTROL.0
                || v == VK_LMENU.0
                || v == VK_RMENU.0
                || v == VK_MENU.0
                || v == VK_LSHIFT.0
                || v == VK_RSHIFT.0
                || v == VK_SHIFT.0
                || v == VK_LWIN.0
                || v == VK_RWIN.0
        )
    }

    fn solo_modifier_vk(token: &str) -> Option<u16> {
        match token {
            "alt_right" | "ralt" => Some(VK_RMENU.0),
            "alt_left" | "lalt" => Some(VK_LMENU.0),
            "ctrl_right" | "rctrl" => Some(VK_RCONTROL.0),
            "ctrl_left" | "lctrl" => Some(VK_LCONTROL.0),
            "shift_right" | "rshift" => Some(VK_RSHIFT.0),
            "shift_left" | "lshift" => Some(VK_LSHIFT.0),
            "capslock" => Some(VK_CAPITAL.0),
            _ => None,
        }
    }

    fn solo_mod_vk_to_name(vk: u16) -> Option<&'static str> {
        match vk {
            v if v == VK_RMENU.0 => Some("alt_right"),
            v if v == VK_LMENU.0 => Some("alt_left"),
            v if v == VK_RCONTROL.0 => Some("ctrl_right"),
            v if v == VK_LCONTROL.0 => Some("ctrl_left"),
            v if v == VK_RSHIFT.0 => Some("shift_right"),
            v if v == VK_LSHIFT.0 => Some("shift_left"),
            _ => None,
        }
    }

    fn token_to_vk(token: &str) -> Option<u16> {
        match token {
            "space" => Some(VK_SPACE.0),
            "escape" | "esc" => Some(VK_ESCAPE.0),
            "enter" | "return" => Some(VK_RETURN.0),
            "tab" => Some(VK_TAB.0),
            "backspace" => Some(VK_BACK.0),
            "delete" | "del" => Some(VK_DELETE.0),
            "insert" | "ins" => Some(VK_INSERT.0),
            "home" => Some(VK_HOME.0),
            "end" => Some(VK_END.0),
            "pageup" => Some(VK_PRIOR.0),
            "pagedown" => Some(VK_NEXT.0),
            "up" => Some(VK_UP.0),
            "down" => Some(VK_DOWN.0),
            "left" => Some(VK_LEFT.0),
            "right" => Some(VK_RIGHT.0),
            "pause" => Some(VK_PAUSE.0),
            "capslock" => Some(VK_CAPITAL.0),
            "f1" => Some(VK_F1.0),
            "f2" => Some(VK_F2.0),
            "f3" => Some(VK_F3.0),
            "f4" => Some(VK_F4.0),
            "f5" => Some(VK_F5.0),
            "f6" => Some(VK_F6.0),
            "f7" => Some(VK_F7.0),
            "f8" => Some(VK_F8.0),
            "f9" => Some(VK_F9.0),
            "f10" => Some(VK_F10.0),
            "f11" => Some(VK_F11.0),
            "f12" => Some(VK_F12.0),
            "semicolon" => Some(0xBA),
            "equal" => Some(0xBB),
            "comma" => Some(0xBC),
            "minus" => Some(0xBD),
            "period" => Some(0xBE),
            "slash" => Some(0xBF),
            "backquote" | "grave" => Some(0xC0),
            "bracketleft" => Some(0xDB),
            "backslash" => Some(0xDC),
            "bracketright" => Some(0xDD),
            "quote" => Some(0xDE),
            s if s.len() == 1 => {
                let b = s.as_bytes()[0].to_ascii_uppercase();
                if b.is_ascii_alphanumeric() {
                    Some(u16::from(b))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn vk_to_token(vk: u16) -> Option<String> {
        let s = match vk {
            v if v == VK_SPACE.0 => "space",
            v if v == VK_ESCAPE.0 => "escape",
            v if v == VK_RETURN.0 => "enter",
            v if v == VK_TAB.0 => "tab",
            v if v == VK_BACK.0 => "backspace",
            v if v == VK_DELETE.0 => "delete",
            v if v == VK_INSERT.0 => "insert",
            v if v == VK_HOME.0 => "home",
            v if v == VK_END.0 => "end",
            v if v == VK_PRIOR.0 => "pageup",
            v if v == VK_NEXT.0 => "pagedown",
            v if v == VK_UP.0 => "up",
            v if v == VK_DOWN.0 => "down",
            v if v == VK_LEFT.0 => "left",
            v if v == VK_RIGHT.0 => "right",
            v if v == VK_PAUSE.0 => "pause",
            v if v == VK_CAPITAL.0 => "capslock",
            v if v == VK_F1.0 => "f1",
            v if v == VK_F2.0 => "f2",
            v if v == VK_F3.0 => "f3",
            v if v == VK_F4.0 => "f4",
            v if v == VK_F5.0 => "f5",
            v if v == VK_F6.0 => "f6",
            v if v == VK_F7.0 => "f7",
            v if v == VK_F8.0 => "f8",
            v if v == VK_F9.0 => "f9",
            v if v == VK_F10.0 => "f10",
            v if v == VK_F11.0 => "f11",
            v if v == VK_F12.0 => "f12",
            0xBA => "semicolon",
            0xBB => "equal",
            0xBC => "comma",
            0xBD => "minus",
            0xBE => "period",
            0xBF => "slash",
            0xC0 => "backquote",
            0xDB => "bracketleft",
            0xDC => "backslash",
            0xDD => "bracketright",
            0xDE => "quote",
            0x30..=0x39 | 0x41..=0x5A => {
                return Some((vk as u8 as char).to_ascii_lowercase().to_string());
            }
            _ => return None,
        };
        Some(s.to_string())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread;

    use super::{CaptureTarget, HotkeyEvent};

    type CFMachPortRef = *mut c_void;
    type CFRunLoopRef = *mut c_void;
    type CFRunLoopSourceRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CGEventTapProxy = *mut c_void;
    type CGEventRef = *mut c_void;

    const K_CG_SESSION_EVENT_TAP: u32 = 1;
    const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;

    const K_CG_EVENT_KEY_DOWN: u32 = 10;
    const K_CG_EVENT_KEY_UP: u32 = 11;
    const K_CG_EVENT_FLAGS_CHANGED: u32 = 12;
    const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

    const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;
    const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
    const K_CG_EVENT_FLAG_MASK_CONTROL: u64 = 0x0004_0000;
    const K_CG_EVENT_FLAG_MASK_ALTERNATE: u64 = 0x0008_0000;
    const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

    type CGEventTapCallBack = unsafe extern "C" fn(
        proxy: CGEventTapProxy,
        event_type: u32,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: u64,
            callback: CGEventTapCallBack,
            user_info: *mut c_void,
        ) -> CFMachPortRef;
        fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
        fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
        fn CGEventGetFlags(event: CGEventRef) -> u64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopCommonModes: CFStringRef;
        fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: CFMachPortRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopRun();
        fn CFRunLoopStop(rl: CFRunLoopRef);
        fn CFRelease(cf: *const c_void);
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct ParsedShortcut {
        ctrl: bool,
        alt: bool,
        shift: bool,
        cmd: bool,
        keycode: u16,
        is_solo_modifier: bool,
    }

    impl ParsedShortcut {
        fn parse(raw: &str) -> Option<Self> {
            let parts: Vec<String> = raw
                .split('+')
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .collect();
            if parts.is_empty() {
                return None;
            }
            if parts.len() == 1
                && let Some(kc) = solo_modifier_kc(&parts[0])
            {
                return Some(Self {
                    ctrl: false,
                    alt: false,
                    shift: false,
                    cmd: false,
                    keycode: kc,
                    is_solo_modifier: true,
                });
            }

            let mut ctrl = false;
            let mut alt = false;
            let mut shift = false;
            let mut cmd = false;
            let mut keycode = None;

            for part in &parts {
                match part.as_str() {
                    "ctrl" | "control" => ctrl = true,
                    "alt" | "option" => alt = true,
                    "shift" => shift = true,
                    "win" | "super" | "meta" | "cmd" | "command" => cmd = true,
                    other => {
                        if let Some(kc) = token_to_kc(other) {
                            keycode = Some(kc);
                        }
                    }
                }
            }

            Some(Self {
                ctrl,
                alt,
                shift,
                cmd,
                keycode: keycode?,
                is_solo_modifier: false,
            })
        }
    }

    #[derive(Default)]
    struct TapState {
        transcribe: Option<ParsedShortcut>,
        cancel: Option<ParsedShortcut>,
        transcribe_active: bool,
        capture: Option<CaptureTarget>,
        capture_saw_non_mod: bool,
        capture_pending_solo_mod: Option<u16>,
        mod_ctrl: bool,
        mod_alt: bool,
        mod_shift: bool,
        mod_cmd: bool,
    }

    impl TapState {
        fn sync_flags(&mut self, flags: u64) {
            self.mod_ctrl = (flags & K_CG_EVENT_FLAG_MASK_CONTROL) != 0;
            self.mod_alt = (flags & K_CG_EVENT_FLAG_MASK_ALTERNATE) != 0;
            self.mod_shift = (flags & K_CG_EVENT_FLAG_MASK_SHIFT) != 0;
            self.mod_cmd = (flags & K_CG_EVENT_FLAG_MASK_COMMAND) != 0;
        }

        fn matches(&self, sc: &ParsedShortcut, kc: u16) -> bool {
            if sc.is_solo_modifier {
                return kc == sc.keycode;
            }
            kc == sc.keycode
                && self.mod_ctrl == sc.ctrl
                && self.mod_alt == sc.alt
                && self.mod_shift == sc.shift
                && self.mod_cmd == sc.cmd
        }

        fn format_capture(&self, kc: u16) -> Option<String> {
            let key = kc_to_token(kc)?;
            let mut parts = Vec::new();
            if self.mod_ctrl {
                parts.push("ctrl".to_string());
            }
            if self.mod_alt {
                parts.push("alt".to_string());
            }
            if self.mod_shift {
                parts.push("shift".to_string());
            }
            if self.mod_cmd {
                parts.push("cmd".to_string());
            }
            parts.push(key);
            Some(parts.join("+"))
        }
    }

    struct SharedTapCtx {
        state: Mutex<TapState>,
        cancel_armed: Arc<AtomicBool>,
        tap_port: AtomicPtr<c_void>,
        emit: Box<dyn Fn(HotkeyEvent) + Send + Sync>,
    }

    static TAP_CTX: OnceLock<SharedTapCtx> = OnceLock::new();

    pub struct HotkeyManager {
        run_loop: Arc<AtomicPtr<c_void>>,
        cancel_armed: Arc<AtomicBool>,
        join: Option<thread::JoinHandle<()>>,
    }

    impl HotkeyManager {
        pub fn spawn(
            transcribe_shortcut: &str,
            cancel_shortcut: &str,
            on_event: impl Fn(HotkeyEvent) + Send + Sync + 'static,
        ) -> Self {
            let cancel_armed = Arc::new(AtomicBool::new(false));
            let _ = TAP_CTX.set(SharedTapCtx {
                state: Mutex::new(TapState {
                    transcribe: ParsedShortcut::parse(transcribe_shortcut),
                    cancel: ParsedShortcut::parse(cancel_shortcut),
                    ..TapState::default()
                }),
                cancel_armed: Arc::clone(&cancel_armed),
                tap_port: AtomicPtr::new(ptr::null_mut()),
                emit: Box::new(on_event),
            });

            let run_loop = Arc::new(AtomicPtr::new(ptr::null_mut()));
            let rl_clone = Arc::clone(&run_loop);

            let join = thread::Builder::new()
                .name("hush-hotkey".to_string())
                .spawn(move || unsafe {
                    let mask = (1u64 << K_CG_EVENT_KEY_DOWN)
                        | (1u64 << K_CG_EVENT_KEY_UP)
                        | (1u64 << K_CG_EVENT_FLAGS_CHANGED);
                    let tap = CGEventTapCreate(
                        K_CG_SESSION_EVENT_TAP,
                        K_CG_HEAD_INSERT_EVENT_TAP,
                        K_CG_EVENT_TAP_OPTION_DEFAULT,
                        mask,
                        macos_tap_callback,
                        ptr::null_mut(),
                    );
                    if tap.is_null() {
                        tracing::warn!(
                            "macOS CGEventTap unavailable — grant Input Monitoring / Accessibility permission in System Settings"
                        );
                        return;
                    }
                    if let Some(ctx) = TAP_CTX.get() {
                        ctx.tap_port.store(tap, Ordering::SeqCst);
                    }
                    let source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
                    let rl = CFRunLoopGetCurrent();
                    rl_clone.store(rl, Ordering::SeqCst);
                    CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                    CGEventTapEnable(tap, true);
                    CFRunLoopRun();
                    rl_clone.store(ptr::null_mut(), Ordering::SeqCst);
                    if !source.is_null() {
                        CFRelease(source);
                    }
                    CFRelease(tap);
                })
                .expect("spawn hush-hotkey thread");

            Self {
                run_loop,
                cancel_armed,
                join: Some(join),
            }
        }

        pub fn update_shortcuts(&self, transcribe: &str, cancel: &str) {
            if let Some(ctx) = TAP_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.transcribe = ParsedShortcut::parse(transcribe);
                st.cancel = ParsedShortcut::parse(cancel);
                st.transcribe_active = false;
            }
        }

        pub fn set_cancel_armed(&self, armed: bool) {
            self.cancel_armed.store(armed, Ordering::SeqCst);
        }

        pub fn start_capture(&self, target: CaptureTarget) {
            if let Some(ctx) = TAP_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.capture = Some(target);
                st.capture_saw_non_mod = false;
                st.capture_pending_solo_mod = None;
            }
        }

        pub fn stop_capture(&self) {
            if let Some(ctx) = TAP_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.capture = None;
                st.capture_saw_non_mod = false;
                st.capture_pending_solo_mod = None;
            }
        }
    }

    impl Drop for HotkeyManager {
        fn drop(&mut self) {
            let rl = self.run_loop.load(Ordering::SeqCst);
            if !rl.is_null() {
                unsafe {
                    CFRunLoopStop(rl);
                }
            }
            if let Some(handle) = self.join.take() {
                let _ = handle.join();
            }
        }
    }

    unsafe extern "C" fn macos_tap_callback(
        _proxy: CGEventTapProxy,
        event_type: u32,
        event: CGEventRef,
        _user_info: *mut c_void,
    ) -> CGEventRef {
        let Some(ctx) = TAP_CTX.get() else {
            return event;
        };

        if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
            || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
        {
            let tap = ctx.tap_port.load(Ordering::SeqCst);
            if !tap.is_null() {
                unsafe {
                    CGEventTapEnable(tap, true);
                }
            }
            return event;
        }

        let kc = unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) } as u16;
        let flags = unsafe { CGEventGetFlags(event) };

        let mut swallow = false;
        let mut emit_event: Option<HotkeyEvent> = None;

        if let Ok(mut st) = ctx.state.lock() {
            let prev_ctrl = st.mod_ctrl;
            let prev_alt = st.mod_alt;
            let prev_shift = st.mod_shift;
            let prev_cmd = st.mod_cmd;
            st.sync_flags(flags);

            match event_type {
                K_CG_EVENT_KEY_DOWN => {
                    if let Some(target) = st.capture {
                        if kc == 0x35 {
                            st.capture = None;
                            st.capture_saw_non_mod = false;
                            st.capture_pending_solo_mod = None;
                            emit_event = Some(HotkeyEvent::Captured {
                                target,
                                shortcut: None,
                            });
                            swallow = true;
                        } else if let Some(formatted) = st.format_capture(kc) {
                            st.capture = None;
                            st.capture_saw_non_mod = true;
                            st.capture_pending_solo_mod = None;
                            emit_event = Some(HotkeyEvent::Captured {
                                target,
                                shortcut: Some(formatted),
                            });
                            swallow = true;
                        }
                    } else {
                        if ctx.cancel_armed.load(Ordering::SeqCst)
                            && let Some(cancel) = st.cancel.clone()
                            && st.matches(&cancel, kc)
                        {
                            emit_event = Some(HotkeyEvent::CancelPressed);
                            swallow = true;
                        }
                        if emit_event.is_none()
                            && let Some(sc) = st.transcribe.clone()
                            && st.matches(&sc, kc)
                        {
                            if !st.transcribe_active {
                                st.transcribe_active = true;
                                emit_event = Some(HotkeyEvent::TranscribeDown);
                            }
                            if !sc.is_solo_modifier {
                                swallow = true;
                            }
                        }
                    }
                }
                K_CG_EVENT_KEY_UP => {
                    if st.capture.is_none()
                        && let Some(sc) = st.transcribe.clone()
                        && !sc.is_solo_modifier
                        && kc == sc.keycode
                        && st.transcribe_active
                    {
                        st.transcribe_active = false;
                        emit_event = Some(HotkeyEvent::TranscribeUp);
                        swallow = true;
                    }
                }
                K_CG_EVENT_FLAGS_CHANGED => {
                    let mod_down = match kc {
                        0x3A | 0x3D => !prev_alt && st.mod_alt,
                        0x3B | 0x3E => !prev_ctrl && st.mod_ctrl,
                        0x38 | 0x3C => !prev_shift && st.mod_shift,
                        0x37 | 0x36 => !prev_cmd && st.mod_cmd,
                        _ => false,
                    };
                    let mod_up = match kc {
                        0x3A | 0x3D => prev_alt && !st.mod_alt,
                        0x3B | 0x3E => prev_ctrl && !st.mod_ctrl,
                        0x38 | 0x3C => prev_shift && !st.mod_shift,
                        0x37 | 0x36 => prev_cmd && !st.mod_cmd,
                        _ => false,
                    };

                    if let Some(target) = st.capture {
                        if mod_down && solo_mod_kc_to_name(kc).is_some() {
                            st.capture_pending_solo_mod = Some(kc);
                        } else if mod_up
                            && !st.capture_saw_non_mod
                            && st.capture_pending_solo_mod == Some(kc)
                            && let Some(name) = solo_mod_kc_to_name(kc)
                        {
                            st.capture = None;
                            st.capture_pending_solo_mod = None;
                            emit_event = Some(HotkeyEvent::Captured {
                                target,
                                shortcut: Some(name.to_string()),
                            });
                        }
                    } else if let Some(sc) = st.transcribe.clone() {
                        if sc.is_solo_modifier && kc == sc.keycode {
                            if mod_down && !st.transcribe_active {
                                st.transcribe_active = true;
                                emit_event = Some(HotkeyEvent::TranscribeDown);
                            } else if mod_up && st.transcribe_active {
                                st.transcribe_active = false;
                                emit_event = Some(HotkeyEvent::TranscribeUp);
                            }
                        } else if st.transcribe_active {
                            let still_held = (!sc.ctrl || st.mod_ctrl)
                                && (!sc.alt || st.mod_alt)
                                && (!sc.shift || st.mod_shift)
                                && (!sc.cmd || st.mod_cmd);
                            if !still_held {
                                st.transcribe_active = false;
                                emit_event = Some(HotkeyEvent::TranscribeUp);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(ev) = emit_event {
            (ctx.emit)(ev);
        }

        if swallow { ptr::null_mut() } else { event }
    }

    fn solo_modifier_kc(token: &str) -> Option<u16> {
        match token {
            "alt_right" | "ralt" | "option_right" => Some(0x3D),
            "alt_left" | "lalt" | "option_left" => Some(0x3A),
            "ctrl_right" | "rctrl" => Some(0x3E),
            "ctrl_left" | "lctrl" => Some(0x3B),
            "shift_right" | "rshift" => Some(0x3C),
            "shift_left" | "lshift" => Some(0x38),
            "cmd_right" | "rcmd" => Some(0x36),
            "cmd_left" | "lcmd" => Some(0x37),
            "capslock" => Some(0x39),
            _ => None,
        }
    }

    fn solo_mod_kc_to_name(kc: u16) -> Option<&'static str> {
        match kc {
            0x3D => Some("alt_right"),
            0x3A => Some("alt_left"),
            0x3E => Some("ctrl_right"),
            0x3B => Some("ctrl_left"),
            0x3C => Some("shift_right"),
            0x38 => Some("shift_left"),
            0x36 => Some("cmd_right"),
            0x37 => Some("cmd_left"),
            _ => None,
        }
    }

    fn token_to_kc(token: &str) -> Option<u16> {
        Some(match token {
            "space" => 0x31,
            "escape" | "esc" => 0x35,
            "enter" | "return" => 0x24,
            "tab" => 0x30,
            "backspace" => 0x33,
            "delete" | "del" => 0x75,
            "home" => 0x73,
            "end" => 0x77,
            "pageup" => 0x74,
            "pagedown" => 0x79,
            "up" => 0x7E,
            "down" => 0x7D,
            "left" => 0x7B,
            "right" => 0x7C,
            "capslock" => 0x39,
            "f1" => 0x7A,
            "f2" => 0x78,
            "f3" => 0x63,
            "f4" => 0x76,
            "f5" => 0x60,
            "f6" => 0x61,
            "f7" => 0x62,
            "f8" => 0x64,
            "f9" => 0x65,
            "f10" => 0x6D,
            "f11" => 0x67,
            "f12" => 0x6F,
            "a" => 0x00,
            "s" => 0x01,
            "d" => 0x02,
            "f" => 0x03,
            "h" => 0x04,
            "g" => 0x05,
            "z" => 0x06,
            "x" => 0x07,
            "c" => 0x08,
            "v" => 0x09,
            "b" => 0x0B,
            "q" => 0x0C,
            "w" => 0x0D,
            "e" => 0x0E,
            "r" => 0x0F,
            "y" => 0x10,
            "t" => 0x11,
            "1" => 0x12,
            "2" => 0x13,
            "3" => 0x14,
            "4" => 0x15,
            "6" => 0x16,
            "5" => 0x17,
            "equal" => 0x18,
            "9" => 0x19,
            "7" => 0x1A,
            "minus" => 0x1B,
            "8" => 0x1C,
            "0" => 0x1D,
            "bracketright" => 0x1E,
            "o" => 0x1F,
            "u" => 0x20,
            "bracketleft" => 0x21,
            "i" => 0x22,
            "p" => 0x23,
            "l" => 0x25,
            "j" => 0x26,
            "quote" => 0x27,
            "k" => 0x28,
            "semicolon" => 0x29,
            "backslash" => 0x2A,
            "comma" => 0x2B,
            "slash" => 0x2C,
            "n" => 0x2D,
            "m" => 0x2E,
            "period" => 0x2F,
            "backquote" | "grave" => 0x32,
            _ => return None,
        })
    }

    fn kc_to_token(kc: u16) -> Option<String> {
        let s = match kc {
            0x31 => "space",
            0x35 => "escape",
            0x24 => "enter",
            0x30 => "tab",
            0x33 => "backspace",
            0x75 => "delete",
            0x73 => "home",
            0x77 => "end",
            0x74 => "pageup",
            0x79 => "pagedown",
            0x7E => "up",
            0x7D => "down",
            0x7B => "left",
            0x7C => "right",
            0x39 => "capslock",
            0x7A => "f1",
            0x78 => "f2",
            0x63 => "f3",
            0x76 => "f4",
            0x60 => "f5",
            0x61 => "f6",
            0x62 => "f7",
            0x64 => "f8",
            0x65 => "f9",
            0x6D => "f10",
            0x67 => "f11",
            0x6F => "f12",
            0x00 => "a",
            0x01 => "s",
            0x02 => "d",
            0x03 => "f",
            0x04 => "h",
            0x05 => "g",
            0x06 => "z",
            0x07 => "x",
            0x08 => "c",
            0x09 => "v",
            0x0B => "b",
            0x0C => "q",
            0x0D => "w",
            0x0E => "e",
            0x0F => "r",
            0x10 => "y",
            0x11 => "t",
            0x12 => "1",
            0x13 => "2",
            0x14 => "3",
            0x15 => "4",
            0x16 => "6",
            0x17 => "5",
            0x18 => "equal",
            0x19 => "9",
            0x1A => "7",
            0x1B => "minus",
            0x1C => "8",
            0x1D => "0",
            0x1E => "bracketright",
            0x1F => "o",
            0x20 => "u",
            0x21 => "bracketleft",
            0x22 => "i",
            0x23 => "p",
            0x25 => "l",
            0x26 => "j",
            0x27 => "quote",
            0x28 => "k",
            0x29 => "semicolon",
            0x2A => "backslash",
            0x2B => "comma",
            0x2C => "slash",
            0x2D => "n",
            0x2E => "m",
            0x2F => "period",
            0x32 => "backquote",
            _ => return None,
        };
        Some(s.to_string())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use std::ffi::{CString, c_char, c_int, c_uint, c_ulong, c_void};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use super::{CaptureTarget, HotkeyEvent};

    type Display = c_void;
    type Window = c_ulong;
    type KeySym = c_ulong;

    const SHIFT_MASK: c_uint = 1 << 0;
    const LOCK_MASK: c_uint = 1 << 1;
    const CONTROL_MASK: c_uint = 1 << 2;
    const MOD1_MASK: c_uint = 1 << 3; // Alt
    const MOD2_MASK: c_uint = 1 << 4; // NumLock
    const MOD4_MASK: c_uint = 1 << 6; // Super

    const GRAB_MODE_ASYNC: c_int = 1;
    const KEY_PRESS: c_int = 2;
    const KEY_RELEASE: c_int = 3;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XKeyEvent {
        event_type: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: *mut Display,
        window: Window,
        root: Window,
        subwindow: Window,
        time: c_ulong,
        x: c_int,
        y: c_int,
        x_root: c_int,
        y_root: c_int,
        state: c_uint,
        keycode: c_uint,
        same_screen: c_int,
    }

    #[repr(C)]
    union XEvent {
        event_type: c_int,
        xkey: XKeyEvent,
        pad: [isize; 24],
    }

    #[link(name = "X11")]
    unsafe extern "C" {
        fn XOpenDisplay(display_name: *const c_char) -> *mut Display;
        fn XCloseDisplay(display: *mut Display) -> c_int;
        fn XDefaultRootWindow(display: *mut Display) -> Window;
        fn XStringToKeysym(string: *const c_char) -> KeySym;
        fn XKeysymToKeycode(display: *mut Display, keysym: KeySym) -> u8;
        fn XKeycodeToKeysym(display: *mut Display, keycode: u8, index: c_int) -> KeySym;
        fn XGrabKey(
            display: *mut Display,
            keycode: c_int,
            modifiers: c_uint,
            grab_window: Window,
            owner_events: c_int,
            pointer_mode: c_int,
            keyboard_mode: c_int,
        ) -> c_int;
        fn XUngrabKey(
            display: *mut Display,
            keycode: c_int,
            modifiers: c_uint,
            grab_window: Window,
        ) -> c_int;
        fn XGrabKeyboard(
            display: *mut Display,
            grab_window: Window,
            owner_events: c_int,
            pointer_mode: c_int,
            keyboard_mode: c_int,
            time: c_ulong,
        ) -> c_int;
        fn XUngrabKeyboard(display: *mut Display, time: c_ulong) -> c_int;
        fn XPending(display: *mut Display) -> c_int;
        fn XNextEvent(display: *mut Display, event_return: *mut XEvent) -> c_int;
        fn XSync(display: *mut Display, discard: c_int) -> c_int;
    }

    #[derive(Debug, Clone)]
    struct LinuxBinding {
        keycode: u8,
        mods: c_uint,
    }

    struct SharedState {
        transcribe_raw: String,
        cancel_raw: String,
        dirty: bool,
        capture: Option<CaptureTarget>,
    }

    pub struct HotkeyManager {
        state: Arc<Mutex<SharedState>>,
        cancel_armed: Arc<AtomicBool>,
        shutdown: Arc<AtomicBool>,
        join: Option<thread::JoinHandle<()>>,
    }

    impl HotkeyManager {
        pub fn spawn(
            transcribe_shortcut: &str,
            cancel_shortcut: &str,
            on_event: impl Fn(HotkeyEvent) + Send + Sync + 'static,
        ) -> Self {
            let state = Arc::new(Mutex::new(SharedState {
                transcribe_raw: transcribe_shortcut.to_string(),
                cancel_raw: cancel_shortcut.to_string(),
                dirty: true,
                capture: None,
            }));
            let cancel_armed = Arc::new(AtomicBool::new(false));
            let shutdown = Arc::new(AtomicBool::new(false));

            let st_c = Arc::clone(&state);
            let armed_c = Arc::clone(&cancel_armed);
            let shut_c = Arc::clone(&shutdown);

            let join = thread::Builder::new()
                .name("hush-hotkey".to_string())
                .spawn(move || unsafe {
                    let display = XOpenDisplay(ptr::null());
                    if display.is_null() {
                        tracing::warn!(
                            "X11 display unavailable (pure Wayland session); global hotkeys require X11/XWayland"
                        );
                        return;
                    }
                    let root = XDefaultRootWindow(display);
                    let mut active_transcribe: Option<LinuxBinding> = None;
                    let mut active_cancel: Option<LinuxBinding> = None;
                    let mut grabbed_cancel = false;
                    let mut keyboard_grabbed = false;
                    let mut transcribe_down = false;

                    while !shut_c.load(Ordering::Relaxed) {
                        let (need_rebind, t_raw, c_raw, capture_target) = {
                            let mut s = st_c.lock().unwrap_or_else(|e| e.into_inner());
                            let dirty = s.dirty;
                            s.dirty = false;
                            (dirty, s.transcribe_raw.clone(), s.cancel_raw.clone(), s.capture)
                        };

                        if capture_target.is_some() && !keyboard_grabbed {
                            XGrabKeyboard(display, root, 0, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, 0);
                            XSync(display, 0);
                            keyboard_grabbed = true;
                        } else if capture_target.is_none() && keyboard_grabbed {
                            XUngrabKeyboard(display, 0);
                            XSync(display, 0);
                            keyboard_grabbed = false;
                        }

                        if need_rebind {
                            if let Some(ref old) = active_transcribe {
                                ungrab_binding(display, root, old);
                            }
                            if grabbed_cancel && let Some(ref old) = active_cancel {
                                ungrab_binding(display, root, old);
                                grabbed_cancel = false;
                            }
                            active_transcribe = parse_x11_binding(display, &t_raw);
                            active_cancel = parse_x11_binding(display, &c_raw);
                            if let Some(ref b) = active_transcribe {
                                grab_binding(display, root, b);
                            }
                            XSync(display, 0);
                            transcribe_down = false;
                        }

                        let want_cancel = armed_c.load(Ordering::SeqCst);
                        if want_cancel && !grabbed_cancel {
                            if let Some(ref b) = active_cancel {
                                grab_binding(display, root, b);
                                XSync(display, 0);
                                grabbed_cancel = true;
                            }
                        } else if !want_cancel && grabbed_cancel {
                            if let Some(ref b) = active_cancel {
                                ungrab_binding(display, root, b);
                                XSync(display, 0);
                            }
                            grabbed_cancel = false;
                        }

                        while XPending(display) > 0 {
                            let mut ev = XEvent { event_type: 0 };
                            XNextEvent(display, &mut ev);
                            if ev.event_type != KEY_PRESS && ev.event_type != KEY_RELEASE {
                                continue;
                            }
                            let key = ev.xkey;
                            let kc = key.keycode as u8;
                            let clean_mods = key.state & (SHIFT_MASK | CONTROL_MASK | MOD1_MASK | MOD4_MASK);

                            if let Some(target) = capture_target {
                                if ev.event_type == KEY_PRESS {
                                    let ks = XKeycodeToKeysym(display, kc, 0);
                                    if ks == 0xFF1B {
                                        if let Ok(mut s) = st_c.lock() {
                                            s.capture = None;
                                        }
                                        on_event(HotkeyEvent::Captured {
                                            target,
                                            shortcut: None,
                                        });
                                    } else if let Some(tok) = keysym_to_token(ks) {
                                        let mut parts = Vec::new();
                                        if (clean_mods & CONTROL_MASK) != 0 {
                                            parts.push("ctrl".to_string());
                                        }
                                        if (clean_mods & MOD1_MASK) != 0 {
                                            parts.push("alt".to_string());
                                        }
                                        if (clean_mods & SHIFT_MASK) != 0 {
                                            parts.push("shift".to_string());
                                        }
                                        if (clean_mods & MOD4_MASK) != 0 {
                                            parts.push("super".to_string());
                                        }
                                        parts.push(tok);
                                        if let Ok(mut s) = st_c.lock() {
                                            s.capture = None;
                                        }
                                        on_event(HotkeyEvent::Captured {
                                            target,
                                            shortcut: Some(parts.join("+")),
                                        });
                                    }
                                }
                                continue;
                            }

                            if ev.event_type == KEY_PRESS {
                                if grabbed_cancel
                                    && let Some(ref cb) = active_cancel
                                    && kc == cb.keycode
                                    && clean_mods == cb.mods
                                {
                                    on_event(HotkeyEvent::CancelPressed);
                                    continue;
                                }
                                if let Some(ref tb) = active_transcribe
                                    && kc == tb.keycode
                                    && clean_mods == tb.mods
                                    && !transcribe_down
                                {
                                    transcribe_down = true;
                                    on_event(HotkeyEvent::TranscribeDown);
                                }
                            } else if ev.event_type == KEY_RELEASE
                                && transcribe_down
                                && let Some(ref tb) = active_transcribe
                                && kc == tb.keycode
                            {
                                transcribe_down = false;
                                on_event(HotkeyEvent::TranscribeUp);
                            }
                        }

                        thread::sleep(Duration::from_millis(12));
                    }

                    if keyboard_grabbed {
                        XUngrabKeyboard(display, 0);
                    }
                    if let Some(ref b) = active_transcribe {
                        ungrab_binding(display, root, b);
                    }
                    if grabbed_cancel && let Some(ref b) = active_cancel {
                        ungrab_binding(display, root, b);
                    }
                    XCloseDisplay(display);
                })
                .expect("spawn hush-hotkey thread");

            Self {
                state,
                cancel_armed,
                shutdown,
                join: Some(join),
            }
        }

        pub fn update_shortcuts(&self, transcribe: &str, cancel: &str) {
            if let Ok(mut s) = self.state.lock() {
                s.transcribe_raw = transcribe.to_string();
                s.cancel_raw = cancel.to_string();
                s.dirty = true;
            }
        }

        pub fn set_cancel_armed(&self, armed: bool) {
            self.cancel_armed.store(armed, Ordering::SeqCst);
        }

        pub fn start_capture(&self, target: CaptureTarget) {
            if let Ok(mut s) = self.state.lock() {
                s.capture = Some(target);
            }
        }

        pub fn stop_capture(&self) {
            if let Ok(mut s) = self.state.lock() {
                s.capture = None;
            }
        }
    }

    impl Drop for HotkeyManager {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::SeqCst);
            if let Some(handle) = self.join.take() {
                let _ = handle.join();
            }
        }
    }

    unsafe fn grab_binding(display: *mut Display, root: Window, b: &LinuxBinding) {
        for extra in [0, LOCK_MASK, MOD2_MASK, LOCK_MASK | MOD2_MASK] {
            unsafe {
                XGrabKey(
                    display,
                    c_int::from(b.keycode),
                    b.mods | extra,
                    root,
                    0,
                    GRAB_MODE_ASYNC,
                    GRAB_MODE_ASYNC,
                );
            }
        }
    }

    unsafe fn ungrab_binding(display: *mut Display, root: Window, b: &LinuxBinding) {
        for extra in [0, LOCK_MASK, MOD2_MASK, LOCK_MASK | MOD2_MASK] {
            unsafe {
                XUngrabKey(display, c_int::from(b.keycode), b.mods | extra, root);
            }
        }
    }

    unsafe fn parse_x11_binding(display: *mut Display, raw: &str) -> Option<LinuxBinding> {
        let parts: Vec<String> = raw
            .split('+')
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.is_empty() {
            return None;
        }
        let mut mods: c_uint = 0;
        let mut key_name: Option<String> = None;
        for part in &parts {
            match part.as_str() {
                "ctrl" | "control" => mods |= CONTROL_MASK,
                "alt" | "option" => mods |= MOD1_MASK,
                "shift" => mods |= SHIFT_MASK,
                "win" | "super" | "meta" | "cmd" | "command" => mods |= MOD4_MASK,
                other => key_name = Some(token_to_x11_name(other).to_string()),
            }
        }
        let name = CString::new(key_name?).ok()?;
        let ks = unsafe { XStringToKeysym(name.as_ptr()) };
        if ks == 0 {
            return None;
        }
        let kc = unsafe { XKeysymToKeycode(display, ks) };
        if kc == 0 {
            return None;
        }
        Some(LinuxBinding { keycode: kc, mods })
    }

    fn token_to_x11_name(token: &str) -> &str {
        match token {
            "space" => "space",
            "escape" | "esc" => "Escape",
            "enter" | "return" => "Return",
            "tab" => "Tab",
            "backspace" => "BackSpace",
            "delete" | "del" => "Delete",
            "insert" | "ins" => "Insert",
            "home" => "Home",
            "end" => "End",
            "pageup" => "Page_Up",
            "pagedown" => "Page_Down",
            "up" => "Up",
            "down" => "Down",
            "left" => "Left",
            "right" => "Right",
            "pause" => "Pause",
            "capslock" => "Caps_Lock",
            "alt_right" | "ralt" => "Alt_R",
            "alt_left" | "lalt" => "Alt_L",
            "ctrl_right" | "rctrl" => "Control_R",
            "ctrl_left" | "lctrl" => "Control_L",
            "shift_right" | "rshift" => "Shift_R",
            "shift_left" | "lshift" => "Shift_L",
            "f1" => "F1",
            "f2" => "F2",
            "f3" => "F3",
            "f4" => "F4",
            "f5" => "F5",
            "f6" => "F6",
            "f7" => "F7",
            "f8" => "F8",
            "f9" => "F9",
            "f10" => "F10",
            "f11" => "F11",
            "f12" => "F12",
            "semicolon" => "semicolon",
            "equal" => "equal",
            "comma" => "comma",
            "minus" => "minus",
            "period" => "period",
            "slash" => "slash",
            "backquote" | "grave" => "grave",
            "bracketleft" => "bracketleft",
            "backslash" => "backslash",
            "bracketright" => "bracketright",
            "quote" => "apostrophe",
            other => other,
        }
    }

    fn keysym_to_token(ks: KeySym) -> Option<String> {
        let s = match ks {
            0x0020 => "space",
            0xFF1B => "escape",
            0xFF0D => "enter",
            0xFF09 => "tab",
            0xFF08 => "backspace",
            0xFFFF => "delete",
            0xFF63 => "insert",
            0xFF50 => "home",
            0xFF57 => "end",
            0xFF55 => "pageup",
            0xFF56 => "pagedown",
            0xFF52 => "up",
            0xFF54 => "down",
            0xFF51 => "left",
            0xFF53 => "right",
            0xFFBE => "f1",
            0xFFBF => "f2",
            0xFFC0 => "f3",
            0xFFC1 => "f4",
            0xFFC2 => "f5",
            0xFFC3 => "f6",
            0xFFC4 => "f7",
            0xFFC5 => "f8",
            0xFFC6 => "f9",
            0xFFC7 => "f10",
            0xFFC8 => "f11",
            0xFFC9 => "f12",
            0x0030..=0x0039 | 0x0061..=0x007A => {
                return Some((ks as u8 as char).to_string());
            }
            0x0041..=0x005A => {
                return Some((ks as u8 as char).to_ascii_lowercase().to_string());
            }
            _ => return None,
        };
        Some(s.to_string())
    }
}

pub use imp::HotkeyManager;
