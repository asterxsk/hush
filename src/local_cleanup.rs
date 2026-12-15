use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hush_core::cleanup::{CleanupError, CleanupInput};
use hush_core::cleanup_models::{
    build_scribekey_prompt, sanitize_local_cleanup_output, supports_scribekey_language,
};
use transcribe_engine::CancelToken;

use crate::paths::AppPaths;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct WorkerProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    loaded_model: Option<PathBuf>,
}

impl WorkerProcess {
    fn spawn(bin: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(bin);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Could not start local cleanup worker: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Cleanup worker stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Cleanup worker stdout unavailable".to_string())?;
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            loaded_model: None,
        })
    }

    fn send_json(&mut self, value: &serde_json::Value) -> Result<serde_json::Value, String> {
        let mut line = serde_json::to_string(value).map_err(|e| e.to_string())?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .map_err(|e| format!("Failed writing to cleanup worker: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("Failed flushing cleanup worker: {e}"))?;

        let mut resp = String::new();
        let n = self
            .stdout
            .read_line(&mut resp)
            .map_err(|e| format!("Failed reading cleanup worker response: {e}"))?;
        if n == 0 {
            let status_hint = match self.child.try_wait() {
                Ok(Some(status)) => format!(" (status: {status})"),
                _ => String::new(),
            };
            tracing::warn!("Local cleanup worker exited unexpectedly{status_hint}");
            return Err(format!("Cleanup worker exited unexpectedly{status_hint}"));
        }
        serde_json::from_str::<serde_json::Value>(&resp)
            .map_err(|e| format!("Invalid cleanup worker JSON: {e}"))
    }

    fn kill_and_wait(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for WorkerProcess {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

#[derive(Clone)]
pub struct LocalCleanupRunner {
    state: Arc<Mutex<Option<WorkerProcess>>>,
    last_used: Arc<Mutex<Option<Instant>>>,
}

impl Default for LocalCleanupRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalCleanupRunner {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(None)),
            last_used: Arc::new(Mutex::new(None)),
        }
    }

    pub fn binary_available() -> bool {
        AppPaths::bundled_cleanup_binary_path().is_some()
    }

    pub fn unload(&self) {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(mut worker) = guard.take() {
                let _ = worker.send_json(&serde_json::json!({ "cmd": "unload" }));
                let _ = worker.send_json(&serde_json::json!({ "cmd": "quit" }));
            }
        }
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(mut worker) = guard.take() {
                let _ = worker.send_json(&serde_json::json!({ "cmd": "quit" }));
                worker.kill_and_wait();
            }
        }
    }

    pub fn maybe_unload_idle(&self, timeout: Option<Duration>) {
        let Some(dur) = timeout else {
            return;
        };
        let expired = self
            .last_used
            .lock()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|t| t.elapsed() >= dur);
        if expired {
            self.unload();
        }
    }

    pub fn clean(
        &self,
        model_path: &Path,
        input: &CleanupInput,
        threads: usize,
        timeout: Duration,
        unload_immediately: bool,
        cancel: &CancelToken,
    ) -> Result<(String, u64), CleanupError> {
        if input.transcript.trim().is_empty() {
            return Ok((String::new(), 0));
        }
        if !supports_scribekey_language(input.language.as_deref(), &input.transcript) {
            return Err(CleanupError::Unavailable(
                "Language not supported by ScribeKey Fast".to_string(),
            ));
        }
        let Some(bin) = AppPaths::bundled_cleanup_binary_path() else {
            return Err(CleanupError::Unavailable(
                "Local cleanup runtime binary not found".to_string(),
            ));
        };
        if !model_path.is_file() {
            return Err(CleanupError::Unavailable(
                "Local cleanup model is not installed".to_string(),
            ));
        }

        let prompt = build_scribekey_prompt(input);
        let max_tokens = ((input.transcript.split_whitespace().count() * 2) + 48).clamp(64, 512);
        let model_path_owned = model_path.to_path_buf();
        let state_arc = Arc::clone(&self.state);
        let last_used_arc = Arc::clone(&self.last_used);

        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("hush-local-cleanup".to_string())
            .spawn(move || {
                let mut guard = match state_arc.lock() {
                    Ok(g) => g,
                    Err(_) => {
                        let _ = tx.send(Err(CleanupError::Unavailable(
                            "Cleanup worker lock poisoned".to_string(),
                        )));
                        return;
                    }
                };
                if guard.is_none() {
                    match WorkerProcess::spawn(&bin) {
                        Ok(w) => *guard = Some(w),
                        Err(e) => {
                            let _ = tx.send(Err(CleanupError::Unavailable(e)));
                            return;
                        }
                    }
                }

                let worker = guard.as_mut().unwrap();
                let req = serde_json::json!({
                    "cmd": "clean",
                    "path": model_path_owned.to_string_lossy(),
                    "prompt": prompt,
                    "max_tokens": max_tokens,
                    "threads": threads,
                });

                let resp = match worker.send_json(&req) {
                    Ok(v) => v,
                    Err(e) => {
                        *guard = None;
                        let _ = tx.send(Err(CleanupError::Unavailable(e)));
                        return;
                    }
                };

                worker.loaded_model = Some(model_path_owned);
                if let Ok(mut lu) = last_used_arc.lock() {
                    *lu = Some(Instant::now());
                }

                if unload_immediately {
                    if let Some(mut w) = guard.take() {
                        let _ = w.send_json(&serde_json::json!({ "cmd": "unload" }));
                        let _ = w.send_json(&serde_json::json!({ "cmd": "quit" }));
                    }
                }

                if resp["ok"].as_bool() == Some(true) {
                    let raw_text = resp["text"].as_str().unwrap_or("");
                    let latency = resp["latency_ms"].as_u64().unwrap_or(0);
                    let cleaned = sanitize_local_cleanup_output(raw_text);
                    if cleaned.is_empty() {
                        let _ = tx.send(Err(CleanupError::Unavailable(
                            "Local cleanup returned empty output".to_string(),
                        )));
                    } else {
                        let _ = tx.send(Ok((cleaned, latency)));
                    }
                } else {
                    let msg = resp["error"]
                        .as_str()
                        .unwrap_or("Local cleanup inference failed")
                        .to_string();
                    let _ = tx.send(Err(CleanupError::Unavailable(msg)));
                }
            })
            .map_err(|e| CleanupError::Unavailable(format!("Failed spawning cleanup thread: {e}")))?;

        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                self.shutdown();
                return Err(CleanupError::Cancelled);
            }
            if Instant::now() >= deadline {
                self.shutdown();
                return Err(CleanupError::Timeout);
            }
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok(res) => return res,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(CleanupError::Unavailable(
                        "Local cleanup worker disconnected".to_string(),
                    ));
                }
            }
        }
    }
}
