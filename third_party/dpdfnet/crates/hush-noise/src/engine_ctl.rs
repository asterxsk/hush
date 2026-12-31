// Adapted from dpdfnet-denoiser for Hush.
//! Runs the denoising engine on its own thread inside the tray app, and finds its files.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use engine::host::{EngineState, HostCtl, HostOpts, Policy, run};

pub struct Engine {
    ctl: Arc<HostCtl>,
    thread: Option<JoinHandle<()>>,
}

pub fn model_file(model: &str) -> &'static str {
    match model {
        "dpdfnet8" => "dpdfnet8_48khz_hr.onnx",
        _ => "dpdfnet2_48khz_hr.onnx",
    }
}

fn asset(file: &str) -> Option<PathBuf> {
    let path = std::env::current_exe()
        .ok()?
        .with_file_name("noise")
        .join(file);
    path.is_file().then_some(path)
}

impl Engine {
    pub fn stopped() -> Self {
        let ctl = Arc::new(HostCtl::default());
        *ctl.state.lock().unwrap() = EngineState::Stopped;
        Self { ctl, thread: None }
    }

    pub fn start(model: &str, mix: f32, policy: Policy) -> Self {
        let ctl = Arc::new(HostCtl::default());
        let paths = (|| -> Result<PathBuf, String> {
            let ort = asset("onnxruntime.dll").ok_or("Missing noise/onnxruntime.dll")?;
            engine::init_runtime(&ort)?;
            asset(model_file(model)).ok_or_else(|| format!("Missing noise/{}", model_file(model)))
        })();
        let model_path = match paths {
            Ok(p) => p,
            Err(e) => {
                *ctl.state.lock().unwrap() = EngineState::Failed(e);
                return Self { ctl, thread: None };
            }
        };
        let c = ctl.clone();
        let thread = std::thread::Builder::new()
            .name("denoiser-engine".into())
            .spawn(move || {
                let opts = HostOpts {
                    model: model_path,
                    mix,
                    policy: Some(policy),
                    duration: None,
                    log_every: None,
                };
                let _ = run(&opts, &c);
            })
            .ok();
        if thread.is_none() {
            *ctl.state.lock().unwrap() =
                EngineState::Failed("Could not start the audio worker".into());
        }
        Self { ctl, thread }
    }

    pub fn state(&self) -> EngineState {
        self.ctl.state.lock().unwrap().clone()
    }

    pub fn stop(&mut self) {
        self.ctl
            .stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}
