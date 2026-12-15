use std::path::Path;

use tao::window::Window;

#[cfg(target_os = "windows")]
mod imp {
    use std::path::Path;
    use std::sync::atomic::{AtomicIsize, Ordering};

    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, GWLP_WNDPROC, GetForegroundWindow, GetWindowThreadProcessId, HTCAPTION,
        PostMessageW, SC_KEYMENU, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, SetForegroundWindow,
        SetWindowLongPtrW, ShowWindow, WM_NCLBUTTONDOWN, WM_SYSCOMMAND, WNDPROC,
    };
    use windows::core::{PCWSTR, PWSTR};

    static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn capture_guard_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_SYSCOMMAND
            && (wparam.0 & 0xFFF0) == SC_KEYMENU as usize
            && crate::hotkey::is_capturing()
        {
            return LRESULT(0);
        }
        let prev = PREV_WNDPROC.load(Ordering::Acquire);
        if prev != 0 {
            let proc_fn: WNDPROC = unsafe { std::mem::transmute(prev) };
            return unsafe { CallWindowProcW(proc_fn, hwnd, msg, wparam, lparam) };
        }
        LRESULT(0)
    }

    pub fn install_capture_menu_guard(window: &Window) {
        let hwnd = hwnd_from_window(window);
        unsafe {
            let prev = SetWindowLongPtrW(
                hwnd,
                GWLP_WNDPROC,
                capture_guard_wndproc as *const () as isize,
            );
            if prev != 0 && prev != capture_guard_wndproc as *const () as isize {
                PREV_WNDPROC.store(prev, Ordering::Release);
            }
        }
    }

    fn hwnd_from_window(window: &Window) -> HWND {
        HWND(window.hwnd() as *mut core::ffi::c_void)
    }

    pub fn apply_dark_mode(window: &Window, dark: bool) {
        let hwnd = hwnd_from_window(window);
        let enabled: i32 = if dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &enabled as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }

    pub fn begin_window_drag(window: &Window) {
        let hwnd = hwnd_from_window(window);
        unsafe {
            let _ = ReleaseCapture();
            let _ = PostMessageW(
                Some(hwnd),
                WM_NCLBUTTONDOWN,
                WPARAM(HTCAPTION as usize),
                LPARAM(0),
            );
        }
    }

    pub fn show_and_focus(window: &Window) {
        window.set_visible(true);
        let hwnd = hwnd_from_window(window);
        let cmd = if window.is_minimized() {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        unsafe {
            let _ = ShowWindow(hwnd, cmd);
            let _ = SetForegroundWindow(hwnd);
        }
        window.set_focus();
    }

    pub fn open_folder(dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        let wide: Vec<u16> = dir
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    pub fn open_url(url: &str) {
        let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    pub fn foreground_app_name() -> Option<String> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; 512];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !ok || size == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..size as usize]);
            std::path::Path::new(&full)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::path::Path;
    use std::process::Command;

    use tao::window::Window;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const i8) -> *mut c_void;
        fn sel_registerName(name: *const i8) -> *mut c_void;
        fn objc_msgSend();
    }

    fn activate_macos_app() {
        unsafe {
            let cls = objc_getClass(c"NSApplication".as_ptr());
            if cls.is_null() {
                return;
            }
            let sel_shared = sel_registerName(c"sharedApplication".as_ptr());
            let sel_activate = sel_registerName(c"activateIgnoringOtherApps:".as_ptr());
            let msg_shared: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let app = msg_shared(cls, sel_shared);
            if app.is_null() {
                return;
            }
            let msg_activate: extern "C" fn(*mut c_void, *mut c_void, bool) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_activate(app, sel_activate, true);
        }
    }

    pub fn apply_dark_mode(_window: &Window, _dark: bool) {}

    pub fn install_capture_menu_guard(_window: &Window) {}

    pub fn begin_window_drag(window: &Window) {
        let _ = window.drag_window();
    }

    pub fn show_and_focus(window: &Window) {
        window.set_visible(true);
        if window.is_minimized() {
            window.set_minimized(false);
        }
        activate_macos_app();
        window.set_focus();
    }

    pub fn open_folder(dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        let _ = Command::new("open").arg(dir).spawn();
    }

    pub fn open_url(url: &str) {
        let _ = Command::new("open").arg(url).spawn();
    }

    pub fn foreground_app_name() -> Option<String> {
        None
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use std::path::Path;
    use std::process::Command;

    use tao::window::Window;

    pub fn apply_dark_mode(_window: &Window, _dark: bool) {}

    pub fn install_capture_menu_guard(_window: &Window) {}

    pub fn begin_window_drag(window: &Window) {
        let _ = window.drag_window();
    }

    pub fn show_and_focus(window: &Window) {
        window.set_visible(true);
        if window.is_minimized() {
            window.set_minimized(false);
        }
        window.set_focus();
    }

    pub fn open_folder(dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        let _ = Command::new("xdg-open").arg(dir).spawn();
    }

    pub fn open_url(url: &str) {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }

    pub fn foreground_app_name() -> Option<String> {
        None
    }
}

pub fn apply_dark_mode(window: &Window, dark: bool) {
    imp::apply_dark_mode(window, dark);
}

pub fn install_capture_menu_guard(window: &Window) {
    imp::install_capture_menu_guard(window);
}

pub fn begin_window_drag(window: &Window) {
    imp::begin_window_drag(window);
}

pub fn show_and_focus(window: &Window) {
    imp::show_and_focus(window);
}

pub fn open_folder(dir: &Path) {
    imp::open_folder(dir);
}

pub fn open_url(url: &str) {
    if url.starts_with("https://") {
        imp::open_url(url);
    }
}

pub fn foreground_app_name() -> Option<String> {
    imp::foreground_app_name()
}
