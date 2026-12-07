pub const MAX_SHORTCUT_KEYS: usize = 3;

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
    CapturePreview {
        target: CaptureTarget,
        shortcut: String,
    },
    Captured {
        target: CaptureTarget,
        shortcut: Option<String>,
    },
}

#[cfg(target_os = "windows")]
pub fn is_capturing() -> bool {
    imp::is_capturing()
}

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread;

    use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
        VIRTUAL_KEY, VK_ADD, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DECIMAL, VK_DELETE, VK_DIVIDE,
        VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9,
        VK_F10, VK_F11, VK_F12, VK_F13, VK_F14, VK_F15, VK_F16, VK_F17, VK_F18, VK_F19, VK_F20,
        VK_F21, VK_F22, VK_F23, VK_F24, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU,
        VK_LSHIFT, VK_LWIN, VK_MENU, VK_MULTIPLY, VK_NEXT, VK_NUMLOCK, VK_NUMPAD0, VK_NUMPAD1,
        VK_NUMPAD2, VK_NUMPAD3, VK_NUMPAD4, VK_NUMPAD5, VK_NUMPAD6, VK_NUMPAD7, VK_NUMPAD8,
        VK_NUMPAD9, VK_OEM_102, VK_PAUSE, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU,
        VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
        PeekMessageW, PM_NOREMOVE, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN,
        WM_SYSKEYUP,
    };

    use super::{CaptureTarget, HotkeyEvent, MAX_SHORTCUT_KEYS};

    const HUSH_SYNTHETIC_EXTRA_INFO: usize = 0x4855_5348;
    const WM_APP_SUPPRESS_MENU: u32 = WM_APP + 1;
    const WM_APP_REFRESH_HOOK: u32 = WM_APP + 2;

    static CAPTURING_ACTIVE: AtomicBool = AtomicBool::new(false);
    static HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);

    pub fn is_capturing() -> bool {
        CAPTURING_ACTIVE.load(Ordering::Acquire)
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum KeySpec {
        AnyCtrl,
        AnyAlt,
        AnyShift,
        AnyWin,
        Exact(u16),
    }

    impl KeySpec {
        fn matches_vk(self, vk: u16) -> bool {
            match self {
                Self::AnyCtrl => {
                    vk == VK_LCONTROL.0 || vk == VK_RCONTROL.0 || vk == VK_CONTROL.0
                }
                Self::AnyAlt => vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0,
                Self::AnyShift => vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0 || vk == VK_SHIFT.0,
                Self::AnyWin => vk == VK_LWIN.0 || vk == VK_RWIN.0,
                Self::Exact(exact) => vk == exact,
            }
        }

        fn uses_alt_or_win(self) -> bool {
            match self {
                Self::AnyAlt | Self::AnyWin => true,
                Self::Exact(vk) => {
                    vk == VK_LMENU.0
                        || vk == VK_RMENU.0
                        || vk == VK_MENU.0
                        || vk == VK_LWIN.0
                        || vk == VK_RWIN.0
                }
                _ => false,
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct ParsedShortcut {
        keys: Vec<KeySpec>,
    }

    impl ParsedShortcut {
        fn parse(raw: &str) -> Option<Self> {
            let mut keys = Vec::new();
            for part in raw
                .split('+')
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
            {
                let spec = token_to_key_spec(&part)?;
                if !keys.contains(&spec) {
                    keys.push(spec);
                }
                if keys.len() == MAX_SHORTCUT_KEYS {
                    break;
                }
            }
            if keys.is_empty() {
                return None;
            }
            Some(Self { keys })
        }

        fn contains_vk(&self, vk: u16) -> bool {
            self.keys.iter().any(|spec| spec.matches_vk(vk))
        }

        fn uses_alt_or_win(&self) -> bool {
            self.keys.iter().any(|spec| spec.uses_alt_or_win())
        }
    }

    struct HookState {
        transcribe: Option<ParsedShortcut>,
        cancel: Option<ParsedShortcut>,
        transcribe_active: bool,
        capture: Option<CaptureTarget>,
        capture_chord: Vec<u16>,
        capture_swallowed_vks: [bool; 256],
        active_swallowed_vks: [bool; 256],
        pressed_vks: [bool; 256],
        altgr_swallowed_lctrl: bool,
        last_lctrl_down: Option<u32>,
        altgr_paired_lctrl_active: bool,
    }

    impl Default for HookState {
        fn default() -> Self {
            Self {
                transcribe: None,
                cancel: None,
                transcribe_active: false,
                capture: None,
                capture_chord: Vec::with_capacity(MAX_SHORTCUT_KEYS),
                capture_swallowed_vks: [false; 256],
                active_swallowed_vks: [false; 256],
                pressed_vks: [false; 256],
                altgr_swallowed_lctrl: false,
                last_lctrl_down: None,
                altgr_paired_lctrl_active: false,
            }
        }
    }

    struct HookAction {
        swallow: bool,
        emit_event: Option<HotkeyEvent>,
        suppress_os_menu: bool,
    }

    impl HookState {
        fn is_vk_down(&self, vk: u16) -> bool {
            self.pressed_vks
                .get(vk as usize)
                .copied()
                .unwrap_or(false)
        }

        fn set_vk_down(&mut self, vk: u16, down: bool) {
            if let Some(slot) = self.pressed_vks.get_mut(vk as usize) {
                *slot = down;
            }
        }

        fn mark_capture_swallowed(&mut self, vk: u16) {
            if let Some(slot) = self.capture_swallowed_vks.get_mut(vk as usize) {
                *slot = true;
            }
        }

        fn is_capture_swallowed(&self, vk: u16) -> bool {
            self.capture_swallowed_vks
                .get(vk as usize)
                .copied()
                .unwrap_or(false)
        }

        fn clear_capture_swallowed(&mut self, vk: u16) {
            if let Some(slot) = self.capture_swallowed_vks.get_mut(vk as usize) {
                *slot = false;
            }
        }

        fn mark_active_swallowed(&mut self, vk: u16) {
            if let Some(slot) = self.active_swallowed_vks.get_mut(vk as usize) {
                *slot = true;
            }
        }

        fn is_active_swallowed(&self, vk: u16) -> bool {
            self.active_swallowed_vks
                .get(vk as usize)
                .copied()
                .unwrap_or(false)
        }

        fn clear_active_swallowed(&mut self, vk: u16) {
            if let Some(slot) = self.active_swallowed_vks.get_mut(vk as usize) {
                *slot = false;
            }
        }

        fn clear_capture_state(&mut self) {
            self.capture = None;
            self.capture_chord.clear();
            CAPTURING_ACTIVE.store(false, Ordering::Release);
        }

        fn reconcile_stuck_keys_from_os(&mut self, incoming_vk: u16) {
            for vk in 1u16..256u16 {
                if vk == incoming_vk || !self.pressed_vks[vk as usize] {
                    continue;
                }
                if self.is_capture_swallowed(vk) || self.is_active_swallowed(vk) {
                    continue;
                }
                let down_now =
                    unsafe { (GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000) != 0 };
                if !down_now {
                    self.pressed_vks[vk as usize] = false;
                }
            }
        }

        fn satisfies(&self, spec: KeySpec) -> bool {
            match spec {
                KeySpec::AnyCtrl => {
                    self.is_vk_down(VK_LCONTROL.0)
                        || self.is_vk_down(VK_RCONTROL.0)
                        || self.is_vk_down(VK_CONTROL.0)
                }
                KeySpec::AnyAlt => {
                    self.is_vk_down(VK_LMENU.0)
                        || self.is_vk_down(VK_RMENU.0)
                        || self.is_vk_down(VK_MENU.0)
                }
                KeySpec::AnyShift => {
                    self.is_vk_down(VK_LSHIFT.0)
                        || self.is_vk_down(VK_RSHIFT.0)
                        || self.is_vk_down(VK_SHIFT.0)
                }
                KeySpec::AnyWin => self.is_vk_down(VK_LWIN.0) || self.is_vk_down(VK_RWIN.0),
                KeySpec::Exact(vk) => self.is_vk_down(vk),
            }
        }

        fn is_shortcut_satisfied(&self, sc: &ParsedShortcut) -> bool {
            sc.keys.iter().all(|spec| self.satisfies(*spec))
        }

        fn matches_exact_chord(&self, sc: &ParsedShortcut, trigger_vk: u16) -> bool {
            if !sc.contains_vk(trigger_vk) {
                return false;
            }
            if !self.is_shortcut_satisfied(sc) {
                return false;
            }
            for (idx, &down) in self.pressed_vks.iter().enumerate() {
                if down && !sc.contains_vk(idx as u16) {
                    return false;
                }
            }
            true
        }

        fn process_key(
            &mut self,
            vk: u16,
            scan_code: u32,
            time_ms: u32,
            is_down: bool,
            is_up: bool,
            cancel_armed: bool,
        ) -> HookAction {
            // Windows AltGr (Right Alt on international/Indian/EU layouts) synthesizes a fake
            // VK_LCONTROL with scanCode 0x21D (bit 0x200 set) immediately before VK_RMENU.
            // Strip it so Right Alt works reliably both solo and in chords.
            if is_altgr_synthetic_lctrl(vk, scan_code) {
                if is_down {
                    let swallow = self.capture.is_some() || self.altgr_swallowed_lctrl;
                    if swallow {
                        self.altgr_swallowed_lctrl = true;
                    }
                    return HookAction {
                        swallow,
                        emit_event: None,
                        suppress_os_menu: false,
                    };
                }
                if is_up {
                    let swallow = self.altgr_swallowed_lctrl;
                    self.altgr_swallowed_lctrl = false;
                    return HookAction {
                        swallow,
                        emit_event: None,
                        suppress_os_menu: false,
                    };
                }
            }

            let norm_vk = normalize_capture_vk(vk);

            // Secondary AltGr safety net for keyboard drivers that omit bit 0x200 on scanCode
            // but emit VK_LCONTROL + VK_RMENU with identical timestamps (<= 5ms apart).
            if is_down && norm_vk == VK_LCONTROL.0 && !self.is_vk_down(VK_LCONTROL.0) {
                self.last_lctrl_down = Some(time_ms);
            } else if is_down
                && norm_vk == VK_RMENU.0
                && let Some(lctrl_time) = self.last_lctrl_down
                && time_ms.wrapping_sub(lctrl_time) <= 5
                && self.is_vk_down(VK_LCONTROL.0)
            {
                self.set_vk_down(VK_LCONTROL.0, false);
                self.capture_chord.retain(|&k| k != VK_LCONTROL.0);
                self.altgr_paired_lctrl_active = true;
                self.last_lctrl_down = None;
            } else if is_up && norm_vk == VK_LCONTROL.0 {
                self.last_lctrl_down = None;
                if self.altgr_paired_lctrl_active {
                    self.altgr_paired_lctrl_active = false;
                    let swallow = self.is_capture_swallowed(vk);
                    if swallow {
                        self.clear_capture_swallowed(vk);
                    }
                    self.set_vk_down(vk, false);
                    return HookAction {
                        swallow,
                        emit_event: None,
                        suppress_os_menu: false,
                    };
                }
            }

            let mut swallow = false;
            let mut emit_event: Option<HotkeyEvent> = None;
            let mut suppress_os_menu = false;

            if is_down {
                if let Some(target) = self.capture {
                    // Swallow every keydown while capturing so Alt+Space, Win+Space, Win+J,
                    // Right Alt, etc. never trigger Windows menus or leak to the app.
                    swallow = true;
                    self.mark_capture_swallowed(vk);
                    self.set_vk_down(norm_vk, true);

                    if norm_vk == VK_ESCAPE.0 && self.capture_chord.is_empty() {
                        self.clear_capture_state();
                        emit_event = Some(HotkeyEvent::Captured {
                            target,
                            shortcut: None,
                        });
                    } else if is_bindable_vk(norm_vk) {
                        if !self.capture_chord.contains(&norm_vk)
                            && self.capture_chord.len() < MAX_SHORTCUT_KEYS
                        {
                            self.capture_chord.push(norm_vk);
                            if self.capture_chord.len() >= MAX_SHORTCUT_KEYS {
                                let formatted = format_chord(&self.capture_chord);
                                self.clear_capture_state();
                                emit_event = Some(HotkeyEvent::Captured {
                                    target,
                                    shortcut: formatted,
                                });
                            } else if let Some(preview) = format_chord(&self.capture_chord) {
                                emit_event = Some(HotkeyEvent::CapturePreview {
                                    target,
                                    shortcut: preview,
                                });
                            }
                        }
                    }
                } else if self.is_capture_swallowed(vk) {
                    // Auto-repeat of a key swallowed during capture: keep swallowing until release.
                    swallow = true;
                } else if self.is_active_swallowed(vk) {
                    // Auto-repeat of a key that triggered the active shortcut: keep swallowing.
                    swallow = true;
                } else {
                    self.set_vk_down(norm_vk, true);

                    if cancel_armed
                        && let Some(cancel) = self.cancel.clone()
                        && self.matches_exact_chord(&cancel, norm_vk)
                    {
                        emit_event = Some(HotkeyEvent::CancelPressed);
                        if !is_modifier_vk(norm_vk) {
                            swallow = true;
                            self.mark_active_swallowed(vk);
                        }
                        if cancel.uses_alt_or_win() {
                            suppress_os_menu = true;
                        }
                    }

                    if emit_event.is_none()
                        && let Some(sc) = self.transcribe.clone()
                        && self.matches_exact_chord(&sc, norm_vk)
                    {
                        if !self.transcribe_active {
                            self.transcribe_active = true;
                            emit_event = Some(HotkeyEvent::TranscribeDown);
                        }
                        if !is_modifier_vk(norm_vk) {
                            swallow = true;
                            self.mark_active_swallowed(vk);
                        }
                        if sc.uses_alt_or_win() {
                            suppress_os_menu = true;
                        }
                    }
                }
            } else if is_up {
                let was_capture_swallowed = self.is_capture_swallowed(vk);
                if was_capture_swallowed {
                    self.clear_capture_swallowed(vk);
                    swallow = true;
                }

                self.set_vk_down(norm_vk, false);

                if let Some(target) = self.capture {
                    // Commit the chord on the first release of a recorded key (for 1- or 2-key
                    // shortcuts; 3-key shortcuts already committed on the 3rd keydown).
                    if !self.capture_chord.is_empty() && self.capture_chord.contains(&norm_vk) {
                        let formatted = format_chord(&self.capture_chord);
                        self.clear_capture_state();
                        emit_event = Some(HotkeyEvent::Captured {
                            target,
                            shortcut: formatted,
                        });
                    }
                } else if !was_capture_swallowed {
                    if self.is_active_swallowed(vk) {
                        self.clear_active_swallowed(vk);
                        swallow = true;
                    }
                    if self.transcribe_active
                        && let Some(sc) = self.transcribe.clone()
                        && !self.is_shortcut_satisfied(&sc)
                    {
                        self.transcribe_active = false;
                        emit_event = Some(HotkeyEvent::TranscribeUp);
                    }
                }
            }

            HookAction {
                swallow,
                emit_event,
                suppress_os_menu,
            }
        }
    }

    struct SharedHookCtx {
        state: Mutex<HookState>,
        cancel_armed: Arc<AtomicBool>,
        hook_thread_id: Arc<AtomicU32>,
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
            let thread_id = Arc::new(AtomicU32::new(0));
            let _ = HOOK_CTX.set(SharedHookCtx {
                state: Mutex::new(HookState {
                    transcribe: ParsedShortcut::parse(transcribe_shortcut),
                    cancel: ParsedShortcut::parse(cancel_shortcut),
                    ..HookState::default()
                }),
                cancel_armed: Arc::clone(&cancel_armed),
                hook_thread_id: Arc::clone(&thread_id),
                emit: Box::new(on_event),
            });

            let tid_clone = Arc::clone(&thread_id);
            let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<bool>(1);

            let join = thread::Builder::new()
                .name("hush-hotkey".to_string())
                .spawn(move || unsafe {
                    tid_clone.store(GetCurrentThreadId(), Ordering::SeqCst);
                    // Create the message queue before announcing readiness so capture/quit
                    // messages cannot race the first GetMessageW call.
                    let mut msg = MSG::default();
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    let hook = install_keyboard_hook();
                    let Ok(hhook) = hook else {
                        tracing::error!("Failed to install global keyboard hook: {hook:?}");
                        HOOK_ACTIVE.store(false, Ordering::Release);
                        let _ = ready_tx.send(false);
                        return;
                    };
                    HOOK_ACTIVE.store(true, Ordering::Release);
                    let _ = ready_tx.send(true);
                    tracing::info!("Global keyboard hook installed");

                    let mut hhook = Some(hhook);
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        if msg.message == WM_APP_REFRESH_HOOK {
                            // Windows silently removes WH_KEYBOARD_LL hooks that time out.
                            // Renew on the owning thread before the user records a new chord.
                            HOOK_ACTIVE.store(false, Ordering::Release);
                            if let Some(old_hook) = hhook.take() {
                                let _ = UnhookWindowsHookEx(old_hook);
                            }
                            match install_keyboard_hook() {
                                Ok(hook) => {
                                    hhook = Some(hook);
                                    HOOK_ACTIVE.store(true, Ordering::Release);
                                }
                                Err(err) => {
                                    tracing::error!("Failed to renew global keyboard hook: {err}");
                                }
                            }
                            continue;
                        }
                        if msg.message == WM_APP_SUPPRESS_MENU {
                            send_unassigned_vk_tap();
                            continue;
                        }
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    HOOK_ACTIVE.store(false, Ordering::Release);
                    if let Some(hhook) = hhook {
                        let _ = UnhookWindowsHookEx(hhook);
                    }
                })
                .expect("spawn hush-hotkey thread");

            let _ = ready_rx.recv_timeout(std::time::Duration::from_millis(500));

            Self {
                thread_id,
                cancel_armed,
                join: Some(join),
            }
        }

        pub fn is_hook_active(&self) -> bool {
            HOOK_ACTIVE.load(Ordering::Acquire)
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
                st.capture_chord.clear();
                st.capture_swallowed_vks = [false; 256];
                st.active_swallowed_vks = [false; 256];
                st.pressed_vks = [false; 256];
                st.transcribe_active = false;
                st.altgr_swallowed_lctrl = false;
                st.altgr_paired_lctrl_active = false;
                st.last_lctrl_down = None;
                CAPTURING_ACTIVE.store(true, Ordering::Release);
            }
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 {
                unsafe {
                    if let Err(err) = PostThreadMessageW(tid, WM_APP_REFRESH_HOOK, WPARAM(0), LPARAM(0)) {
                        tracing::warn!("Failed to request keyboard hook renewal: {err}");
                    }
                }
            }
        }

        pub fn stop_capture(&self) {
            if let Some(ctx) = HOOK_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.clear_capture_state();
            }
        }
    }

    impl Drop for HotkeyManager {
        fn drop(&mut self) {
            CAPTURING_ACTIVE.store(false, Ordering::Release);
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

    unsafe fn install_keyboard_hook() -> windows::core::Result<HHOOK> {
        let hmod = unsafe { GetModuleHandleW(None) }.ok().map(HINSTANCE::from);
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), hmod, 0) }
            .or_else(|_| unsafe {
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0)
            })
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
        let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
        if is_injected && kb.dwExtraInfo == HUSH_SYNTHETIC_EXTRA_INFO {
            return unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) };
        }

        let msg = wparam.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let vk = kb.vkCode as u16;
        let scan_code = kb.scanCode;
        let time_ms = kb.time;

        let Some(ctx) = HOOK_CTX.get() else {
            return unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) };
        };

        let action = if let Ok(mut st) = ctx.state.lock() {
            if is_injected && st.capture.is_none() && !st.is_capture_swallowed(vk) {
                return unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) };
            }
            if is_down && st.capture.is_none() && !is_altgr_synthetic_lctrl(vk, scan_code) {
                st.reconcile_stuck_keys_from_os(normalize_capture_vk(vk));
            }
            st.process_key(
                vk,
                scan_code,
                time_ms,
                is_down,
                is_up,
                ctx.cancel_armed.load(Ordering::SeqCst),
            )
        } else {
            return unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) };
        };

        if action.suppress_os_menu {
            let tid = ctx.hook_thread_id.load(Ordering::Relaxed);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_APP_SUPPRESS_MENU, WPARAM(0), LPARAM(0));
                }
            }
        }

        if let Some(ev) = action.emit_event {
            (ctx.emit)(ev);
        }

        if action.swallow {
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
                        dwExtraInfo: HUSH_SYNTHETIC_EXTRA_INFO,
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
                        dwExtraInfo: HUSH_SYNTHETIC_EXTRA_INFO,
                    },
                },
            },
        ];
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    fn is_altgr_synthetic_lctrl(vk: u16, scan_code: u32) -> bool {
        vk == VK_LCONTROL.0 && (scan_code == 0x21D || (scan_code & 0x200) != 0)
    }

    fn normalize_capture_vk(vk: u16) -> u16 {
        match vk {
            v if v == VK_CONTROL.0 => VK_LCONTROL.0,
            v if v == VK_MENU.0 => VK_LMENU.0,
            v if v == VK_SHIFT.0 => VK_LSHIFT.0,
            other => other,
        }
    }

    fn is_bindable_vk(vk: u16) -> bool {
        // Exclude null, mouse buttons (0x01..=0x06), synthetic 0xE8, and sentinel 0xFF.
        vk >= 0x08 && vk != 0xE8 && vk < 0xFF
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

    fn modifier_sort_rank(vk: u16) -> u8 {
        match vk {
            v if v == VK_LCONTROL.0 || v == VK_RCONTROL.0 || v == VK_CONTROL.0 => 0,
            v if v == VK_LMENU.0 || v == VK_RMENU.0 || v == VK_MENU.0 => 1,
            v if v == VK_LSHIFT.0 || v == VK_RSHIFT.0 || v == VK_SHIFT.0 => 2,
            v if v == VK_LWIN.0 || v == VK_RWIN.0 => 3,
            _ => 4,
        }
    }

    fn format_chord(chord: &[u16]) -> Option<String> {
        if chord.is_empty() {
            return None;
        }
        let mut ordered: Vec<u16> = chord.iter().copied().take(MAX_SHORTCUT_KEYS).collect();
        ordered.sort_by_key(|&vk| modifier_sort_rank(vk));

        if ordered.len() == 1 {
            let vk = ordered[0];
            if let Some(solo) = solo_mod_vk_to_name(vk) {
                return Some(solo.to_string());
            }
            return vk_to_token(vk);
        }

        let has_both_ctrl =
            ordered.contains(&VK_LCONTROL.0) && ordered.contains(&VK_RCONTROL.0);
        let has_both_alt = ordered.contains(&VK_LMENU.0) && ordered.contains(&VK_RMENU.0);
        let has_both_shift = ordered.contains(&VK_LSHIFT.0) && ordered.contains(&VK_RSHIFT.0);
        let has_both_win = ordered.contains(&VK_LWIN.0) && ordered.contains(&VK_RWIN.0);

        let mut parts = Vec::with_capacity(ordered.len());
        for vk in ordered {
            let token = match vk {
                v if v == VK_LCONTROL.0 => {
                    if has_both_ctrl {
                        "ctrl_left".to_string()
                    } else {
                        "ctrl".to_string()
                    }
                }
                v if v == VK_RCONTROL.0 => {
                    if has_both_ctrl {
                        "ctrl_right".to_string()
                    } else {
                        "ctrl".to_string()
                    }
                }
                v if v == VK_CONTROL.0 => "ctrl".to_string(),
                v if v == VK_LMENU.0 => {
                    if has_both_alt {
                        "alt_left".to_string()
                    } else {
                        "alt".to_string()
                    }
                }
                v if v == VK_RMENU.0 => {
                    if has_both_alt {
                        "alt_right".to_string()
                    } else {
                        "alt".to_string()
                    }
                }
                v if v == VK_MENU.0 => "alt".to_string(),
                v if v == VK_LSHIFT.0 => {
                    if has_both_shift {
                        "shift_left".to_string()
                    } else {
                        "shift".to_string()
                    }
                }
                v if v == VK_RSHIFT.0 => {
                    if has_both_shift {
                        "shift_right".to_string()
                    } else {
                        "shift".to_string()
                    }
                }
                v if v == VK_SHIFT.0 => "shift".to_string(),
                v if v == VK_LWIN.0 => {
                    if has_both_win {
                        "win_left".to_string()
                    } else {
                        "win".to_string()
                    }
                }
                v if v == VK_RWIN.0 => {
                    if has_both_win {
                        "win_right".to_string()
                    } else {
                        "win".to_string()
                    }
                }
                other => vk_to_token(other)?,
            };
            if !parts.contains(&token) {
                parts.push(token);
            }
        }

        if parts.is_empty() {
            None
        } else {
            Some(parts.join("+"))
        }
    }

    fn token_to_key_spec(token: &str) -> Option<KeySpec> {
        match token {
            "ctrl" | "control" => Some(KeySpec::AnyCtrl),
            "alt" | "option" => Some(KeySpec::AnyAlt),
            "shift" => Some(KeySpec::AnyShift),
            "win" | "super" | "meta" | "cmd" | "command" => Some(KeySpec::AnyWin),
            "alt_right" | "ralt" | "option_right" => Some(KeySpec::Exact(VK_RMENU.0)),
            "alt_left" | "lalt" | "option_left" => Some(KeySpec::Exact(VK_LMENU.0)),
            "ctrl_right" | "rctrl" => Some(KeySpec::Exact(VK_RCONTROL.0)),
            "ctrl_left" | "lctrl" => Some(KeySpec::Exact(VK_LCONTROL.0)),
            "shift_right" | "rshift" => Some(KeySpec::Exact(VK_RSHIFT.0)),
            "shift_left" | "lshift" => Some(KeySpec::Exact(VK_LSHIFT.0)),
            "win_right" | "rwin" | "cmd_right" | "rcmd" => Some(KeySpec::Exact(VK_RWIN.0)),
            "win_left" | "lwin" | "cmd_left" | "lcmd" => Some(KeySpec::Exact(VK_LWIN.0)),
            other => token_to_vk(other).map(KeySpec::Exact),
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
            v if v == VK_RWIN.0 => Some("win_right"),
            v if v == VK_LWIN.0 => Some("win_left"),
            _ => None,
        }
    }

    fn token_to_vk(token: &str) -> Option<u16> {
        if let Some(hex) = token.strip_prefix("vk_0x").or_else(|| token.strip_prefix("vk_")) {
            if let Ok(vk) = u16::from_str_radix(hex, 16)
                && is_bindable_vk(vk)
            {
                return Some(vk);
            }
            return None;
        }
        match token {
            "space" => Some(VK_SPACE.0),
            "escape" | "esc" => Some(VK_ESCAPE.0),
            "enter" | "return" => Some(VK_RETURN.0),
            "tab" => Some(VK_TAB.0),
            "backspace" => Some(VK_BACK.0),
            "clear" => Some(0x0C),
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
            "printscreen" => Some(VK_SNAPSHOT.0),
            "scrolllock" => Some(VK_SCROLL.0),
            "numlock" => Some(VK_NUMLOCK.0),
            "capslock" => Some(VK_CAPITAL.0),
            "menu" | "apps" | "contextmenu" => Some(0x5D),
            "sleep" => Some(0x5F),
            "help" => Some(0x2F),
            "select" => Some(0x29),
            "print" => Some(0x2A),
            "execute" => Some(0x2B),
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
            "f13" => Some(VK_F13.0),
            "f14" => Some(VK_F14.0),
            "f15" => Some(VK_F15.0),
            "f16" => Some(VK_F16.0),
            "f17" => Some(VK_F17.0),
            "f18" => Some(VK_F18.0),
            "f19" => Some(VK_F19.0),
            "f20" => Some(VK_F20.0),
            "f21" => Some(VK_F21.0),
            "f22" => Some(VK_F22.0),
            "f23" => Some(VK_F23.0),
            "f24" => Some(VK_F24.0),
            "numpad0" => Some(VK_NUMPAD0.0),
            "numpad1" => Some(VK_NUMPAD1.0),
            "numpad2" => Some(VK_NUMPAD2.0),
            "numpad3" => Some(VK_NUMPAD3.0),
            "numpad4" => Some(VK_NUMPAD4.0),
            "numpad5" => Some(VK_NUMPAD5.0),
            "numpad6" => Some(VK_NUMPAD6.0),
            "numpad7" => Some(VK_NUMPAD7.0),
            "numpad8" => Some(VK_NUMPAD8.0),
            "numpad9" => Some(VK_NUMPAD9.0),
            "numpad_multiply" => Some(VK_MULTIPLY.0),
            "numpad_add" => Some(VK_ADD.0),
            "numpad_separator" => Some(0x6C),
            "numpad_subtract" => Some(VK_SUBTRACT.0),
            "numpad_decimal" => Some(VK_DECIMAL.0),
            "numpad_divide" => Some(VK_DIVIDE.0),
            "browser_back" => Some(0xA6),
            "browser_forward" => Some(0xA7),
            "browser_refresh" => Some(0xA8),
            "browser_stop" => Some(0xA9),
            "browser_search" => Some(0xAA),
            "browser_favorites" => Some(0xAB),
            "browser_home" => Some(0xAC),
            "vol_mute" => Some(0xAD),
            "vol_down" => Some(0xAE),
            "vol_up" => Some(0xAF),
            "media_next" => Some(0xB0),
            "media_prev" => Some(0xB1),
            "media_stop" => Some(0xB2),
            "media_play" => Some(0xB3),
            "launch_mail" => Some(0xB4),
            "launch_media" => Some(0xB5),
            "launch_app1" => Some(0xB6),
            "launch_app2" => Some(0xB7),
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
            "oem_8" => Some(0xDF),
            "intlbackslash" => Some(VK_OEM_102.0),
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
            0x0C => "clear",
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
            v if v == VK_SNAPSHOT.0 => "printscreen",
            v if v == VK_SCROLL.0 => "scrolllock",
            v if v == VK_NUMLOCK.0 => "numlock",
            v if v == VK_CAPITAL.0 => "capslock",
            0x5D => "menu",
            0x5F => "sleep",
            0x2F => "help",
            0x29 => "select",
            0x2A => "print",
            0x2B => "execute",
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
            v if v == VK_F13.0 => "f13",
            v if v == VK_F14.0 => "f14",
            v if v == VK_F15.0 => "f15",
            v if v == VK_F16.0 => "f16",
            v if v == VK_F17.0 => "f17",
            v if v == VK_F18.0 => "f18",
            v if v == VK_F19.0 => "f19",
            v if v == VK_F20.0 => "f20",
            v if v == VK_F21.0 => "f21",
            v if v == VK_F22.0 => "f22",
            v if v == VK_F23.0 => "f23",
            v if v == VK_F24.0 => "f24",
            v if v == VK_NUMPAD0.0 => "numpad0",
            v if v == VK_NUMPAD1.0 => "numpad1",
            v if v == VK_NUMPAD2.0 => "numpad2",
            v if v == VK_NUMPAD3.0 => "numpad3",
            v if v == VK_NUMPAD4.0 => "numpad4",
            v if v == VK_NUMPAD5.0 => "numpad5",
            v if v == VK_NUMPAD6.0 => "numpad6",
            v if v == VK_NUMPAD7.0 => "numpad7",
            v if v == VK_NUMPAD8.0 => "numpad8",
            v if v == VK_NUMPAD9.0 => "numpad9",
            v if v == VK_MULTIPLY.0 => "numpad_multiply",
            v if v == VK_ADD.0 => "numpad_add",
            0x6C => "numpad_separator",
            v if v == VK_SUBTRACT.0 => "numpad_subtract",
            v if v == VK_DECIMAL.0 => "numpad_decimal",
            v if v == VK_DIVIDE.0 => "numpad_divide",
            0xA6 => "browser_back",
            0xA7 => "browser_forward",
            0xA8 => "browser_refresh",
            0xA9 => "browser_stop",
            0xAA => "browser_search",
            0xAB => "browser_favorites",
            0xAC => "browser_home",
            0xAD => "vol_mute",
            0xAE => "vol_down",
            0xAF => "vol_up",
            0xB0 => "media_next",
            0xB1 => "media_prev",
            0xB2 => "media_stop",
            0xB3 => "media_play",
            0xB4 => "launch_mail",
            0xB5 => "launch_media",
            0xB6 => "launch_app1",
            0xB7 => "launch_app2",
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
            0xDF => "oem_8",
            v if v == VK_OEM_102.0 => "intlbackslash",
            0x30..=0x39 | 0x41..=0x5A => {
                return Some((vk as u8 as char).to_ascii_lowercase().to_string());
            }
            other if is_bindable_vk(other) => {
                return Some(format!("vk_0x{other:02x}"));
            }
            _ => return None,
        };
        Some(s.to_string())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn down(st: &mut HookState, vk: u16) -> HookAction {
            st.process_key(vk, 0, 100, true, false, false)
        }

        fn up(st: &mut HookState, vk: u16) -> HookAction {
            st.process_key(vk, 0, 120, false, true, false)
        }

        #[test]
        fn capture_alt_space_swallows_all_and_commits_on_release() {
            let mut st = HookState::default();
            st.capture = Some(CaptureTarget::Transcribe);

            let alt_down = down(&mut st, VK_LMENU.0);
            assert!(alt_down.swallow);
            assert!(matches!(
                alt_down.emit_event,
                Some(HotkeyEvent::CapturePreview { ref shortcut, .. }) if shortcut == "alt_left"
            ));

            let space_down = down(&mut st, VK_SPACE.0);
            assert!(space_down.swallow);
            assert!(matches!(
                space_down.emit_event,
                Some(HotkeyEvent::CapturePreview { ref shortcut, .. }) if shortcut == "alt+space"
            ));

            let space_up = up(&mut st, VK_SPACE.0);
            assert!(space_up.swallow);
            assert!(matches!(
                space_up.emit_event,
                Some(HotkeyEvent::Captured {
                    target: CaptureTarget::Transcribe,
                    shortcut: Some(ref sc),
                }) if sc == "alt+space"
            ));

            let alt_up = up(&mut st, VK_LMENU.0);
            assert!(alt_up.swallow);
            assert!(!st.is_vk_down(VK_LMENU.0));
        }

        #[test]
        fn capture_win_space_and_win_j_bind_cleanly() {
            for (vk, expected) in [(VK_SPACE.0, "win+space"), (b'J' as u16, "win+j")] {
                let mut st = HookState::default();
                st.capture = Some(CaptureTarget::Transcribe);

                let win_down = down(&mut st, VK_LWIN.0);
                assert!(win_down.swallow);

                let key_down = down(&mut st, vk);
                assert!(key_down.swallow);
                assert!(matches!(
                    key_down.emit_event,
                    Some(HotkeyEvent::CapturePreview { ref shortcut, .. }) if shortcut == expected
                ));

                let key_up = up(&mut st, vk);
                assert!(key_up.swallow);
                assert!(matches!(
                    key_up.emit_event,
                    Some(HotkeyEvent::Captured {
                        shortcut: Some(ref sc),
                        ..
                    }) if sc == expected
                ));

                let win_up = up(&mut st, VK_LWIN.0);
                assert!(win_up.swallow);
                assert!(!st.is_vk_down(VK_LWIN.0));
            }
        }

        #[test]
        fn capture_right_alt_with_altgr_scancode_0x21d() {
            let mut st = HookState::default();
            st.capture = Some(CaptureTarget::Transcribe);

            // Synthetic AltGr LCtrl down (scanCode 0x21D)
            let fake_ctrl_down = st.process_key(VK_LCONTROL.0, 0x21D, 100, true, false, false);
            assert!(fake_ctrl_down.swallow);
            assert!(fake_ctrl_down.emit_event.is_none());

            let ralt_down = st.process_key(VK_RMENU.0, 0x38, 100, true, false, false);
            assert!(ralt_down.swallow);
            assert!(matches!(
                ralt_down.emit_event,
                Some(HotkeyEvent::CapturePreview { ref shortcut, .. }) if shortcut == "alt_right"
            ));

            // Synthetic AltGr LCtrl up before RMENU up
            let fake_ctrl_up = st.process_key(VK_LCONTROL.0, 0x21D, 150, false, true, false);
            assert!(fake_ctrl_up.swallow);
            assert!(fake_ctrl_up.emit_event.is_none());

            let ralt_up = st.process_key(VK_RMENU.0, 0x38, 150, false, true, false);
            assert!(ralt_up.swallow);
            assert!(matches!(
                ralt_up.emit_event,
                Some(HotkeyEvent::Captured {
                    shortcut: Some(ref sc),
                    ..
                }) if sc == "alt_right"
            ));
        }

        #[test]
        fn capture_right_alt_with_timestamp_paired_altgr_fallback() {
            let mut st = HookState::default();
            st.capture = Some(CaptureTarget::Transcribe);

            let _ = st.process_key(VK_LCONTROL.0, 0x1D, 500, true, false, false);
            let ralt_down = st.process_key(VK_RMENU.0, 0x38, 500, true, false, false);
            assert!(ralt_down.swallow);
            assert!(matches!(
                ralt_down.emit_event,
                Some(HotkeyEvent::CapturePreview { ref shortcut, .. }) if shortcut == "alt_right"
            ));

            let lctrl_up = st.process_key(VK_LCONTROL.0, 0x1D, 600, false, true, false);
            assert!(lctrl_up.swallow);
            assert!(lctrl_up.emit_event.is_none());

            let ralt_up = st.process_key(VK_RMENU.0, 0x38, 600, false, true, false);
            assert!(ralt_up.swallow);
            assert!(matches!(
                ralt_up.emit_event,
                Some(HotkeyEvent::Captured {
                    shortcut: Some(ref sc),
                    ..
                }) if sc == "alt_right"
            ));
        }

        #[test]
        fn capture_three_key_chord_commits_immediately_on_third_key() {
            let mut st = HookState::default();
            st.capture = Some(CaptureTarget::Transcribe);

            let _ = down(&mut st, VK_LCONTROL.0);
            let _ = down(&mut st, VK_LSHIFT.0);
            let six_down = down(&mut st, b'6' as u16);
            assert!(six_down.swallow);
            assert!(matches!(
                six_down.emit_event,
                Some(HotkeyEvent::Captured {
                    shortcut: Some(ref sc),
                    ..
                }) if sc == "ctrl+shift+6"
            ));
            assert!(st.capture.is_none());

            // Key-ups remain swallowed.
            assert!(up(&mut st, b'6' as u16).swallow);
            assert!(up(&mut st, VK_LSHIFT.0).swallow);
            assert!(up(&mut st, VK_LCONTROL.0).swallow);
        }

        #[test]
        fn capture_arbitrary_non_modifier_and_modifier_only_chords() {
            // Two non-modifiers: j+k
            let mut st = HookState::default();
            st.capture = Some(CaptureTarget::Transcribe);
            let _ = down(&mut st, b'J' as u16);
            let _ = down(&mut st, b'K' as u16);
            let res = up(&mut st, b'K' as u16);
            assert!(matches!(
                res.emit_event,
                Some(HotkeyEvent::Captured { shortcut: Some(ref sc), .. }) if sc == "j+k"
            ));

            // Two modifiers: ctrl+win
            let mut st2 = HookState::default();
            st2.capture = Some(CaptureTarget::Transcribe);
            let _ = down(&mut st2, VK_LCONTROL.0);
            let _ = down(&mut st2, VK_LWIN.0);
            let res2 = up(&mut st2, VK_LWIN.0);
            assert!(matches!(
                res2.emit_event,
                Some(HotkeyEvent::Captured { shortcut: Some(ref sc), .. }) if sc == "ctrl+win"
            ));

            // Three non-modifiers: a+s+d
            let mut st3 = HookState::default();
            st3.capture = Some(CaptureTarget::Transcribe);
            let _ = down(&mut st3, b'A' as u16);
            let _ = down(&mut st3, b'S' as u16);
            let res3 = down(&mut st3, b'D' as u16);
            assert!(matches!(
                res3.emit_event,
                Some(HotkeyEvent::Captured { shortcut: Some(ref sc), .. }) if sc == "a+s+d"
            ));
        }

        #[test]
        fn runtime_matching_for_win_j_alt_space_ctrl_shift_6_and_j_k() {
            // win+j suppresses Start menu and swallows J
            let mut st = HookState::default();
            st.transcribe = ParsedShortcut::parse("win+j");
            let w = down(&mut st, VK_LWIN.0);
            assert!(!w.swallow);
            let j = down(&mut st, b'J' as u16);
            assert!(j.swallow);
            assert!(j.suppress_os_menu);
            assert!(matches!(j.emit_event, Some(HotkeyEvent::TranscribeDown)));
            let j_up = up(&mut st, b'J' as u16);
            assert!(j_up.swallow);
            assert!(matches!(j_up.emit_event, Some(HotkeyEvent::TranscribeUp)));
            let _ = up(&mut st, VK_LWIN.0);

            // ctrl+shift+6 triggers only when exact chord is held
            st.transcribe = ParsedShortcut::parse("ctrl+shift+6");
            let _ = down(&mut st, VK_LCONTROL.0);
            let _ = down(&mut st, VK_LSHIFT.0);
            let _ = down(&mut st, VK_LMENU.0);
            let extra = down(&mut st, b'6' as u16);
            assert!(extra.emit_event.is_none());
            let _ = up(&mut st, b'6' as u16);
            let _ = up(&mut st, VK_LMENU.0);
            let ok = down(&mut st, b'6' as u16);
            assert!(ok.swallow);
            assert!(matches!(ok.emit_event, Some(HotkeyEvent::TranscribeDown)));
            let rel = up(&mut st, VK_LSHIFT.0);
            assert!(matches!(rel.emit_event, Some(HotkeyEvent::TranscribeUp)));
            let six_up = up(&mut st, b'6' as u16);
            assert!(six_up.swallow);
            let _ = up(&mut st, VK_LCONTROL.0);

            // j+k works as arbitrary two-key shortcut
            st.transcribe = ParsedShortcut::parse("j+k");
            let j_down = down(&mut st, b'J' as u16);
            assert!(!j_down.swallow);
            let k_down = down(&mut st, b'K' as u16);
            assert!(k_down.swallow);
            assert!(matches!(k_down.emit_event, Some(HotkeyEvent::TranscribeDown)));
            let k_up = up(&mut st, b'K' as u16);
            assert!(k_up.swallow);
            assert!(matches!(k_up.emit_event, Some(HotkeyEvent::TranscribeUp)));
            let _ = up(&mut st, b'J' as u16);
        }

        #[test]
        fn solo_escape_cancels_but_ctrl_escape_binds() {
            let mut st = HookState::default();
            st.capture = Some(CaptureTarget::Transcribe);
            let esc = down(&mut st, VK_ESCAPE.0);
            assert!(esc.swallow);
            assert!(matches!(
                esc.emit_event,
                Some(HotkeyEvent::Captured { shortcut: None, .. })
            ));
            let _ = up(&mut st, VK_ESCAPE.0);

            st.capture = Some(CaptureTarget::Transcribe);
            let _ = down(&mut st, VK_LCONTROL.0);
            let ctrl_esc = down(&mut st, VK_ESCAPE.0);
            assert!(ctrl_esc.swallow);
            let rel = up(&mut st, VK_ESCAPE.0);
            assert!(matches!(
                rel.emit_event,
                Some(HotkeyEvent::Captured { shortcut: Some(ref sc), .. }) if sc == "ctrl+escape"
            ));
        }

        #[test]
        fn right_alt_solo_runtime_works_with_altgr_and_ignores_left_alt() {
            let mut st = HookState::default();
            st.transcribe = ParsedShortcut::parse("alt_right");

            // Left Alt must NOT trigger alt_right
            let lalt = down(&mut st, VK_LMENU.0);
            assert!(lalt.emit_event.is_none());
            let _ = up(&mut st, VK_LMENU.0);

            // Right Alt with AltGr fake LCtrl MUST trigger alt_right and suppress Alt menu
            let _ = st.process_key(VK_LCONTROL.0, 0x21D, 100, true, false, false);
            let ralt = st.process_key(VK_RMENU.0, 0x38, 100, true, false, false);
            assert!(ralt.suppress_os_menu);
            assert!(matches!(ralt.emit_event, Some(HotkeyEvent::TranscribeDown)));

            let _ = st.process_key(VK_LCONTROL.0, 0x21D, 140, false, true, false);
            let ralt_up = st.process_key(VK_RMENU.0, 0x38, 140, false, true, false);
            assert!(matches!(ralt_up.emit_event, Some(HotkeyEvent::TranscribeUp)));
        }

        #[test]
        fn exotic_and_media_keys_roundtrip() {
            for vk in [0x5D_u16, 0xAF, 0xB3, 0xDF, 0xE3] {
                let tok = vk_to_token(vk).expect("vk_to_token");
                let parsed = ParsedShortcut::parse(&tok).expect("parse");
                assert_eq!(parsed.keys, vec![KeySpec::Exact(vk)]);
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread;

    use super::{CaptureTarget, HotkeyEvent, MAX_SHORTCUT_KEYS};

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

    static TAP_ACTIVE: AtomicBool = AtomicBool::new(false);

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

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum KeySpec {
        AnyCtrl,
        AnyAlt,
        AnyShift,
        AnyCmd,
        Exact(u16),
    }

    impl KeySpec {
        fn matches_kc(self, kc: u16) -> bool {
            match self {
                Self::AnyCtrl => kc == 0x3B || kc == 0x3E,
                Self::AnyAlt => kc == 0x3A || kc == 0x3D,
                Self::AnyShift => kc == 0x38 || kc == 0x3C,
                Self::AnyCmd => kc == 0x37 || kc == 0x36,
                Self::Exact(exact) => kc == exact,
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct ParsedShortcut {
        keys: Vec<KeySpec>,
    }

    impl ParsedShortcut {
        fn parse(raw: &str) -> Option<Self> {
            let mut keys = Vec::new();
            for part in raw
                .split('+')
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
            {
                let spec = token_to_key_spec(&part)?;
                if !keys.contains(&spec) {
                    keys.push(spec);
                }
                if keys.len() == MAX_SHORTCUT_KEYS {
                    break;
                }
            }
            if keys.is_empty() {
                None
            } else {
                Some(Self { keys })
            }
        }

        fn contains_kc(&self, kc: u16) -> bool {
            self.keys.iter().any(|spec| spec.matches_kc(kc))
        }
    }

    struct TapState {
        transcribe: Option<ParsedShortcut>,
        cancel: Option<ParsedShortcut>,
        transcribe_active: bool,
        capture: Option<CaptureTarget>,
        capture_chord: Vec<u16>,
        capture_swallowed_kcs: [bool; 256],
        active_swallowed_kcs: [bool; 256],
        pressed_kcs: [bool; 256],
        mod_ctrl: bool,
        mod_alt: bool,
        mod_shift: bool,
        mod_cmd: bool,
    }

    impl Default for TapState {
        fn default() -> Self {
            Self {
                transcribe: None,
                cancel: None,
                transcribe_active: false,
                capture: None,
                capture_chord: Vec::with_capacity(MAX_SHORTCUT_KEYS),
                capture_swallowed_kcs: [false; 256],
                active_swallowed_kcs: [false; 256],
                pressed_kcs: [false; 256],
                mod_ctrl: false,
                mod_alt: false,
                mod_shift: false,
                mod_cmd: false,
            }
        }
    }

    impl TapState {
        fn is_kc_down(&self, kc: u16) -> bool {
            self.pressed_kcs.get(kc as usize).copied().unwrap_or(false)
        }

        fn set_kc_down(&mut self, kc: u16, down: bool) {
            if let Some(slot) = self.pressed_kcs.get_mut(kc as usize) {
                *slot = down;
            }
        }

        fn mark_capture_swallowed(&mut self, kc: u16) {
            if let Some(slot) = self.capture_swallowed_kcs.get_mut(kc as usize) {
                *slot = true;
            }
        }

        fn is_capture_swallowed(&self, kc: u16) -> bool {
            self.capture_swallowed_kcs
                .get(kc as usize)
                .copied()
                .unwrap_or(false)
        }

        fn clear_capture_swallowed(&mut self, kc: u16) {
            if let Some(slot) = self.capture_swallowed_kcs.get_mut(kc as usize) {
                *slot = false;
            }
        }

        fn mark_active_swallowed(&mut self, kc: u16) {
            if let Some(slot) = self.active_swallowed_kcs.get_mut(kc as usize) {
                *slot = true;
            }
        }

        fn is_active_swallowed(&self, kc: u16) -> bool {
            self.active_swallowed_kcs
                .get(kc as usize)
                .copied()
                .unwrap_or(false)
        }

        fn clear_active_swallowed(&mut self, kc: u16) {
            if let Some(slot) = self.active_swallowed_kcs.get_mut(kc as usize) {
                *slot = false;
            }
        }

        fn sync_flags(&mut self, flags: u64) {
            self.mod_ctrl = (flags & K_CG_EVENT_FLAG_MASK_CONTROL) != 0;
            self.mod_alt = (flags & K_CG_EVENT_FLAG_MASK_ALTERNATE) != 0;
            self.mod_shift = (flags & K_CG_EVENT_FLAG_MASK_SHIFT) != 0;
            self.mod_cmd = (flags & K_CG_EVENT_FLAG_MASK_COMMAND) != 0;
            if !self.mod_ctrl {
                self.set_kc_down(0x3B, false);
                self.set_kc_down(0x3E, false);
            }
            if !self.mod_alt {
                self.set_kc_down(0x3A, false);
                self.set_kc_down(0x3D, false);
            }
            if !self.mod_shift {
                self.set_kc_down(0x38, false);
                self.set_kc_down(0x3C, false);
            }
            if !self.mod_cmd {
                self.set_kc_down(0x37, false);
                self.set_kc_down(0x36, false);
            }
        }

        fn satisfies(&self, spec: KeySpec) -> bool {
            match spec {
                KeySpec::AnyCtrl => self.mod_ctrl || self.is_kc_down(0x3B) || self.is_kc_down(0x3E),
                KeySpec::AnyAlt => self.mod_alt || self.is_kc_down(0x3A) || self.is_kc_down(0x3D),
                KeySpec::AnyShift => {
                    self.mod_shift || self.is_kc_down(0x38) || self.is_kc_down(0x3C)
                }
                KeySpec::AnyCmd => self.mod_cmd || self.is_kc_down(0x37) || self.is_kc_down(0x36),
                KeySpec::Exact(kc) => self.is_kc_down(kc),
            }
        }

        fn is_shortcut_satisfied(&self, sc: &ParsedShortcut) -> bool {
            sc.keys.iter().all(|spec| self.satisfies(*spec))
        }

        fn matches_exact_chord(&self, sc: &ParsedShortcut, trigger_kc: u16) -> bool {
            if !sc.contains_kc(trigger_kc) || !self.is_shortcut_satisfied(sc) {
                return false;
            }
            for (idx, &down) in self.pressed_kcs.iter().enumerate() {
                if down && !sc.contains_kc(idx as u16) {
                    return false;
                }
            }
            true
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
                        TAP_ACTIVE.store(false, Ordering::Release);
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
                    TAP_ACTIVE.store(true, Ordering::Release);
                    CFRunLoopRun();
                    TAP_ACTIVE.store(false, Ordering::Release);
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

        pub fn is_hook_active(&self) -> bool {
            TAP_ACTIVE.load(Ordering::Acquire)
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
                st.capture_chord.clear();
                st.capture_swallowed_kcs = [false; 256];
                st.active_swallowed_kcs = [false; 256];
                st.pressed_kcs = [false; 256];
                st.transcribe_active = false;
            }
        }

        pub fn stop_capture(&self) {
            if let Some(ctx) = TAP_CTX.get()
                && let Ok(mut st) = ctx.state.lock()
            {
                st.capture = None;
                st.capture_chord.clear();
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
                        swallow = true;
                        st.mark_capture_swallowed(kc);
                        st.set_kc_down(kc, true);
                        if kc == 0x35 && st.capture_chord.is_empty() {
                            st.capture = None;
                            st.capture_chord.clear();
                            emit_event = Some(HotkeyEvent::Captured {
                                target,
                                shortcut: None,
                            });
                        } else if !st.capture_chord.contains(&kc)
                            && st.capture_chord.len() < MAX_SHORTCUT_KEYS
                            && kc_to_token(kc).is_some()
                        {
                            st.capture_chord.push(kc);
                            if st.capture_chord.len() >= MAX_SHORTCUT_KEYS {
                                let formatted = format_chord(&st.capture_chord);
                                st.capture = None;
                                st.capture_chord.clear();
                                emit_event = Some(HotkeyEvent::Captured {
                                    target,
                                    shortcut: formatted,
                                });
                            } else if let Some(preview) = format_chord(&st.capture_chord) {
                                emit_event = Some(HotkeyEvent::CapturePreview {
                                    target,
                                    shortcut: preview,
                                });
                            }
                        }
                    } else if st.is_capture_swallowed(kc) || st.is_active_swallowed(kc) {
                        swallow = true;
                    } else {
                        st.set_kc_down(kc, true);
                        if ctx.cancel_armed.load(Ordering::SeqCst)
                            && let Some(cancel) = st.cancel.clone()
                            && st.matches_exact_chord(&cancel, kc)
                        {
                            emit_event = Some(HotkeyEvent::CancelPressed);
                            swallow = true;
                            st.mark_active_swallowed(kc);
                        }
                        if emit_event.is_none()
                            && let Some(sc) = st.transcribe.clone()
                            && st.matches_exact_chord(&sc, kc)
                        {
                            if !st.transcribe_active {
                                st.transcribe_active = true;
                                emit_event = Some(HotkeyEvent::TranscribeDown);
                            }
                            swallow = true;
                            st.mark_active_swallowed(kc);
                        }
                    }
                }
                K_CG_EVENT_KEY_UP => {
                    let was_capture_swallowed = st.is_capture_swallowed(kc);
                    if was_capture_swallowed {
                        st.clear_capture_swallowed(kc);
                        swallow = true;
                    }
                    st.set_kc_down(kc, false);

                    if let Some(target) = st.capture {
                        if !st.capture_chord.is_empty() && st.capture_chord.contains(&kc) {
                            let formatted = format_chord(&st.capture_chord);
                            st.capture = None;
                            st.capture_chord.clear();
                            emit_event = Some(HotkeyEvent::Captured {
                                target,
                                shortcut: formatted,
                            });
                        }
                    } else if !was_capture_swallowed {
                        if st.is_active_swallowed(kc) {
                            st.clear_active_swallowed(kc);
                            swallow = true;
                        }
                        if st.transcribe_active
                            && let Some(sc) = st.transcribe.clone()
                            && !st.is_shortcut_satisfied(&sc)
                        {
                            st.transcribe_active = false;
                            emit_event = Some(HotkeyEvent::TranscribeUp);
                        }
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
                    if mod_down {
                        st.set_kc_down(kc, true);
                    } else if mod_up {
                        st.set_kc_down(kc, false);
                    }

                    if let Some(target) = st.capture {
                        if mod_down
                            && !st.capture_chord.contains(&kc)
                            && st.capture_chord.len() < MAX_SHORTCUT_KEYS
                            && solo_mod_kc_to_name(kc).is_some()
                        {
                            st.capture_chord.push(kc);
                            if st.capture_chord.len() >= MAX_SHORTCUT_KEYS {
                                let formatted = format_chord(&st.capture_chord);
                                st.capture = None;
                                st.capture_chord.clear();
                                emit_event = Some(HotkeyEvent::Captured {
                                    target,
                                    shortcut: formatted,
                                });
                            } else if let Some(preview) = format_chord(&st.capture_chord) {
                                emit_event = Some(HotkeyEvent::CapturePreview {
                                    target,
                                    shortcut: preview,
                                });
                            }
                        } else if mod_up
                            && !st.capture_chord.is_empty()
                            && st.capture_chord.contains(&kc)
                        {
                            let formatted = format_chord(&st.capture_chord);
                            st.capture = None;
                            st.capture_chord.clear();
                            emit_event = Some(HotkeyEvent::Captured {
                                target,
                                shortcut: formatted,
                            });
                        }
                    } else {
                        if mod_down
                            && ctx.cancel_armed.load(Ordering::SeqCst)
                            && let Some(cancel) = st.cancel.clone()
                            && st.matches_exact_chord(&cancel, kc)
                        {
                            emit_event = Some(HotkeyEvent::CancelPressed);
                        }
                        if emit_event.is_none()
                            && let Some(sc) = st.transcribe.clone()
                        {
                            if mod_down && st.matches_exact_chord(&sc, kc) && !st.transcribe_active
                            {
                                st.transcribe_active = true;
                                emit_event = Some(HotkeyEvent::TranscribeDown);
                            } else if mod_up
                                && st.transcribe_active
                                && !st.is_shortcut_satisfied(&sc)
                            {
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

    fn modifier_sort_rank(kc: u16) -> u8 {
        match kc {
            0x3B | 0x3E => 0,
            0x3A | 0x3D => 1,
            0x38 | 0x3C => 2,
            0x37 | 0x36 => 3,
            _ => 4,
        }
    }

    fn format_chord(chord: &[u16]) -> Option<String> {
        if chord.is_empty() {
            return None;
        }
        let mut ordered: Vec<u16> = chord.iter().copied().take(MAX_SHORTCUT_KEYS).collect();
        ordered.sort_by_key(|&kc| modifier_sort_rank(kc));

        if ordered.len() == 1 {
            let kc = ordered[0];
            if let Some(solo) = solo_mod_kc_to_name(kc) {
                return Some(solo.to_string());
            }
            return kc_to_token(kc);
        }

        let has_both_ctrl = ordered.contains(&0x3B) && ordered.contains(&0x3E);
        let has_both_alt = ordered.contains(&0x3A) && ordered.contains(&0x3D);
        let has_both_shift = ordered.contains(&0x38) && ordered.contains(&0x3C);
        let has_both_cmd = ordered.contains(&0x37) && ordered.contains(&0x36);

        let mut parts = Vec::with_capacity(ordered.len());
        for kc in ordered {
            let tok = match kc {
                0x3B => {
                    if has_both_ctrl {
                        "ctrl_left".to_string()
                    } else {
                        "ctrl".to_string()
                    }
                }
                0x3E => {
                    if has_both_ctrl {
                        "ctrl_right".to_string()
                    } else {
                        "ctrl".to_string()
                    }
                }
                0x3A => {
                    if has_both_alt {
                        "alt_left".to_string()
                    } else {
                        "alt".to_string()
                    }
                }
                0x3D => {
                    if has_both_alt {
                        "alt_right".to_string()
                    } else {
                        "alt".to_string()
                    }
                }
                0x38 => {
                    if has_both_shift {
                        "shift_left".to_string()
                    } else {
                        "shift".to_string()
                    }
                }
                0x3C => {
                    if has_both_shift {
                        "shift_right".to_string()
                    } else {
                        "shift".to_string()
                    }
                }
                0x37 => {
                    if has_both_cmd {
                        "cmd_left".to_string()
                    } else {
                        "cmd".to_string()
                    }
                }
                0x36 => {
                    if has_both_cmd {
                        "cmd_right".to_string()
                    } else {
                        "cmd".to_string()
                    }
                }
                other => kc_to_token(other)?,
            };
            if !parts.contains(&tok) {
                parts.push(tok);
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("+"))
        }
    }

    fn token_to_key_spec(token: &str) -> Option<KeySpec> {
        match token {
            "ctrl" | "control" => Some(KeySpec::AnyCtrl),
            "alt" | "option" => Some(KeySpec::AnyAlt),
            "shift" => Some(KeySpec::AnyShift),
            "win" | "super" | "meta" | "cmd" | "command" => Some(KeySpec::AnyCmd),
            "alt_right" | "ralt" | "option_right" => Some(KeySpec::Exact(0x3D)),
            "alt_left" | "lalt" | "option_left" => Some(KeySpec::Exact(0x3A)),
            "ctrl_right" | "rctrl" => Some(KeySpec::Exact(0x3E)),
            "ctrl_left" | "lctrl" => Some(KeySpec::Exact(0x3B)),
            "shift_right" | "rshift" => Some(KeySpec::Exact(0x3C)),
            "shift_left" | "lshift" => Some(KeySpec::Exact(0x38)),
            "cmd_right" | "rcmd" | "win_right" | "rwin" => Some(KeySpec::Exact(0x36)),
            "cmd_left" | "lcmd" | "win_left" | "lwin" => Some(KeySpec::Exact(0x37)),
            other => token_to_kc(other).map(KeySpec::Exact),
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
        if let Some(hex) = token.strip_prefix("kc_0x").or_else(|| token.strip_prefix("kc_")) {
            return u16::from_str_radix(hex, 16).ok().filter(|&k| k < 256);
        }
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
            other if other < 256 => return Some(format!("kc_0x{other:02x}")),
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

    use super::{CaptureTarget, HotkeyEvent, MAX_SHORTCUT_KEYS};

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
        hook_active: Arc<AtomicBool>,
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
            let hook_active = Arc::new(AtomicBool::new(false));
            let shutdown = Arc::new(AtomicBool::new(false));

            let st_c = Arc::clone(&state);
            let armed_c = Arc::clone(&cancel_armed);
            let active_c = Arc::clone(&hook_active);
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
                    active_c.store(true, Ordering::Release);
                    let root = XDefaultRootWindow(display);
                    let mut active_transcribe: Option<LinuxBinding> = None;
                    let mut active_cancel: Option<LinuxBinding> = None;
                    let mut grabbed_cancel = false;
                    let mut keyboard_grabbed = false;
                    let mut transcribe_down = false;
                    let mut capture_chord: Vec<(u8, KeySym)> =
                        Vec::with_capacity(MAX_SHORTCUT_KEYS);

                    while !shut_c.load(Ordering::Relaxed) {
                        let (need_rebind, t_raw, c_raw, mut capture_target) = {
                            let mut s = st_c.lock().unwrap_or_else(|e| e.into_inner());
                            let dirty = s.dirty;
                            s.dirty = false;
                            (
                                dirty,
                                s.transcribe_raw.clone(),
                                s.cancel_raw.clone(),
                                s.capture,
                            )
                        };

                        if capture_target.is_some() && !keyboard_grabbed {
                            let status =
                                XGrabKeyboard(display, root, 0, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, 0);
                            XSync(display, 0);
                            if status == 0 {
                                keyboard_grabbed = true;
                                capture_chord.clear();
                            }
                        } else if capture_target.is_none() && keyboard_grabbed {
                            XUngrabKeyboard(display, 0);
                            XSync(display, 0);
                            keyboard_grabbed = false;
                            capture_chord.clear();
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
                            let clean_mods =
                                key.state & (SHIFT_MASK | CONTROL_MASK | MOD1_MASK | MOD4_MASK);

                            if let Some(target) = capture_target {
                                let ks = XKeycodeToKeysym(display, kc, 0);
                                if ev.event_type == KEY_PRESS {
                                    if ks == 0xFF1B && capture_chord.is_empty() {
                                        if let Ok(mut s) = st_c.lock() {
                                            s.capture = None;
                                        }
                                        capture_target = None;
                                        capture_chord.clear();
                                        on_event(HotkeyEvent::Captured {
                                            target,
                                            shortcut: None,
                                        });
                                    } else if !capture_chord.iter().any(|&(k, _)| k == kc)
                                        && capture_chord.len() < MAX_SHORTCUT_KEYS
                                        && (solo_mod_keysym_to_name(ks).is_some()
                                            || keysym_to_token(ks).is_some())
                                    {
                                        capture_chord.push((kc, ks));
                                        if capture_chord.len() >= MAX_SHORTCUT_KEYS {
                                            let formatted = format_x11_chord(&capture_chord);
                                            capture_chord.clear();
                                            if let Ok(mut s) = st_c.lock() {
                                                s.capture = None;
                                            }
                                            capture_target = None;
                                            on_event(HotkeyEvent::Captured {
                                                target,
                                                shortcut: formatted,
                                            });
                                        } else if let Some(preview) =
                                            format_x11_chord(&capture_chord)
                                        {
                                            on_event(HotkeyEvent::CapturePreview {
                                                target,
                                                shortcut: preview,
                                            });
                                        }
                                    }
                                } else if ev.event_type == KEY_RELEASE
                                    && !capture_chord.is_empty()
                                    && capture_chord.iter().any(|&(k, _)| k == kc)
                                {
                                    let formatted = format_x11_chord(&capture_chord);
                                    capture_chord.clear();
                                    if let Ok(mut s) = st_c.lock() {
                                        s.capture = None;
                                    }
                                    capture_target = None;
                                    on_event(HotkeyEvent::Captured {
                                        target,
                                        shortcut: formatted,
                                    });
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

                    active_c.store(false, Ordering::Release);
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
                hook_active,
                shutdown,
                join: Some(join),
            }
        }

        pub fn is_hook_active(&self) -> bool {
            self.hook_active.load(Ordering::Acquire)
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

    fn format_x11_chord(chord: &[(u8, KeySym)]) -> Option<String> {
        if chord.is_empty() {
            return None;
        }
        let mut syms: Vec<KeySym> = chord.iter().map(|&(_, ks)| ks).take(MAX_SHORTCUT_KEYS).collect();
        syms.sort_by_key(|&ks| match ks {
            0xFFE3 | 0xFFE4 => 0u8,
            0xFFE9 | 0xFFEA | 0xFE03 => 1,
            0xFFE1 | 0xFFE2 => 2,
            0xFFEB | 0xFFEC => 3,
            _ => 4,
        });
        if syms.len() == 1 {
            if let Some(solo) = solo_mod_keysym_to_name(syms[0]) {
                return Some(solo.to_string());
            }
            return keysym_to_token(syms[0]);
        }
        let mut parts = Vec::with_capacity(syms.len());
        for ks in syms {
            let tok = match ks {
                0xFFE3 | 0xFFE4 => "ctrl".to_string(),
                0xFFE9 | 0xFFEA | 0xFE03 => "alt".to_string(),
                0xFFE1 | 0xFFE2 => "shift".to_string(),
                0xFFEB | 0xFFEC => "super".to_string(),
                other => keysym_to_token(other)?,
            };
            if !parts.contains(&tok) {
                parts.push(tok);
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("+"))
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
            "win_left" | "lwin" => "Super_L",
            "win_right" | "rwin" => "Super_R",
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

    fn solo_mod_keysym_to_name(ks: KeySym) -> Option<&'static str> {
        match ks {
            0xFFE9 => Some("alt_left"),
            0xFFEA | 0xFE03 => Some("alt_right"),
            0xFFE3 => Some("ctrl_left"),
            0xFFE4 => Some("ctrl_right"),
            0xFFE1 => Some("shift_left"),
            0xFFE2 => Some("shift_right"),
            0xFFEB => Some("win_left"),
            0xFFEC => Some("win_right"),
            _ => None,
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
            0xFF13 => "pause",
            0xFFE5 => "capslock",
            0xFF61 => "printscreen",
            0xFF14 => "scrolllock",
            0xFF7F => "numlock",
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
            0xFFCA => "f13",
            0xFFCB => "f14",
            0xFFCC => "f15",
            0xFFCD => "f16",
            0xFFCE => "f17",
            0xFFCF => "f18",
            0xFFD0 => "f19",
            0xFFD1 => "f20",
            0xFFD2 => "f21",
            0xFFD3 => "f22",
            0xFFD4 => "f23",
            0xFFD5 => "f24",
            0x003B => "semicolon",
            0x003D => "equal",
            0x002C => "comma",
            0x002D => "minus",
            0x002E => "period",
            0x002F => "slash",
            0x0060 => "backquote",
            0x005B => "bracketleft",
            0x005C => "backslash",
            0x005D => "bracketright",
            0x0027 => "quote",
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
