use crate::settings::Settings;

#[derive(Debug)]
pub enum PasteOutcome {
    Pasted,
    CopiedOnly,
    BlockedElevated,
    Failed(String),
}

pub fn deliver_transcript(text: &str, settings: &Settings) -> PasteOutcome {
    imp::deliver_transcript(text, settings)
}

#[cfg(target_os = "windows")]
mod imp {
    use std::thread;
    use std::time::{Duration, Instant};

    use arboard::Clipboard;
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
        VIRTUAL_KEY, VK_CONTROL, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
        VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    use super::PasteOutcome;
    use crate::settings::{AutoSubmitKey, ClipboardHandling, PasteMethod, Settings};

    pub fn deliver_transcript(text: &str, settings: &Settings) -> PasteOutcome {
        if text.is_empty() {
            return PasteOutcome::Pasted;
        }

        if settings.paste_method == PasteMethod::ClipboardOnly {
            return match Clipboard::new().and_then(|mut c| c.set_text(text.to_string())) {
                Ok(()) => PasteOutcome::CopiedOnly,
                Err(err) => {
                    PasteOutcome::Failed(format!("Could not copy transcript to clipboard: {err}"))
                }
            };
        }

        if is_foreground_elevated() {
            if settings.clipboard_handling == ClipboardHandling::Copy {
                let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
            }
            return PasteOutcome::BlockedElevated;
        }

        wait_for_modifiers_release(Duration::from_millis(350));

        if settings.paste_method == PasteMethod::Direct {
            if let Err(err) = type_unicode_text(text) {
                return PasteOutcome::Failed(err);
            }
            if settings.clipboard_handling == ClipboardHandling::Copy {
                let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
            }
            if settings.auto_submit {
                thread::sleep(Duration::from_millis(settings.paste_delay_after_ms));
                send_submit_key(settings.auto_submit_key);
            }
            return PasteOutcome::Pasted;
        }

        let mut clipboard = match Clipboard::new() {
            Ok(c) => c,
            Err(err) => return PasteOutcome::Failed(format!("Clipboard unavailable: {err}")),
        };

        let saved_text = if settings.clipboard_handling == ClipboardHandling::DontModify {
            clipboard.get_text().ok()
        } else {
            None
        };

        if let Err(err) = set_clipboard_with_retry(&mut clipboard, text) {
            return PasteOutcome::Failed(format!("Failed writing transcript to clipboard: {err}"));
        }

        if settings.paste_delay_ms > 0 {
            thread::sleep(Duration::from_millis(settings.paste_delay_ms));
        }

        let sent = match settings.paste_method {
            PasteMethod::CtrlShiftV => send_chord(&[VK_LCONTROL, VK_LSHIFT], VK_V),
            PasteMethod::CtrlV | PasteMethod::CmdV => send_chord(&[VK_LCONTROL], VK_V),
            PasteMethod::ShiftInsert => send_chord(&[VK_LSHIFT], VK_INSERT),
            PasteMethod::Direct | PasteMethod::ClipboardOnly => true,
        };

        // Electron/Chromium apps (Discord, Slack, VS Code) process paste asynchronously in the
        // renderer, so keep the transcript on the clipboard long enough before restoring/clearing.
        let restore_wait_ms = if settings.clipboard_handling == ClipboardHandling::DontModify {
            settings.paste_delay_after_ms.max(250)
        } else {
            settings.paste_delay_after_ms
        };
        if restore_wait_ms > 0 {
            thread::sleep(Duration::from_millis(restore_wait_ms));
        }

        if settings.clipboard_handling == ClipboardHandling::DontModify
            && clipboard.get_text().ok().as_deref() == Some(text)
        {
            if let Some(prev) = saved_text {
                let _ = set_clipboard_with_retry(&mut clipboard, &prev);
            } else {
                let _ = clipboard.clear();
            }
        }

        if !sent {
            return PasteOutcome::Failed("Windows rejected synthetic paste input.".to_string());
        }

        if settings.auto_submit {
            thread::sleep(Duration::from_millis(25));
            send_submit_key(settings.auto_submit_key);
        }

        PasteOutcome::Pasted
    }

