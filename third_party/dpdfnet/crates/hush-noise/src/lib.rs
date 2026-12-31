//! Native Hush host for the DPDFNet audio engine. The UI owns the device list.
//! Only the engine policy is shared with the real-time worker.
mod devices;
mod engine_ctl;
mod settings;
use devices::Device;
use engine::host::EngineState;
use engine_ctl::Engine;
use ipc::os::Shared;
use settings::Settings;
use std::sync::{Arc, Mutex, RwLock, atomic::Ordering::Relaxed};
use std::thread::JoinHandle;

#[derive(Default)]
struct Meter {
    active: bool,
    input: i32,
    output: i32,
    detail: String,
}
struct Mic {
    dev: Device,
    token: i32,
    checked: bool,
    meter: Meter,
}
type Scan = JoinHandle<(Result<Vec<Device>, String>, Result<(), String>)>;
struct Controller {
    settings: Settings,
    policy: Arc<RwLock<Settings>>,
    engine: Engine,
    shared: Option<Shared>,
    mics: Vec<Mic>,
    worker: Option<Scan>,
    probe: Option<JoinHandle<(String, Result<bool, String>)>>,
    missing: Option<String>,
    serial: i32,
    notice: String,
    summary: String,
    preview: bool,
}

fn db(bits: u32) -> i32 {
    let v = f32::from_bits(bits);
    if v.is_finite() && v > 0.0 {
        (20.0 * v.log10()).round().clamp(-90., 0.) as i32
    } else {
        -90
    }
}

fn pending(mics: &[Mic]) -> Vec<String> {
    mics.iter()
        .filter(|m| m.checked != m.dev.installed)
        .map(|m| format!("{}{}", if m.checked { '+' } else { '-' }, m.dev.id))
        .collect()
}

impl Controller {
    fn new(preview: bool) -> Self {
        let settings = Settings::load();
        let mut host = Self {
            policy: Arc::new(RwLock::new(settings.clone())),
            settings,
            engine: Engine::stopped(),
            shared: None,
            mics: vec![],
            worker: None,
            probe: None,
            missing: None,
            serial: 0,
            notice: String::new(),
            summary: String::new(),
            preview,
        };
        host.scan(false);
        host
    }

    fn scan(&mut self, apply: bool) {
        if self.worker.is_some() || self.probe.is_some() {
            return;
        }
        let jobs = if apply { pending(&self.mics) } else { vec![] };
        if apply && (self.preview || jobs.is_empty()) {
            return;
        }
        self.missing = None;
        self.notice = if apply {
            "Applying microphone changes…"
        } else {
            "Checking microphones…"
        }
        .into();
        self.worker = Some(std::thread::spawn(move || {
            let result = if apply {
                devices::run_elevated(&format!("apply {}", jobs.join(" ")))
            } else {
                Ok(())
            };
            (devices::list(), result)
        }));
    }

    fn reconcile(&mut self) {
        if !self.worker.as_ref().is_some_and(|j| j.is_finished()) {
            return;
        }
        let Ok((scan, result)) = self.worker.take().unwrap().join() else {
            self.notice = "Microphone scan failed.".into();
            return;
        };
        let Ok(devices) = scan else {
            self.notice =
                "Could not list microphones. Check that noise/apo-ctl.exe is installed.".into();
            return;
        };
        let retry = result.is_err();
        self.notice = match result {
            Ok(()) => String::new(),
            Err(e) if e == "cancelled" => {
                "Administrator prompt cancelled. Review the selection and try again.".into()
            }
            Err(e) => format!("Could not apply all changes. {e}"),
        };
        let first = !self.settings.configured && !devices.iter().any(|d| d.installed);
        let old = std::mem::take(&mut self.mics);
        for dev in devices {
            let prior = old.iter().find(|m| m.dev.id == dev.id);
            let checked = if retry && let Some(m) = prior {
                m.checked
            } else {
                dev.installed || (first && dev.default)
            };
            let token = prior.map(|m| m.token).unwrap_or_else(|| {
                self.serial += 1;
                self.serial
            });
            self.mics.push(Mic {
                dev,
                token,
                checked,
                meter: Meter::default(),
            });
        }
        self.restart(false);
    }

    fn restart(&mut self, force: bool) {
        let run =
            !self.preview && self.settings.enabled && self.mics.iter().any(|m| m.dev.installed);
        if let Some(s) = &self.shared {
            s.header().disabled.store((!run) as u32, Relaxed);
        }
        if !run {
            self.engine.stop();
            return;
        }
        if !force
            && !matches!(
                self.engine.state(),
                EngineState::Stopped | EngineState::Failed(_)
            )
        {
            return;
        }
        self.engine.stop();
        let policy = self.policy.clone();
        self.engine = Engine::start(
            &self.settings.model,
            self.settings.mix,
            Arc::new(move |id| {
                let s = policy.read().unwrap();
                let mic = s.mic(id);
                (mic.enabled, mic.mix)
            }),
        );
    }

