use tao::event_loop::EventLoopProxy;

use crate::coordinator::UserEvent;

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::OnceLock;

    use tao::event_loop::EventLoopProxy;
    use tao::platform::windows::WindowExtWindows;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, GetWindowLongPtrW, HWND_BROADCAST,
        PostMessageW, RegisterWindowMessageW, SetWindowLongPtrW, WNDPROC,
    };
    use windows::core::PCWSTR;

    use crate::coordinator::UserEvent;

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct SingleInstanceGuard {
        handle: HANDLE,
        activate_msg: u32,
        quit_msg: u32,
    }

    pub struct ExistingInstanceToken {
        activate_msg: u32,
    }

    struct WindowHookState {
        prev_wndproc: isize,
        activate_msg: u32,
        quit_msg: u32,
        proxy: EventLoopProxy<UserEvent>,
    }

    static WINDOW_HOOK: OnceLock<WindowHookState> = OnceLock::new();

    impl SingleInstanceGuard {
        pub fn acquire() -> Result<Self, ExistingInstanceToken> {
            let mutex_name = to_wide("Local\\HushDictationSingleInstance");
            let activate_name = to_wide("HushActivateExistingWindow");
            let quit_name = to_wide("HushRequestQuit");

            unsafe {
                let activate_msg = RegisterWindowMessageW(PCWSTR(activate_name.as_ptr()));
                let quit_msg = RegisterWindowMessageW(PCWSTR(quit_name.as_ptr()));
                let handle = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr()))
                    .map_err(|_| ExistingInstanceToken { activate_msg })?;
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    return Err(ExistingInstanceToken { activate_msg });
                }
                Ok(Self {
                    handle,
                    activate_msg,
                    quit_msg,
                })
            }
        }

        pub fn notify_existing_instance(token: ExistingInstanceToken) {
            if token.activate_msg != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND_BROADCAST),
                        token.activate_msg,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }

        pub fn install_listener(
            &self,
            window: &tao::window::Window,
            proxy: EventLoopProxy<UserEvent>,
        ) {
            let hwnd = HWND(window.hwnd() as *mut core::ffi::c_void);
            unsafe {
                let prev = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
                let _ = WINDOW_HOOK.set(WindowHookState {
                    prev_wndproc: prev,
                    activate_msg: self.activate_msg,
                    quit_msg: self.quit_msg,
                    proxy,
                });
                let _ = SetWindowLongPtrW(
                    hwnd,
                    GWLP_WNDPROC,
                    hush_subclass_wndproc as *const () as isize,
                );
            }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if !self.handle.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
            }
        }
    }

    unsafe extern "system" fn hush_subclass_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(st) = WINDOW_HOOK.get() {
            if msg != 0 && msg == st.activate_msg {
                let _ = st.proxy.send_event(UserEvent::ShowWindow);
                return LRESULT(0);
            }
            if msg != 0 && msg == st.quit_msg {
                let _ = st.proxy.send_event(UserEvent::Quit);
                return LRESULT(0);
            }
            if st.prev_wndproc != 0 {
                let prev_proc: WNDPROC = unsafe { core::mem::transmute(st.prev_wndproc) };
                return unsafe { CallWindowProcW(prev_proc, hwnd, msg, wparam, lparam) };
            }
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(unix)]
mod imp {
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::thread;

    use tao::event_loop::EventLoopProxy;

    use crate::coordinator::UserEvent;

    fn socket_path() -> PathBuf {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let safe_user: String = user
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        base.join(format!("hush-single-instance-{safe_user}.sock"))
    }

    pub struct SingleInstanceGuard {
        path: PathBuf,
        listener: Option<UnixListener>,
    }

    pub struct ExistingInstanceToken {
        path: PathBuf,
    }

    impl SingleInstanceGuard {
        pub fn acquire() -> Result<Self, ExistingInstanceToken> {
            let path = socket_path();
            if UnixStream::connect(&path).is_ok() {
                return Err(ExistingInstanceToken { path });
            }
            let _ = std::fs::remove_file(&path);
            match UnixListener::bind(&path) {
                Ok(listener) => Ok(Self {
                    path,
                    listener: Some(listener),
                }),
                Err(_) => Err(ExistingInstanceToken { path }),
            }
        }

        pub fn notify_existing_instance(token: ExistingInstanceToken) {
            if let Ok(mut stream) = UnixStream::connect(&token.path) {
                let _ = stream.write_all(b"show");
            }
        }

        pub fn install_listener(
            &mut self,
            _window: &tao::window::Window,
            proxy: EventLoopProxy<UserEvent>,
        ) {
            let Some(listener) = self.listener.take() else {
                return;
            };
            let _ = thread::Builder::new()
                .name("hush-ipc-listener".to_string())
                .spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let mut stream = stream;
                        let mut buf = [0u8; 32];
                        if let Ok(n) = stream.read(&mut buf) {
                            let cmd = String::from_utf8_lossy(&buf[..n]).trim().to_string();
                            match cmd.as_str() {
                                "quit" => {
                                    let _ = proxy.send_event(UserEvent::Quit);
                                    break;
                                }
                                _ => {
                                    let _ = proxy.send_event(UserEvent::ShowWindow);
                                }
                            }
                        }
                    }
                });
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub use imp::ExistingInstanceToken;

pub struct SingleInstanceGuard(imp::SingleInstanceGuard);

impl SingleInstanceGuard {
    pub fn acquire() -> Result<Self, ExistingInstanceToken> {
        imp::SingleInstanceGuard::acquire().map(Self)
    }

    pub fn notify_existing_instance(token: ExistingInstanceToken) {
        imp::SingleInstanceGuard::notify_existing_instance(token);
    }

    pub fn install_listener(
        &mut self,
        window: &tao::window::Window,
        proxy: EventLoopProxy<UserEvent>,
    ) {
        self.0.install_listener(window, proxy);
    }
}