    fn wait_for_modifiers_release(max_wait: Duration) {
        let tracked = [
            VK_MENU,
            VK_LMENU,
            VK_RMENU,
            VK_CONTROL,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_SHIFT,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_LWIN,
            VK_RWIN,
        ];
        let start = Instant::now();
        while start.elapsed() < max_wait {
            let any_down = tracked
                .iter()
                .any(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0);
            if !any_down {
                return;
            }
            thread::sleep(Duration::from_millis(12));
        }
    }

    fn set_clipboard_with_retry(clipboard: &mut Clipboard, text: &str) -> Result<(), arboard::Error> {
        let mut last_err = None;
        for attempt in 0..5 {
            match clipboard.set_text(text.to_string()) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    last_err = Some(err);
                    if attempt < 4 {
                        thread::sleep(Duration::from_millis(15));
                    }
                }
            }
        }
        Err(last_err.unwrap())
    }

    fn send_inputs(inputs: &[INPUT]) -> bool {
        if inputs.is_empty() {
            return true;
        }
        let expected = inputs.len() as u32;
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        sent == expected
    }

    fn send_chord(modifiers: &[VIRTUAL_KEY], key: VIRTUAL_KEY) -> bool {
        if modifiers.is_empty() {
            return send_inputs(&[vk_input(key, false), vk_input(key, true)]);
        }
        let mods_down: Vec<INPUT> = modifiers.iter().map(|&m| vk_input(m, false)).collect();
        let mods_up: Vec<INPUT> = modifiers.iter().rev().map(|&m| vk_input(m, true)).collect();

        if !send_inputs(&mods_down) {
            return false;
        }
        thread::sleep(Duration::from_millis(12));
        let key_ok = send_inputs(&[vk_input(key, false), vk_input(key, true)]);
        thread::sleep(Duration::from_millis(12));
        let up_ok = send_inputs(&mods_up);
        key_ok && up_ok
    }

    fn send_submit_key(key: AutoSubmitKey) {
        match key {
            AutoSubmitKey::Enter => {
                let _ = send_chord(&[], VK_RETURN);
            }
            AutoSubmitKey::CtrlEnter => {
                let _ = send_chord(&[VK_LCONTROL], VK_RETURN);
            }
            AutoSubmitKey::ShiftEnter => {
                let _ = send_chord(&[VK_LSHIFT], VK_RETURN);
            }
        }
    }

    fn type_unicode_text(text: &str) -> Result<(), String> {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        if utf16.is_empty() {
            return Ok(());
        }
        for chunk in utf16.chunks(64) {
            let mut inputs = Vec::with_capacity(chunk.len() * 2);
            for &unit in chunk {
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: unit,
                            dwFlags: KEYEVENTF_UNICODE,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: unit,
                            dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                });
            }
            let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
            if sent == 0 {
                return Err("Failed sending Unicode keystrokes.".to_string());
            }
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn vk_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
        let mut flags = if key_up {
            KEYEVENTF_KEYUP
        } else {
            Default::default()
        };
        if vk == VK_INSERT {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) as u16 };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn is_current_process_elevated() -> bool {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elev = TOKEN_ELEVATION::default();
            let mut ret_len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elev as *mut TOKEN_ELEVATION as *mut core::ffi::c_void),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elev.TokenIsElevated != 0
        }
    }

    fn is_foreground_elevated() -> bool {
        if is_current_process_elevated() {
            return false;
        }
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return false;
            }
            let proc_handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(h) => h,
                Err(err) => {
                    return err.code() == ERROR_ACCESS_DENIED.to_hresult()
                        || GetLastError() == ERROR_ACCESS_DENIED;
                }
            };
            let mut token = HANDLE::default();
            let token_res = OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token);
            let _ = CloseHandle(proc_handle);
            if let Err(err) = token_res {
                return err.code() == ERROR_ACCESS_DENIED.to_hresult()
                    || GetLastError() == ERROR_ACCESS_DENIED;
            }
            let mut elev = TOKEN_ELEVATION::default();
            let mut ret_len = 0u32;
            let ok_info = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elev as *mut TOKEN_ELEVATION as *mut core::ffi::c_void),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok_info && elev.TokenIsElevated != 0
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::ptr;
    use std::thread;
    use std::time::{Duration, Instant};

    use arboard::Clipboard;

    use super::PasteOutcome;
    use crate::settings::{AutoSubmitKey, ClipboardHandling, PasteMethod, Settings};

    type CGEventRef = *mut c_void;
    type CGEventSourceRef = *mut c_void;

    const K_CG_HID_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE: i32 = 1;
    const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
    const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

    const KC_V: u16 = 0x09;
    const KC_RETURN: u16 = 0x24;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceCreate(state_id: i32) -> CGEventSourceRef;
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
        fn CGEventCreateKeyboardEvent(
            source: CGEventSourceRef,
            virtual_key: u16,
            key_down: bool,
        ) -> CGEventRef;
        fn CGEventSetFlags(event: CGEventRef, flags: u64);
        fn CGEventKeyboardSetUnicodeString(
            event: CGEventRef,
            string_length: usize,
            unicode_string: *const u16,
        );
        fn CGEventPost(tap: u32, event: CGEventRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    pub fn deliver_transcript(text: &str, settings: &Settings) -> PasteOutcome {
        if text.is_empty() {
            return PasteOutcome::Pasted;
        }

        if settings.paste_method == PasteMethod::ClipboardOnly {
            return match Clipboard::new().and_then(|mut c| c.set_text(text.to_string())) {
                Ok(()) => PasteOutcome::CopiedOnly,
                Err(err) => {
                    PasteOutcome::Failed(format!("Could not copy transcript to clipboard: {err}"))
                }
            };
        }

        if !unsafe { AXIsProcessTrusted() } {
            let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
            return PasteOutcome::Failed(
                "Accessibility permission required to auto-paste — transcript copied to clipboard. Enable Hush in System Settings → Privacy & Security → Accessibility."
                    .to_string(),
            );
        }

        wait_for_modifiers_release(Duration::from_millis(350));

        if settings.paste_method == PasteMethod::Direct {
            type_unicode_text(text);
            if settings.clipboard_handling == ClipboardHandling::Copy {
                let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
            }
            if settings.auto_submit {
                thread::sleep(Duration::from_millis(settings.paste_delay_after_ms));
                send_submit_key(settings.auto_submit_key);
            }
            return PasteOutcome::Pasted;
        }

        let mut clipboard = match Clipboard::new() {
            Ok(c) => c,
            Err(err) => return PasteOutcome::Failed(format!("Clipboard unavailable: {err}")),
        };

        let saved_text = if settings.clipboard_handling == ClipboardHandling::DontModify {
            clipboard.get_text().ok()
        } else {
            None
        };

        if let Err(err) = clipboard.set_text(text.to_string()) {
            return PasteOutcome::Failed(format!("Failed writing transcript to clipboard: {err}"));
        }

        if settings.paste_delay_ms > 0 {
            thread::sleep(Duration::from_millis(settings.paste_delay_ms));
        }

        let flags = match settings.paste_method {
            PasteMethod::CtrlShiftV => K_CG_EVENT_FLAG_MASK_COMMAND | K_CG_EVENT_FLAG_MASK_SHIFT,
            _ => K_CG_EVENT_FLAG_MASK_COMMAND,
        };
        post_key(KC_V, flags);

        let restore_wait_ms = if settings.clipboard_handling == ClipboardHandling::DontModify {
            settings.paste_delay_after_ms.max(250)
        } else {
            settings.paste_delay_after_ms
        };
        if restore_wait_ms > 0 {
            thread::sleep(Duration::from_millis(restore_wait_ms));
        }

        if settings.clipboard_handling == ClipboardHandling::DontModify
            && clipboard.get_text().ok().as_deref() == Some(text)
        {
            if let Some(prev) = saved_text {
                let _ = clipboard.set_text(prev);
            } else {
                let _ = clipboard.clear();
            }
        }

        if settings.auto_submit {
            thread::sleep(Duration::from_millis(25));
            send_submit_key(settings.auto_submit_key);
        }

        PasteOutcome::Pasted
    }

    fn wait_for_modifiers_release(max_wait: Duration) {
        let tracked: [u16; 8] = [0x38, 0x3C, 0x3A, 0x3D, 0x3B, 0x3E, 0x37, 0x36];
        let start = Instant::now();
        while start.elapsed() < max_wait {
            let any_down = tracked
                .iter()
                .any(|&kc| unsafe { CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE, kc) });
            if !any_down {
                return;
            }
            thread::sleep(Duration::from_millis(12));
        }
    }

    fn post_key(kc: u16, flags: u64) {
        unsafe {
            let src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE);
            let down = CGEventCreateKeyboardEvent(src, kc, true);
            let up = CGEventCreateKeyboardEvent(src, kc, false);
            if !down.is_null() {
                CGEventSetFlags(down, flags);
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                CFRelease(down);
            }
            if !up.is_null() {
                CGEventSetFlags(up, flags);
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(up);
            }
            if !src.is_null() {
                CFRelease(src);
            }
        }
    }

    fn type_unicode_text(text: &str) {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        if utf16.is_empty() {
            return;
        }
        unsafe {
            let src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE);
            for chunk in utf16.chunks(20) {
                let down = CGEventCreateKeyboardEvent(src, 0, true);
                let up = CGEventCreateKeyboardEvent(src, 0, false);
                if !down.is_null() {
                    CGEventKeyboardSetUnicodeString(down, chunk.len(), chunk.as_ptr());
                    CGEventPost(K_CG_HID_EVENT_TAP, down);
                    CFRelease(down);
                }
                if !up.is_null() {
                    CGEventKeyboardSetUnicodeString(up, chunk.len(), chunk.as_ptr());
                    CGEventPost(K_CG_HID_EVENT_TAP, up);
                    CFRelease(up);
                }
                thread::sleep(Duration::from_millis(2));
            }
            if !src.is_null() {
                CFRelease(src);
            }
            let _ = ptr::null::<u16>();
        }
    }

    fn send_submit_key(key: AutoSubmitKey) {
        match key {
            AutoSubmitKey::Enter => post_key(KC_RETURN, 0),
            AutoSubmitKey::CtrlEnter => post_key(KC_RETURN, K_CG_EVENT_FLAG_MASK_COMMAND),
            AutoSubmitKey::ShiftEnter => post_key(KC_RETURN, K_CG_EVENT_FLAG_MASK_SHIFT),
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use std::process::Command;
    use std::thread;
    use std::time::Duration;

    use arboard::Clipboard;

    use super::PasteOutcome;
    use crate::settings::{AutoSubmitKey, ClipboardHandling, PasteMethod, Settings};

    pub fn deliver_transcript(text: &str, settings: &Settings) -> PasteOutcome {
        if text.is_empty() {
            return PasteOutcome::Pasted;
        }

        if settings.paste_method == PasteMethod::ClipboardOnly {
            return match Clipboard::new().and_then(|mut c| c.set_text(text.to_string())) {
                Ok(()) => PasteOutcome::CopiedOnly,
                Err(err) => {
                    PasteOutcome::Failed(format!("Could not copy transcript to clipboard: {err}"))
                }
            };
        }

        if settings.paste_method == PasteMethod::Direct {
            if !direct_type_linux(text) {
                let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
                return PasteOutcome::Failed(
                    "Install xdotool (X11) or wtype/ydotool (Wayland) for direct typing — transcript copied to clipboard."
                        .to_string(),
                );
            }
            if settings.clipboard_handling == ClipboardHandling::Copy {
                let _ = Clipboard::new().and_then(|mut c| c.set_text(text.to_string()));
            }
            if settings.auto_submit {
                thread::sleep(Duration::from_millis(settings.paste_delay_after_ms));
                send_submit_linux(settings.auto_submit_key);
            }
            return PasteOutcome::Pasted;
        }

        let mut clipboard = match Clipboard::new() {
            Ok(c) => c,
            Err(err) => return PasteOutcome::Failed(format!("Clipboard unavailable: {err}")),
        };

        let saved_text = if settings.clipboard_handling == ClipboardHandling::DontModify {
            clipboard.get_text().ok()
        } else {
            None
        };

        if let Err(err) = clipboard.set_text(text.to_string()) {
            return PasteOutcome::Failed(format!("Failed writing transcript to clipboard: {err}"));
        }

        if settings.paste_delay_ms > 0 {
            thread::sleep(Duration::from_millis(settings.paste_delay_ms));
        }

        let sent = send_paste_chord_linux(settings.paste_method);

        let restore_wait_ms = if settings.clipboard_handling == ClipboardHandling::DontModify {
            settings.paste_delay_after_ms.max(250)
        } else {
            settings.paste_delay_after_ms
        };
        if restore_wait_ms > 0 {
            thread::sleep(Duration::from_millis(restore_wait_ms));
        }

        if settings.clipboard_handling == ClipboardHandling::DontModify
            && sent
            && clipboard.get_text().ok().as_deref() == Some(text)
        {
            if let Some(prev) = saved_text {
                let _ = clipboard.set_text(prev);
            } else {
                let _ = clipboard.clear();
            }
        }

        if !sent {
            return PasteOutcome::Failed(
                "Install xdotool (X11) or wtype/ydotool (Wayland) for auto-paste — transcript copied to clipboard."
                    .to_string(),
            );
        }

        if settings.auto_submit {
            thread::sleep(Duration::from_millis(25));
            send_submit_linux(settings.auto_submit_key);
        }

        PasteOutcome::Pasted
    }

    fn is_wayland() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some()
    }

    fn run_ok(cmd: &str, args: &[&str]) -> bool {
        Command::new(cmd)
            .args(args)
            .status()
            .is_ok_and(|s| s.success())
    }

    fn send_paste_chord_linux(method: PasteMethod) -> bool {
        if is_wayland() {
            let ok = match method {
                PasteMethod::CtrlShiftV => {
                    run_ok("wtype", &["-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"])
                }
                PasteMethod::ShiftInsert => {
                    run_ok("wtype", &["-M", "shift", "-k", "Insert", "-m", "shift"])
                }
                _ => run_ok("wtype", &["-M", "ctrl", "-k", "v", "-m", "ctrl"]),
            };
            if ok {
                return true;
            }
        }

        let xdo_key = match method {
            PasteMethod::CtrlShiftV => "ctrl+shift+v",
            PasteMethod::ShiftInsert => "shift+Insert",
            _ => "ctrl+v",
        };
        if run_ok("xdotool", &["key", "--clearmodifiers", xdo_key]) {
            return true;
        }

        // ydotool fallback (Linux input keycodes: 29=LCtrl, 42=LShift, 47=V, 110=Insert)
        match method {
            PasteMethod::CtrlShiftV => {
                run_ok("ydotool", &["key", "29:1", "42:1", "47:1", "47:0", "42:0", "29:0"])
            }
            PasteMethod::ShiftInsert => {
                run_ok("ydotool", &["key", "42:1", "110:1", "110:0", "42:0"])
            }
            _ => run_ok("ydotool", &["key", "29:1", "47:1", "47:0", "29:0"]),
        }
    }

    fn direct_type_linux(text: &str) -> bool {
        if is_wayland() && run_ok("wtype", &["--", text]) {
            return true;
        }
        if run_ok("xdotool", &["type", "--clearmodifiers", "--delay", "2", "--", text]) {
            return true;
        }
        run_ok("ydotool", &["type", "--", text])
    }

    fn send_submit_linux(key: AutoSubmitKey) {
        let xdo = match key {
            AutoSubmitKey::Enter => "Return",
            AutoSubmitKey::CtrlEnter => "ctrl+Return",
            AutoSubmitKey::ShiftEnter => "shift+Return",
        };
        if is_wayland() {
            let ok = match key {
                AutoSubmitKey::Enter => run_ok("wtype", &["-k", "Return"]),
                AutoSubmitKey::CtrlEnter => {
                    run_ok("wtype", &["-M", "ctrl", "-k", "Return", "-m", "ctrl"])
                }
                AutoSubmitKey::ShiftEnter => {
                    run_ok("wtype", &["-M", "shift", "-k", "Return", "-m", "shift"])
                }
            };
            if ok {
                return;
            }
        }
        let _ = run_ok("xdotool", &["key", "--clearmodifiers", xdo]);
    }
}
