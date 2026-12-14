use crate::settings::{OverlayPosition, OverlayStyle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayMode {
    Hidden,
    Preparing,
    LoadingModel,
    Recording,
    Transcribing,
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
struct OverlayState {
    mode: OverlayMode,
    position: OverlayPosition,
    style: OverlayStyle,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
const BAR_WEIGHTS: [f32; 9] = [0.28, 0.48, 0.72, 0.92, 1.0, 0.92, 0.72, 0.48, 0.28];
#[cfg(any(target_os = "windows", target_os = "macos"))]
const BAR_PHASES: [f32; 9] = [0.0, 0.7, 1.4, 2.1, 2.8, 2.1, 1.4, 0.7, 0.0];

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy)]
struct WaveState {
    level: f32,
    bars: [f32; 9],
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl Default for WaveState {
    fn default() -> Self {
        Self {
            level: 0.0,
            bars: [0.0; 9],
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy)]
struct AnimSample {
    scale: f32,
    alpha: f32,
    lift: f32,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
const ENTER_DURATION_SECS: f32 = 0.36;
#[cfg(any(target_os = "windows", target_os = "macos"))]
const EXIT_DURATION_SECS: f32 = 0.32;

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn sample_enter(raw_t: f32, from_scale: f32) -> AnimSample {
    let t = raw_t.clamp(0.0, 1.0);
    if t >= 1.0 {
        return AnimSample {
            scale: 1.0,
            alpha: 1.0,
            lift: 0.0,
        };
    }
    let spring = 1.0 - (-6.2 * t).exp() * (10.2 * t).cos();
    let end_val = 1.0 - (-6.2_f32).exp() * 10.2_f32.cos();
    let progress = spring / end_val;
    let scale = (from_scale + (1.0 - from_scale) * progress).max(0.0);
    let alpha = (t / 0.25).clamp(0.0, 1.0);
    let lift = 1.0 - progress;
    AnimSample { scale, alpha, lift }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn sample_exit(raw_t: f32, from_scale: f32) -> AnimSample {
    let t = raw_t.clamp(0.0, 1.0);
    if t >= 1.0 {
        return AnimSample {
            scale: 0.0,
            alpha: 0.0,
            lift: 0.0,
        };
    }
    const SPLIT: f32 = 0.38;
    const PEAK: f32 = 1.18;
    let peak = from_scale.max(PEAK);
    if t <= SPLIT {
        let u = t / SPLIT;
        let ease_out = 1.0 - (1.0 - u) * (1.0 - u);
        AnimSample {
            scale: from_scale + (peak - from_scale) * ease_out,
            alpha: 1.0,
            lift: 0.0,
        }
    } else {
        let u = (t - SPLIT) / (1.0 - SPLIT);
        let ease_in = u * u * u;
        AnimSample {
            scale: (peak * (1.0 - ease_in)).max(0.0),
            alpha: (1.0 - u * u).clamp(0.0, 1.0),
            lift: 0.0,
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy)]
enum AnimPhase {
    Hidden,
    Entering {
        started: std::time::Instant,
        from_scale: f32,
    },
    Visible,
    Exiting {
        started: std::time::Instant,
        from_scale: f32,
        last_st: OverlayState,
    },
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
struct OverlayAnim {
    phase: AnimPhase,
    last_visible: Option<OverlayState>,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl Default for OverlayAnim {
    fn default() -> Self {
        Self {
            phase: AnimPhase::Hidden,
            last_visible: None,
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl OverlayAnim {
    fn step(&mut self, target_st: OverlayState) -> Option<(OverlayState, AnimSample)> {
        let want_visible =
            target_st.mode != OverlayMode::Hidden && target_st.position != OverlayPosition::None;
        let now = std::time::Instant::now();

        if want_visible {
            self.last_visible = Some(target_st);
            match self.phase {
                AnimPhase::Hidden => {
                    self.phase = AnimPhase::Entering {
                        started: now,
                        from_scale: 0.0,
                    };
                    Some((target_st, sample_enter(0.0, 0.0)))
                }
                AnimPhase::Exiting {
                    started,
                    from_scale,
                    ..
                } => {
                    let t = started.elapsed().as_secs_f32() / EXIT_DURATION_SECS;
                    let cur = sample_exit(t, from_scale).scale;
                    self.phase = AnimPhase::Entering {
                        started: now,
                        from_scale: cur,
                    };
                    Some((target_st, sample_enter(0.0, cur)))
                }
                AnimPhase::Entering {
                    started,
                    from_scale,
                } => {
                    let t = started.elapsed().as_secs_f32() / ENTER_DURATION_SECS;
                    if t >= 1.0 {
                        self.phase = AnimPhase::Visible;
                        Some((
                            target_st,
                            AnimSample {
                                scale: 1.0,
                                alpha: 1.0,
                                lift: 0.0,
                            },
                        ))
                    } else {
                        Some((target_st, sample_enter(t, from_scale)))
                    }
                }
                AnimPhase::Visible => Some((
                    target_st,
                    AnimSample {
                        scale: 1.0,
                        alpha: 1.0,
                        lift: 0.0,
                    },
                )),
            }
        } else {
            if target_st.position == OverlayPosition::None {
                self.phase = AnimPhase::Hidden;
                return None;
            }
            match self.phase {
                AnimPhase::Hidden => None,
                AnimPhase::Visible => {
                    let last_st = self.last_visible.unwrap_or(target_st);
                    self.phase = AnimPhase::Exiting {
                        started: now,
                        from_scale: 1.0,
                        last_st,
                    };
                    Some((last_st, sample_exit(0.0, 1.0)))
                }
                AnimPhase::Entering {
                    started,
                    from_scale,
                } => {
                    let t = started.elapsed().as_secs_f32() / ENTER_DURATION_SECS;
                    let cur = sample_enter(t, from_scale).scale.max(0.2);
                    let last_st = self.last_visible.unwrap_or(target_st);
                    self.phase = AnimPhase::Exiting {
                        started: now,
                        from_scale: cur,
                        last_st,
                    };
                    Some((last_st, sample_exit(0.0, cur)))
                }
                AnimPhase::Exiting {
                    started,
                    from_scale,
                    last_st,
                } => {
                    let t = started.elapsed().as_secs_f32() / EXIT_DURATION_SECS;
                    if t >= 1.0 {
                        self.phase = AnimPhase::Hidden;
                        None
                    } else {
                        Some((last_st, sample_exit(t, from_scale)))
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ReleaseDC,
        SelectObject,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
        GetMessageW, KillTimer, MSG, PostThreadMessageW, RegisterClassExW, SW_HIDE,
        SW_SHOWNOACTIVATE, SetTimer, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
        WM_APP, WM_QUIT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::PCWSTR;

    use super::{
        AnimSample, BAR_PHASES, BAR_WEIGHTS, OverlayAnim, OverlayMode, OverlayState, PillFrame,
        WaveState, render_pill_bgra,
    };
    use crate::settings::{OverlayPosition, OverlayStyle};

    const WM_HUSH_UPDATE: u32 = WM_APP + 11;
    const TIMER_ID: usize = 1;

    pub struct OverlayController {
        shared: Arc<OverlayShared>,
        thread_id: Arc<AtomicU32>,
        join: Option<thread::JoinHandle<()>>,
    }

    struct OverlayShared {
        state: Mutex<OverlayState>,
        level_bits: Arc<AtomicU32>,
        tick: AtomicU64,
        wave: Mutex<WaveState>,
        shutting_down: AtomicBool,
    }

    impl OverlayController {
        pub fn spawn(level_bits: Arc<AtomicU32>) -> Self {
            let shared = Arc::new(OverlayShared {
                state: Mutex::new(OverlayState {
                    mode: OverlayMode::Hidden,
                    position: OverlayPosition::Bottom,
                    style: OverlayStyle::Minimal,
                }),
                level_bits,
                tick: AtomicU64::new(0),
                wave: Mutex::new(WaveState::default()),
                shutting_down: AtomicBool::new(false),
            });
            let thread_id = Arc::new(AtomicU32::new(0));

            let sh = Arc::clone(&shared);
            let tid = Arc::clone(&thread_id);

            let join = thread::Builder::new()
                .name("hush-overlay".to_string())
                .spawn(move || run_overlay_loop(sh, tid))
                .expect("spawn hush-overlay thread");

            Self {
                shared,
                thread_id,
                join: Some(join),
            }
        }

        pub fn update(&self, mode: OverlayMode, position: OverlayPosition, style: OverlayStyle) {
            if let Ok(mut st) = self.shared.state.lock() {
                *st = OverlayState {
                    mode,
                    position,
                    style,
                };
            }
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_HUSH_UPDATE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    impl Drop for OverlayController {
        fn drop(&mut self) {
            self.shared.shutting_down.store(true, Ordering::SeqCst);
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

    fn run_overlay_loop(shared: Arc<OverlayShared>, thread_id: Arc<AtomicU32>) {
        unsafe {
            let hmodule = GetModuleHandleW(None).unwrap_or_default();
            let hinstance = HINSTANCE(hmodule.0);
            let class_name: Vec<u16> = "HushOverlayPill\0".encode_utf16().collect();

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
                PCWSTR(class_name.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                120,
                40,
                None,
                None,
                Some(hinstance),
                None,
            )
            .unwrap_or_default();

            if hwnd.is_invalid() {
                tracing::warn!("Could not create overlay window");
                return;
            }

            let tid = GetCurrentThreadId();
            thread_id.store(tid, Ordering::SeqCst);
            let _ = PostThreadMessageW(tid, WM_HUSH_UPDATE, WPARAM(0), LPARAM(0));

            let mut timer_active = false;
            let mut anim = OverlayAnim::default();
            let mut msg = MSG::default();

            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_HUSH_UPDATE
                    || (msg.message == WM_TIMER && msg.wParam.0 == TIMER_ID)
                {
                    if shared.shutting_down.load(Ordering::Relaxed) {
                        break;
                    }
                    let st = *shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some((render_st, sample)) = anim.step(st) {
                        if !timer_active {
                            let _ = SetTimer(Some(hwnd), TIMER_ID, 16, None);
                            timer_active = true;
                        }
                        paint_overlay(hwnd, &shared, render_st, sample);
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    } else {
                        if timer_active {
                            let _ = KillTimer(Some(hwnd), TIMER_ID);
                            timer_active = false;
                        }
                        if let Ok(mut wave) = shared.wave.lock() {
                            *wave = WaveState::default();
                        }
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                } else {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            if timer_active {
                let _ = KillTimer(Some(hwnd), TIMER_ID);
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe fn paint_overlay(
        hwnd: HWND,
        shared: &OverlayShared,
        st: OverlayState,
        anim: AnimSample,
    ) {
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let dpi_ok =
            unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok();
        let scale = if dpi_ok && dpi_x > 0 {
            (dpi_x as f32 / 96.0).clamp(1.0, 2.5)
        } else {
            1.0
        };

        let (pill_w_log, pill_h_log): (f32, f32) = match st.style {
            OverlayStyle::Waveform => (92.0, 26.0),
            OverlayStyle::Compact => (64.0, 22.0),
            OverlayStyle::Minimal => (36.0, 18.0),
        };
        let pill_w = (pill_w_log * scale).round() as i32;
        let pill_h = (pill_h_log * scale).round() as i32;
        let pad_x = (16.0 * scale).round() as i32;
        let pad_y = (14.0 * scale).round() as i32;
        let w = pill_w + pad_x * 2;
        let h = pill_h + pad_y * 2;

        let t = shared.tick.fetch_add(1, Ordering::Relaxed);
        let rms = f32::from_bits(shared.level_bits.load(Ordering::Relaxed));

        let bars_copy = {
            let mut wave = shared.wave.lock().unwrap_or_else(|e| e.into_inner());
            let target = (rms * 8.5).powf(0.75).clamp(0.0, 1.0);
            let rate = if target > wave.level { 0.42 } else { 0.18 };
            wave.level += (target - wave.level) * rate;

            for i in 0..9 {
                let ripple = 0.78 + 0.22 * ((t as f32 * 0.14) + BAR_PHASES[i]).sin();
                let goal = (wave.level * BAR_WEIGHTS[i] * ripple).clamp(0.0, 1.0);
                wave.bars[i] += (goal - wave.bars[i]) * 0.45;
            }
            wave.bars
        };

        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let frame = PillFrame {
            w,
            h,
            pill_w,
            pill_h,
            scale,
            st,
            tick: t,
            bars: bars_copy,
            anim,
        };
        render_pill_bgra(&mut pixels, &frame);

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work: RECT = if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        };

        let dst_x = work.left + ((work.right - work.left) - w) / 2;
        let dst_y = match st.position {
            OverlayPosition::Top => work.top + (12.0 * scale).round() as i32 - pad_y,
            OverlayPosition::Bottom | OverlayPosition::None => {
                work.bottom - pill_h - (14.0 * scale).round() as i32 - pad_y
            }
        };

        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits_ptr: *mut core::ffi::c_void = core::ptr::null_mut();
            if let Ok(dib) =
                CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            {
                if !bits_ptr.is_null() {
                    core::ptr::copy_nonoverlapping(
                        pixels.as_ptr(),
                        bits_ptr as *mut u8,
                        pixels.len(),
                    );
                    let old = SelectObject(mem_dc, dib.into());
                    let pt_dst = POINT { x: dst_x, y: dst_y };
                    let pt_src = POINT { x: 0, y: 0 };
                    let sz = SIZE { cx: w, cy: h };
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let _ = UpdateLayeredWindow(
                        hwnd,
                        Some(screen_dc),
                        Some(&pt_dst),
                        Some(&sz),
                        Some(mem_dc),
                        Some(&pt_src),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    );
                    SelectObject(mem_dc, old);
                }
                let _ = DeleteObject(dib.into());
            }
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use super::{
        BAR_PHASES, BAR_WEIGHTS, OverlayAnim, OverlayMode, OverlayState, PillFrame, WaveState,
        render_pill_bgra,
    };
    use crate::settings::{OverlayPosition, OverlayStyle};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const i8) -> *mut c_void;
        fn sel_registerName(name: *const i8) -> *mut c_void;
        fn objc_msgSend();
    }

    #[link(name = "System")]
    unsafe extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayBounds(display: u32) -> CGRect;
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGDataProviderCreateWithData(
            info: *mut c_void,
            data: *const c_void,
            size: usize,
            release_data: Option<extern "C" fn(*mut c_void, *const c_void, usize)>,
        ) -> *mut c_void;
        fn CGDataProviderRelease(provider: *mut c_void);
        fn CGImageCreate(
            width: usize,
            height: usize,
            bits_per_component: usize,
            bits_per_pixel: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
            provider: *mut c_void,
            decode: *const f64,
            should_interpolate: bool,
            intent: u32,
        ) -> *mut c_void;
        fn CGImageRelease(image: *mut c_void);
    }

    static PANEL_PTR: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

    extern "C" fn release_vec_buffer(info: *mut c_void, _data: *const c_void, _size: usize) {
        if !info.is_null() {
            unsafe {
                drop(Box::from_raw(info as *mut Vec<u8>));
            }
        }
    }

    struct FramePayload {
        visible: bool,
        x: f64,
        y: f64,
        w_log: f64,
        h_log: f64,
        w_px: usize,
        h_px: usize,
        bgra: Vec<u8>,
    }

    unsafe fn ensure_panel() -> *mut c_void {
        let existing = PANEL_PTR.load(Ordering::SeqCst);
        if !existing.is_null() {
            return existing;
        }
        unsafe {
            let cls = objc_getClass(c"NSPanel".as_ptr());
            let sel_alloc = sel_registerName(c"alloc".as_ptr());
            let sel_init = sel_registerName(c"initWithContentRect:styleMask:backing:defer:".as_ptr());
            let msg0: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let obj = msg0(cls, sel_alloc);

            let rect = CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    width: 104.0,
                    height: 38.0,
                },
            };
            // NSWindowStyleMaskBorderless (0) | NSWindowStyleMaskNonactivatingPanel (1 << 7)
            let style_mask: usize = 1 << 7;
            let backing_buffered: usize = 2;
            let msg_init: extern "C" fn(*mut c_void, *mut c_void, CGRect, usize, usize, bool) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let panel = msg_init(obj, sel_init, rect, style_mask, backing_buffered, false);
            if panel.is_null() {
                return ptr::null_mut();
            }

            let msg_bool: extern "C" fn(*mut c_void, *mut c_void, bool) =
                std::mem::transmute(objc_msgSend as *const ());
            let msg_isize: extern "C" fn(*mut c_void, *mut c_void, isize) =
                std::mem::transmute(objc_msgSend as *const ());
            let msg_usize: extern "C" fn(*mut c_void, *mut c_void, usize) =
                std::mem::transmute(objc_msgSend as *const ());
            let msg_ptr: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());

            msg_bool(panel, sel_registerName(c"setOpaque:".as_ptr()), false);
            msg_bool(panel, sel_registerName(c"setHasShadow:".as_ptr()), false);
            msg_bool(panel, sel_registerName(c"setIgnoresMouseEvents:".as_ptr()), true);
            msg_bool(panel, sel_registerName(c"setHidesOnDeactivate:".as_ptr()), false);
            // NSStatusWindowLevel = 25
            msg_isize(panel, sel_registerName(c"setLevel:".as_ptr()), 25);
            // CanJoinAllSpaces (1<<0) | Stationary (1<<4) | FullScreenAuxiliary (1<<8)
            msg_usize(
                panel,
                sel_registerName(c"setCollectionBehavior:".as_ptr()),
                (1 << 0) | (1 << 4) | (1 << 8),
            );

            let ns_color = objc_getClass(c"NSColor".as_ptr());
            let clear = msg0(ns_color, sel_registerName(c"clearColor".as_ptr()));
            msg_ptr(panel, sel_registerName(c"setBackgroundColor:".as_ptr()), clear);

            let view = msg0(panel, sel_registerName(c"contentView".as_ptr()));
            if !view.is_null() {
                msg_bool(view, sel_registerName(c"setWantsLayer:".as_ptr()), true);
            }

            PANEL_PTR.store(panel, Ordering::SeqCst);
            panel
        }
    }

    extern "C" fn apply_frame_on_main(ctx: *mut c_void) {
        let payload = unsafe { Box::from_raw(ctx as *mut FramePayload) };
        unsafe {
            let panel = ensure_panel();
            if panel.is_null() {
                return;
            }
            let msg0: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let msg_ptr: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());

            if !payload.visible {
                msg_ptr(panel, sel_registerName(c"orderOut:".as_ptr()), ptr::null_mut());
                return;
            }

            let rect = CGRect {
                origin: CGPoint {
                    x: payload.x,
                    y: payload.y,
                },
                size: CGSize {
                    width: payload.w_log,
                    height: payload.h_log,
                },
            };
            let msg_frame: extern "C" fn(*mut c_void, *mut c_void, CGRect, bool) =
                std::mem::transmute(objc_msgSend as *const ());
            msg_frame(panel, sel_registerName(c"setFrame:display:".as_ptr()), rect, false);

            let view = msg0(panel, sel_registerName(c"contentView".as_ptr()));
            if !view.is_null() {
                let layer = msg0(view, sel_registerName(c"layer".as_ptr()));
                if !layer.is_null() {
                    let len = payload.bgra.len();
                    let boxed_buf = Box::new(payload.bgra);
                    let data_ptr = boxed_buf.as_ptr() as *const c_void;
                    let info_ptr = Box::into_raw(boxed_buf) as *mut c_void;
                    let provider = CGDataProviderCreateWithData(
                        info_ptr,
                        data_ptr,
                        len,
                        Some(release_vec_buffer),
                    );
                    let space = CGColorSpaceCreateDeviceRGB();
                    // kCGBitmapByteOrder32Little (2 << 12) | kCGImageAlphaPremultipliedFirst (2) -> BGRA premul
                    let bitmap_info: u32 = (2 << 12) | 2;
                    let img = CGImageCreate(
                        payload.w_px,
                        payload.h_px,
                        8,
                        32,
                        payload.w_px * 4,
                        space,
                        bitmap_info,
                        provider,
                        ptr::null(),
                        true,
                        0,
                    );
                    if !img.is_null() {
                        msg_ptr(layer, sel_registerName(c"setContents:".as_ptr()), img);
                        CGImageRelease(img);
                    }
                    CGDataProviderRelease(provider);
                    CGColorSpaceRelease(space);
                }
            }

            msg0(panel, sel_registerName(c"orderFrontRegardless".as_ptr()));
        }
    }

    pub struct OverlayController {
        shared: Arc<OverlayShared>,
        join: Option<thread::JoinHandle<()>>,
    }

    struct OverlayShared {
        state: Mutex<OverlayState>,
        level_bits: Arc<AtomicU32>,
        tick: AtomicU64,
        wave: Mutex<WaveState>,
        shutting_down: AtomicBool,
    }

    impl OverlayController {
        pub fn spawn(level_bits: Arc<AtomicU32>) -> Self {
            let shared = Arc::new(OverlayShared {
                state: Mutex::new(OverlayState {
                    mode: OverlayMode::Hidden,
                    position: OverlayPosition::Bottom,
                    style: OverlayStyle::Minimal,
                }),
                level_bits,
                tick: AtomicU64::new(0),
                wave: Mutex::new(WaveState::default()),
                shutting_down: AtomicBool::new(false),
            });

            let sh = Arc::clone(&shared);
            let join = thread::Builder::new()
                .name("hush-overlay".to_string())
                .spawn(move || {
                    let mut was_visible = false;
                    let mut anim = OverlayAnim::default();
                    while !sh.shutting_down.load(Ordering::Relaxed) {
                        let st = *sh.state.lock().unwrap_or_else(|e| e.into_inner());
                        let Some((render_st, sample)) = anim.step(st) else {
                            if was_visible {
                                was_visible = false;
                                if let Ok(mut wave) = sh.wave.lock() {
                                    *wave = WaveState::default();
                                }
                                let payload = Box::new(FramePayload {
                                    visible: false,
                                    x: 0.0,
                                    y: 0.0,
                                    w_log: 0.0,
                                    h_log: 0.0,
                                    w_px: 0,
                                    h_px: 0,
                                    bgra: Vec::new(),
                                });
                                unsafe {
                                    dispatch_async_f(
                                        &_dispatch_main_q,
                                        Box::into_raw(payload) as *mut c_void,
                                        apply_frame_on_main,
                                    );
                                }
                            }
                            thread::sleep(Duration::from_millis(30));
                            continue;
                        };

                        was_visible = true;
                        let scale = 2.0f32;
                        let (pill_w_log, pill_h_log): (f32, f32) = match render_st.style {
                            OverlayStyle::Waveform => (92.0, 26.0),
                            OverlayStyle::Compact => (64.0, 22.0),
                            OverlayStyle::Minimal => (36.0, 18.0),
                        };
                        let pill_w = (pill_w_log * scale).round() as i32;
                        let pill_h = (pill_h_log * scale).round() as i32;
                        let pad_x = (16.0 * scale).round() as i32;
                        let pad_y = (14.0 * scale).round() as i32;
                        let w = pill_w + pad_x * 2;
                        let h = pill_h + pad_y * 2;

                        let t = sh.tick.fetch_add(1, Ordering::Relaxed);
                        let rms = f32::from_bits(sh.level_bits.load(Ordering::Relaxed));
                        let bars_copy = {
                            let mut wave = sh.wave.lock().unwrap_or_else(|e| e.into_inner());
                            let target = (rms * 8.5).powf(0.75).clamp(0.0, 1.0);
                            let rate = if target > wave.level { 0.42 } else { 0.18 };
                            wave.level += (target - wave.level) * rate;
                            for i in 0..9 {
                                let ripple = 0.78 + 0.22 * ((t as f32 * 0.14) + BAR_PHASES[i]).sin();
                                let goal = (wave.level * BAR_WEIGHTS[i] * ripple).clamp(0.0, 1.0);
                                wave.bars[i] += (goal - wave.bars[i]) * 0.45;
                            }
                            wave.bars
                        };

                        let mut bgra = vec![0u8; (w * h * 4) as usize];
                        render_pill_bgra(
                            &mut bgra,
                            &PillFrame {
                                w,
                                h,
                                pill_w,
                                pill_h,
                                scale,
                                st: render_st,
                                tick: t,
                                bars: bars_copy,
                                anim: sample,
                            },
                        );

                        let bounds = unsafe { CGDisplayBounds(CGMainDisplayID()) };
                        let w_log = (w as f64) / (scale as f64);
                        let h_log = (h as f64) / (scale as f64);
                        let pad_y_log = (pad_y as f64) / (scale as f64);
                        let x = bounds.origin.x + (bounds.size.width - w_log) * 0.5;
                        // Cocoa screen origin is bottom-left.
                        let y = match render_st.position {
                            OverlayPosition::Top => bounds.size.height - h_log - 40.0 + pad_y_log,
                            OverlayPosition::Bottom | OverlayPosition::None => {
                                (28.0 - (pad_y_log - 6.0)).max(0.0)
                            }
                        };

                        let payload = Box::new(FramePayload {
                            visible: true,
                            x,
                            y,
                            w_log,
                            h_log,
                            w_px: w as usize,
                            h_px: h as usize,
                            bgra,
                        });
                        unsafe {
                            dispatch_async_f(
                                &_dispatch_main_q,
                                Box::into_raw(payload) as *mut c_void,
                                apply_frame_on_main,
                            );
                        }
                        thread::sleep(Duration::from_millis(16));
                    }
                })
                .expect("spawn hush-overlay thread");

            Self {
                shared,
                join: Some(join),
            }
        }

        pub fn update(&self, mode: OverlayMode, position: OverlayPosition, style: OverlayStyle) {
            if let Ok(mut st) = self.shared.state.lock() {
                *st = OverlayState {
                    mode,
                    position,
                    style,
                };
            }
        }
    }

    impl Drop for OverlayController {
        fn drop(&mut self) {
            self.shared.shutting_down.store(true, Ordering::SeqCst);
            if let Some(handle) = self.join.take() {
                let _ = handle.join();
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use std::sync::Arc;
    use std::sync::atomic::AtomicU32;

    use super::OverlayMode;
    use crate::settings::{OverlayPosition, OverlayStyle};

    pub struct OverlayController;

    impl OverlayController {
        pub fn spawn(_level_bits: Arc<AtomicU32>) -> Self {
            Self
        }

        pub fn update(&self, _mode: OverlayMode, _position: OverlayPosition, _style: OverlayStyle) {}
    }
}

pub use imp::OverlayController;

#[cfg(any(target_os = "windows", target_os = "macos"))]
struct PillFrame {
    w: i32,
    h: i32,
    pill_w: i32,
    pill_h: i32,
    scale: f32,
    st: OverlayState,
    tick: u64,
    bars: [f32; 9],
    anim: AnimSample,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy)]
struct Rgba {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
struct Canvas<'a> {
    buf: &'a mut [u8],
    w: i32,
    h: i32,
    alpha_mul: f32,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl Canvas<'_> {
    fn blend_premul(&mut self, idx: usize, c: Rgba) {
        let src_a = (c.a * self.alpha_mul).clamp(0.0, 1.0);
        if src_a <= 0.001 {
            return;
        }
        let inv = 1.0 - src_a;
        let dst_b = self.buf[idx] as f32;
        let dst_g = self.buf[idx + 1] as f32;
        let dst_r = self.buf[idx + 2] as f32;
        let dst_a = self.buf[idx + 3] as f32;

        self.buf[idx] = (c.b * src_a + dst_b * inv).round().clamp(0.0, 255.0) as u8;
        self.buf[idx + 1] = (c.g * src_a + dst_g * inv).round().clamp(0.0, 255.0) as u8;
        self.buf[idx + 2] = (c.r * src_a + dst_r * inv).round().clamp(0.0, 255.0) as u8;
        self.buf[idx + 3] = (src_a * 255.0 + dst_a * inv).round().clamp(0.0, 255.0) as u8;
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn render_pill_bgra(buf: &mut [u8], f: &PillFrame) {
    if f.anim.scale <= 0.005 || f.anim.alpha <= 0.005 {
        return;
    }
    let mut canvas = Canvas {
        buf,
        w: f.w,
        h: f.h,
        alpha_mul: f.anim.alpha,
    };
    let s = f.scale * f.anim.scale;
    let cx = f.w as f32 * 0.5;
    let lift_dir = if f.st.position == OverlayPosition::Top {
        -1.0
    } else {
        1.0
    };
    let cy = f.h as f32 * 0.5 + f.anim.lift * lift_dir * 6.0 * f.scale;
    let hw = f.pill_w as f32 * 0.5 * f.anim.scale;
    let hh = f.pill_h as f32 * 0.5 * f.anim.scale;
    let r = hh;
    let blur = 4.5 * s;

    for py in 0..f.h {
        for px in 0..f.w {
            let x = px as f32 + 0.5;
            let y = py as f32 + 0.5;
            let idx = ((py * f.w + px) * 4) as usize;

            let d_shadow = sd_round_rect(x, y - 1.6 * s, cx, cy, hw, hh, r);
            if d_shadow <= blur {
                let falloff = (1.0 - (d_shadow.max(0.0) / blur)).clamp(0.0, 1.0);
                let shadow_a = falloff * falloff * 0.30;
                canvas.blend_premul(
                    idx,
                    Rgba {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: shadow_a,
                    },
                );
            }

            let d = sd_round_rect(x, y, cx, cy, hw, hh, r);
            let outer_a = (0.5 - d).clamp(0.0, 1.0);
            if outer_a <= 0.0 {
                continue;
            }

            canvas.blend_premul(
                idx,
                Rgba {
                    r: 11.0,
                    g: 11.0,
                    b: 14.0,
                    a: outer_a * 0.96,
                },
            );

            if d >= -1.2 * s {
                let border_a = (1.0 - ((d + 0.45 * s).abs() / (0.85 * s))).clamp(0.0, 1.0) * outer_a;
                if border_a > 0.0 {
                    let top_hl = ((cy - y) / hh).clamp(0.0, 1.0);
                    let shade = 56.0 + top_hl * 28.0;
                    canvas.blend_premul(
                        idx,
                        Rgba {
                            r: shade,
                            g: shade,
                            b: shade + 10.0,
                            a: border_a * 0.78,
                        },
                    );
                }
            }
        }
    }

    match f.st.mode {
        OverlayMode::Recording => {
            let indices: &[usize] = match f.st.style {
                OverlayStyle::Waveform => &[0, 1, 2, 3, 4, 5, 6, 7, 8],
                OverlayStyle::Compact => &[0, 2, 4, 6, 8],
                OverlayStyle::Minimal => &[2, 4, 6],
            };
            let step = match f.st.style {
                OverlayStyle::Waveform => 6.2 * s,
                OverlayStyle::Compact => 6.6 * s,
                OverlayStyle::Minimal => 6.5 * s,
            };
            let count = indices.len();
            let x0 = cx - ((count - 1) as f32 * 0.5) * step;
            let bar_hw = 1.0 * s;
            let min_hh = bar_hw;
            let max_hh = (hh * 2.0) * 0.31;

            for (pos, &bar_idx) in indices.iter().enumerate() {
                let bx = x0 + pos as f32 * step;
                let amp = f.bars[bar_idx].clamp(0.0, 1.0);
                let bh = (min_hh + amp * (max_hh - min_hh)).max(min_hh);
                draw_capsule(
                    &mut canvas,
                    bx,
                    cy,
                    bar_hw,
                    bh,
                    Rgba {
                        r: 250.0,
                        g: 250.0,
                        b: 250.0,
                        a: 0.96,
                    },
                );
            }
        }
        OverlayMode::Transcribing | OverlayMode::LoadingModel | OverlayMode::Preparing => {
            let count = if f.st.style == OverlayStyle::Minimal {
                3
            } else {
                5
            };
            let step = 7.2 * s;
            let x0 = cx - ((count - 1) as f32 * 0.5) * step;
            let dot_hw = 1.15 * s;
            let speed = match f.st.mode {
                OverlayMode::Transcribing => 0.14,
                OverlayMode::Preparing => 0.11,
                _ => 0.08,
            };

            for pos in 0..count {
                let bx = x0 + pos as f32 * step;
                let phase = (f.tick as f32 * speed) - (pos as f32 * 0.65);
                let wave = phase.sin() * 0.5 + 0.5;
                let (hh, color) = if f.st.mode == OverlayMode::Transcribing {
                    let tone = 152.0 + 100.0 * wave;
                    (
                        dot_hw + wave * (1.8 * s),
                        Rgba {
                            r: tone,
                            g: tone,
                            b: (tone + 4.0).min(255.0),
                            a: 0.60 + 0.38 * wave,
                        },
                    )
                } else {
                    (
                        dot_hw + wave * (0.45 * s),
                        Rgba {
                            r: 245.0,
                            g: 205.0,
                            b: 110.0,
                            a: 0.50 + 0.45 * wave,
                        },
                    )
                };
                draw_capsule(&mut canvas, bx, cy, dot_hw, hh, color);
            }
        }
        OverlayMode::Hidden => {}
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn draw_capsule(canvas: &mut Canvas<'_>, cx: f32, cy: f32, hw: f32, hh: f32, color: Rgba) {
    let r = hw.min(hh);
    let min_x = (cx - hw - 1.5).floor().max(0.0) as i32;
    let max_x = (cx + hw + 1.5).ceil().min((canvas.w - 1) as f32) as i32;
    let min_y = (cy - hh - 1.5).floor().max(0.0) as i32;
    let max_y = (cy + hh + 1.5).ceil().min((canvas.h - 1) as f32) as i32;

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let d = sd_round_rect(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw, hh, r);
            let a = (0.5 - d).clamp(0.0, 1.0) * color.a;
            if a > 0.0 {
                canvas.blend_premul(((py * canvas.w + px) * 4) as usize, Rgba { a, ..color });
            }
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod tests {
    use super::{sample_enter, sample_exit};

    #[test]
    fn enter_spring_overshoots_and_settles() {
        let start = sample_enter(0.0, 0.0);
        let peak = sample_enter(0.31, 0.0);
        let end = sample_enter(1.0, 0.0);
        assert!((start.scale - 0.0).abs() < 1e-4);
        assert!(peak.scale > 1.10, "expected overshoot > 1.10, got {}", peak.scale);
        assert!((end.scale - 1.0).abs() < 1e-4);
        assert!((end.alpha - 1.0).abs() < 1e-4);
    }

    #[test]
    fn exit_expands_then_shrinks_and_vanishes() {
        let start = sample_exit(0.0, 1.0);
        let peak = sample_exit(0.38, 1.0);
        let shrink = sample_exit(0.80, 1.0);
        let end = sample_exit(1.0, 1.0);
        assert!((start.scale - 1.0).abs() < 1e-4);
        assert!(peak.scale > 1.15, "expected expand peak > 1.15, got {}", peak.scale);
        assert!((peak.alpha - 1.0).abs() < 1e-4);
        assert!(shrink.scale < 1.0);
        assert!((end.scale - 0.0).abs() < 1e-4);
        assert!((end.alpha - 0.0).abs() < 1e-4);
    }
}