    fn change(&mut self, op: i32, token: i32, value: i32) {
        if self.preview {
            return;
        }
        match op {
            2 => self.settings.enabled = !self.settings.enabled,
            3 => self.settings.model = if value == 1 { "dpdfnet8" } else { "dpdfnet2" }.into(),
            7 | 8 => {
                let Some(m) = self.mics.iter().find(|m| m.token == token) else {
                    return;
                };
                let mic = self.settings.mic_mut(&m.dev.id);
                if op == 7 {
                    mic.enabled = !mic.enabled;
                } else {
                    mic.mix = value.clamp(0, 100) as f32 / 100.;
                }
            }
            5 => self.settings.configured = true,
            _ => return,
        }
        *self.policy.write().unwrap() = self.settings.clone();
        if self.settings.save().is_err() {
            self.notice = "Could not save noise settings.".into();
        }
        if op == 2 || op == 3 {
            self.restart(true);
        }
    }

    fn test_effect(&mut self, token: i32, compatibility: bool) {
        if self.preview || self.worker.is_some() || self.probe.is_some() {
            return;
        }
        let Some(m) = self
            .mics
            .iter()
            .find(|m| m.token == token && m.dev.installed)
        else {
            return;
        };
        let id = m.dev.id.clone();
        if compatibility && self.missing.as_ref() != Some(&id) {
            return;
        }
        self.missing = None;
        self.notice = "Testing the microphone for one second…".into();
        self.probe = Some(std::thread::spawn(move || {
            let result = if compatibility {
                devices::run_elevated("compat")
            } else {
                Ok(())
            };
            let result = result.and_then(|()| devices::verify(&id));
            (id, result)
        }));
    }

    fn snapshot(&mut self) {
        self.reconcile();
        let now = ipc::now_ms();
        if !self.preview && self.shared.is_none() {
            self.shared = Shared::open().ok().filter(|s| s.header().is_valid());
            if let Some(s) = &self.shared {
                s.header()
                    .disabled
                    .store((!self.settings.enabled) as u32, Relaxed);
            }
        }
        if self.probe.as_ref().is_some_and(|j| j.is_finished()) {
            self.notice = match self.probe.take().unwrap().join() {
                Ok((_, Ok(true))) => "Windows loaded the microphone effect.".into(),
                Ok((id, Ok(false))) => {
                    let live = self.shared.as_ref().is_some_and(|sh| {
                        sh.header()
                            .slots
                            .iter()
                            .any(|s| s.is_live(now) && s.endpoint() == id)
                    });
                    if live {
                        "Windows loaded the microphone effect.".into()
                    } else {
                        self.missing = Some(id);
                        "Effect not detected. See microphone details and the driver log.".into()
                    }
                }
                Ok((_, Err(err))) => err,
                Err(_) => "Microphone test failed.".into(),
            };
        }
        let mut load = 0.;
        let mut reduction = 0;
        let mut active = 0;
        for m in &mut self.mics {
            let meter = &mut m.meter;
            *meter = Meter {
                input: -90,
                output: -90,
                ..Default::default()
            };
            if !m.dev.installed {
                continue;
            }
            if let Some(sh) = &self.shared {
                for s in sh
                    .header()
                    .slots
                    .iter()
                    .filter(|s| s.is_live(now) && s.endpoint() == m.dev.id)
                {
                    let live = s.apo_active.load(Relaxed) != 0
                        && self.settings.enabled
                        && self.settings.mic(&m.dev.id).enabled;
                    let input = db(s.in_rms_bits.load(Relaxed));
                    if live && (!meter.active || input > meter.input) {
                        meter.input = input;
                        meter.output = db(s.out_rms_bits.load(Relaxed));
                    }
                    meter.active |= live;
                    let mode = match s.mode.load(Relaxed) {
                        ipc::MODE_DEFAULT => "Default",
                        ipc::MODE_RAW => "Raw",
                        ipc::MODE_COMMUNICATIONS => "Communications",
                        ipc::MODE_SPEECH => "Speech",
                        _ => "Other",
                    };
                    let channels = match s.channels.load(Relaxed) {
                        1 => "mono".into(),
                        2 => "stereo".into(),
                        n => format!("{n} channels"),
                    };
                    let wet = s.wet_samples.load(Relaxed) as f64;
                    let dry = s.dry_samples.load(Relaxed) as f64;
                    let us = s.load_us.load(Relaxed) as f32;
                    if live {
                        load += us / 10000.;
                    }
                    let path = if live {
                        format!(
                            "{:.1}% processed · {:.1} ms/10 ms · {:.1} ms peak",
                            100. * wet / (wet + dry).max(1.),
                            us / 100000.,
                            s.peak_us.load(Relaxed) as f32 / 1000.
                        )
                    } else {
                        "Bypass".into()
                    };
                    if !meter.detail.is_empty() {
                        meter.detail.push('\n');
                    }
                    meter.detail += &format!(
                        "{mode} · {channels} · {path} · {} underruns",
                        s.underrun_calls.load(Relaxed)
                    );
                }
            }
            if meter.active {
                active += 1;
                reduction = reduction.max(meter.input - meter.output);
            }
        }
        let cores = std::thread::available_parallelism().map_or(1, usize::from) as f32;
        let latency = (480 + ipc::ENGINE_HOP_LAG + 240 + ipc::MODEL_LAG) / 48;
        self.summary = if !self.notice.is_empty() {
            self.notice.clone()
        } else if self.preview {
            "Preview only".into()
        } else if !self.settings.enabled {
            "Off · Original sound with no added delay".into()
        } else if !self.mics.iter().any(|m| m.dev.installed) {
            "Choose microphones below and apply your selection.".into()
        } else {
            match self.engine.state() {
                EngineState::Failed(e) => format!("Engine failed · {e}"),
                EngineState::Starting => "Starting DPDFNet…".into(),
                EngineState::Stopped => "Engine stopped".into(),
                _ if active == 0 => "Waiting for microphone audio".into(),
                _ => format!(
                    "{active} active · {reduction} dB reduction · {latency} ms delay · {:.1}% CPU",
                    load / cores
                ),
            }
        };
    }

    fn command(&mut self, op: i32, index: i32, value: i32) -> (i32, String) {
        match op {
            1 => {
                self.snapshot();
                return (self.mics.len() as i32, self.summary.clone());
            }
            2 | 3 | 7 | 8 => self.change(op, index, value),
            4 => self.scan(false),
            17 | 18 => self.test_effect(index, op == 18),
            5 => {
                if self.worker.is_none() && self.probe.is_none() && !pending(&self.mics).is_empty()
                {
                    self.change(op, index, value);
                    self.scan(true);
                }
            }
            6 => {
                if self.worker.is_none()
                    && let Some(m) = self.mics.iter_mut().find(|m| m.token == index)
                {
                    m.checked = !m.checked;
                }
            }
            10 => {
                return (
                    self.settings.enabled as i32
                        | ((self.settings.model == "dpdfnet8") as i32) << 1
                        | ((self.worker.is_some() || self.probe.is_some()) as i32) << 2
                        | ((!pending(&self.mics).is_empty()) as i32) << 3,
                    String::new(),
                );
            }
            11..=16 => {
                let Some(m) = self.mics.get(index as usize) else {
                    return (0, String::new());
                };
                let s = self.settings.mic(&m.dev.id);
                let meter = &m.meter;
                return match op {
                    11 => (
                        m.dev.default as i32
                            | (m.dev.installed as i32) << 1
                            | (m.dev.composite as i32) << 2
                            | (m.checked as i32) << 3
                            | (s.enabled as i32) << 4
                            | (meter.active as i32) << 5
                            | ((self.missing.as_ref() == Some(&m.dev.id)) as i32) << 6,
                        m.dev.name.clone(),
                    ),
                    12 => (
                        (s.mix * 100.).round() as i32,
                        if meter.active {
                            format!(
                                "Cleaning · {} dB reduction",
                                (meter.input - meter.output).max(0)
                            )
                        } else if !s.enabled || !self.settings.enabled {
                            "Bypass".into()
                        } else if meter.detail.is_empty() {
                            "Idle".into()
                        } else {
                            "Connecting…".into()
                        },
                    ),
                    13 => (meter.input, String::new()),
                    14 => (meter.output, String::new()),
                    15 => (
                        0,
                        if meter.detail.is_empty() {
                            "No open audio streams.".into()
                        } else {
                            meter.detail.clone()
                        },
                    ),
                    _ => (m.token, String::new()),
                };
            }
            _ => {}
        }
        (1, String::new())
    }
}

static HOST: Mutex<Option<Controller>> = Mutex::new(None);

/// # Safety
/// For nonzero capacity, out must point to that many writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hush_noise_command(
    op: i32,
    index: i32,
    value: i32,
    out: *mut u8,
    cap: usize,
) -> i32 {
    let mut guard = HOST.lock().unwrap();
    if op == 9 {
        guard.take();
        return 0;
    }
    if op == 0 && guard.is_none() {
        *guard = Some(Controller::new(value != 0));
    }
    let Some(host) = guard.as_mut() else {
        return 0;
    };
    let (n, text) = host.command(op, index, value);
    if cap > 0 && !out.is_null() {
        let len = text.floor_char_boundary((cap - 1).min(text.len()));
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), out, len);
            *out.add(len) = 0;
        }
    }
    n
}

#[test]
fn defaults_and_independent_controls() {
    let mut s = Settings::default();
    assert!(s.enabled && s.mic("a").enabled && s.mic("a").mix == 1.);
    assert_eq!(s.model, "dpdfnet2");
    s.mic_mut("A").mix = 0.37;
    s.mic_mut("B").enabled = false;
    let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert_eq!(restored.mic("a").mix, 0.37);
    assert!(restored.mic("a").enabled && !restored.mic("b").enabled);
    assert_eq!(restored.mic("b").mix, 1.);
}
