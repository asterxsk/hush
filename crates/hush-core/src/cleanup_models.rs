use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::cleanup::{CleanupInput, CleanupStyle, CleanupTone, strip_unwanted_asterisks};
use crate::models::DownloadProgress;

pub const RECOMMENDED_CLEANUP_MODEL_FILENAME: &str = "scribekey-cleanup-fast-350m-v1.1-Q8_0.gguf";
pub const RECOMMENDED_CLEANUP_MODEL_DISPLAY: &str = "ScribeKey Fast (350M)";
pub const RECOMMENDED_CLEANUP_MODEL_PUBLISHER: &str = "ScribeKey";
pub const RECOMMENDED_CLEANUP_MODEL_URL: &str = "https://huggingface.co/scribekey/scribekey-cleanup-fast-GGUF/resolve/main/scribekey-cleanup-fast-350m-v1.1-Q8_0.gguf";
pub const RECOMMENDED_CLEANUP_MODEL_BYTES: u64 = 379_219_904;
pub const RECOMMENDED_CLEANUP_MODEL_SHA256: &str = "2dfd7463ae0a8ca7dd2e4abebeed9cc77a584569b9c99dc9e68ad85f1399b55a";
pub const RECOMMENDED_CLEANUP_MODEL_LICENSE: &str = "LFM Open License v1.0";

#[derive(Debug, Clone, Serialize)]
pub struct CleanupModelInfo {
    pub filename: String,
    pub display_name: String,
    pub publisher: String,
    pub license: String,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub installed: bool,
    pub path: Option<String>,
}

pub fn recommended_cleanup_model_info(cleanup_models_dir: &Path) -> CleanupModelInfo {
    let candidate = cleanup_models_dir.join(RECOMMENDED_CLEANUP_MODEL_FILENAME);
    let installed = candidate.is_file()
        && fs::metadata(&candidate)
            .map(|m| m.len() >= 1024)
            .unwrap_or(false);
    CleanupModelInfo {
        filename: RECOMMENDED_CLEANUP_MODEL_FILENAME.to_string(),
        display_name: RECOMMENDED_CLEANUP_MODEL_DISPLAY.to_string(),
        publisher: RECOMMENDED_CLEANUP_MODEL_PUBLISHER.to_string(),
        license: RECOMMENDED_CLEANUP_MODEL_LICENSE.to_string(),
        url: RECOMMENDED_CLEANUP_MODEL_URL.to_string(),
        size_bytes: RECOMMENDED_CLEANUP_MODEL_BYTES,
        sha256: RECOMMENDED_CLEANUP_MODEL_SHA256.to_string(),
        installed,
        path: installed.then(|| candidate.display().to_string()),
    }
}

pub fn resolve_cleanup_model_path(cleanup_models_dir: &Path, selected: Option<&str>) -> Option<PathBuf> {
    if let Some(name) = selected {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            let direct = PathBuf::from(trimmed);
            if direct.is_file() {
                return Some(direct);
            }
            let in_dir = cleanup_models_dir.join(trimmed);
            if in_dir.is_file() {
                return Some(in_dir);
            }
        }
    }
    let rec = cleanup_models_dir.join(RECOMMENDED_CLEANUP_MODEL_FILENAME);
    rec.is_file().then_some(rec)
}

pub fn is_email_app(app_name: Option<&str>) -> bool {
    let Some(name) = app_name else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    ["mail", "outlook", "thunderbird", "gmail", "superhuman", "spark", "protonmail", "postbox"]
        .iter()
        .any(|needle| lower.contains(needle))
}

pub fn looks_like_enumeration(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let markers = [
        "first ",
        "second ",
        "third ",
        "number one",
        "number two",
        "step one",
        "step two",
        "bullet",
        "to buy ",
        "need to buy ",
        "groceries",
        "items:",
        "list:",
    ];
    markers.iter().any(|m| lower.contains(m))
}

pub fn build_scribekey_prompt(input: &CleanupInput) -> String {
    let email = is_email_app(input.app_name.as_deref());
    let context = if email { "email" } else { "general" };
    let transcript = input.transcript.trim();

    match input.style {
        CleanupStyle::Preserve => {
            let structure = if looks_like_enumeration(transcript) {
                "lists"
            } else {
                "prose"
            };
            format!(
                "<|startoftext|>### Input:\n[Styling: preserve] [Structure: {structure}] [Context: {context}] [Instructions: Quality-of-life cleanup: remove fillers, repeated words, and false starts; resolve spoken self-corrections like \"scratch that\" to the intended replacement; format enumerated items like \"number one, number two, number three\" as a clean numbered or hyphenated list; fix voice-model errors, punctuation, and minor grammar while keeping the speaker's original phrasing, tone, and formality intact. Never output asterisks.]\n{transcript}\n\n### Output:\n"
            )
        }
        CleanupStyle::Custom => {
            let custom = input
                .custom_prompt
                .as_deref()
                .map(str::trim)
                .unwrap_or("");
            let styling = match input.tone {
                CleanupTone::Casual => "casual",
                CleanupTone::Formal => "formal",
                CleanupTone::Neutral => {
                    if email {
                        "semi-formal"
                    } else {
                        "semi-casual"
                    }
                }
            };
            let structure = if looks_like_enumeration(transcript) {
                "lists"
            } else {
                "prose"
            };
            if custom.is_empty() {
                format!(
                    "<|startoftext|>### Input:\n[Styling: preserve] [Structure: {structure}] [Context: {context}] [Instructions: Quality-of-life cleanup: remove fillers, repeated words, and false starts; resolve spoken self-corrections like \"scratch that\" to the intended replacement; format enumerated items like \"number one, number two, number three\" as a clean numbered or hyphenated list; fix voice-model errors, punctuation, and minor grammar while keeping the speaker's original phrasing, tone, and formality intact. Never output asterisks.]\n{transcript}\n\n### Output:\n"
                )
            } else {
                let single_line = custom
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                format!(
                    "<|startoftext|>### Input:\n[Styling: {styling}] [Structure: {structure}] [Context: {context}] [Instructions: {single_line} Never output asterisks or Markdown formatting.]\n{transcript}\n\n### Output:\n"
                )
            }
        }
    }
}

pub fn sanitize_local_cleanup_output(raw_output: &str) -> String {
    let mut text = raw_output.trim().to_string();
    if let Some(pos) = text.find("###") {
        text.truncate(pos);
    }
    if let Some(pos) = text.find("<|im_end|>") {
        text.truncate(pos);
    }
    text = text.trim().to_string();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text[1..text.len() - 1].trim().to_string();
    }
    strip_unwanted_asterisks(&text)
}

pub fn supports_scribekey_language(language: Option<&str>, transcript: &str) -> bool {
    if let Some(lang) = language {
        let code = lang.trim().to_ascii_lowercase();
        if !code.is_empty() && code != "auto" {
            return code == "en" || code.starts_with("en-");
        }
    }
    let mut letters = 0usize;
    let mut ascii_letters = 0usize;
    for ch in transcript.chars() {
        if ch.is_alphabetic() {
            letters += 1;
            if ch.is_ascii_alphabetic() {
                ascii_letters += 1;
            }
        }
    }
    letters == 0 || (ascii_letters * 100 / letters) >= 85
}

pub fn download_recommended_cleanup_model(
    cleanup_models_dir: PathBuf,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(DownloadProgress),
) {
    if let Err(err) = fs::create_dir_all(&cleanup_models_dir) {
        on_progress(DownloadProgress::Done(Err(format!(
            "Could not create cleanup models folder: {err}"
        ))));
        return;
    }

    let final_path = cleanup_models_dir.join(RECOMMENDED_CLEANUP_MODEL_FILENAME);
    let part_path = cleanup_models_dir.join(format!("{RECOMMENDED_CLEANUP_MODEL_FILENAME}.part"));
    let _ = fs::remove_file(&part_path);

    on_progress(DownloadProgress::Tick {
        received: 0,
        total: RECOMMENDED_CLEANUP_MODEL_BYTES,
        bytes_per_sec: 0,
        stage: "Connecting to Hugging Face…".to_string(),
    });

    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .build(),
    );

    let response = match agent
        .get(RECOMMENDED_CLEANUP_MODEL_URL)
        .header("User-Agent", "Hush/0.2")
        .call()
    {
        Ok(r) => r,
        Err(err) => {
            on_progress(DownloadProgress::Done(Err(format!(
                "Download request failed: {err}"
            ))));
            return;
        }
    };

    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(RECOMMENDED_CLEANUP_MODEL_BYTES);

    let mut reader = response.into_body().into_reader();
    let mut file = match File::create(&part_path) {
        Ok(f) => f,
        Err(err) => {
            on_progress(DownloadProgress::Done(Err(format!(
                "Could not create temp cleanup model file: {err}"
            ))));
            return;
        }
    };

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut received: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            on_progress(DownloadProgress::Done(Err("Download cancelled.".to_string())));
            return;
        }

        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(err) = file.write_all(&buf[..n]) {
                    drop(file);
                    let _ = fs::remove_file(&part_path);
                    on_progress(DownloadProgress::Done(Err(format!(
                        "Failed writing cleanup model: {err}"
                    ))));
                    return;
                }
                hasher.update(&buf[..n]);
                received += n as u64;
                if last_emit.elapsed() >= Duration::from_millis(120) {
                    let secs = started.elapsed().as_secs_f64().max(0.05);
                    on_progress(DownloadProgress::Tick {
                        received,
                        total,
                        bytes_per_sec: (received as f64 / secs) as u64,
                        stage: "Downloading ScribeKey Fast".to_string(),
                    });
                    last_emit = Instant::now();
                }
            }
            Err(err) => {
                drop(file);
                let _ = fs::remove_file(&part_path);
                on_progress(DownloadProgress::Done(Err(format!(
                    "Download interrupted: {err}"
                ))));
                return;
            }
        }
    }

    if let Err(err) = file.flush() {
        drop(file);
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed flushing cleanup model: {err}"
        ))));
        return;
    }
    drop(file);

    on_progress(DownloadProgress::Tick {
        received,
        total,
        bytes_per_sec: 0,
        stage: "Verifying SHA-256".to_string(),
    });

    let digest = format!("{:x}", hasher.finalize());
    if !digest.eq_ignore_ascii_case(RECOMMENDED_CLEANUP_MODEL_SHA256) {
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "SHA-256 mismatch (expected {RECOMMENDED_CLEANUP_MODEL_SHA256}, got {digest})."
        ))));
        return;
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    if let Err(err) = fs::rename(&part_path, &final_path) {
        let _ = fs::remove_file(&part_path);
        on_progress(DownloadProgress::Done(Err(format!(
            "Failed finalizing cleanup model: {err}"
        ))));
        return;
    }

    on_progress(DownloadProgress::Done(Ok(final_path)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scribekey_prompt_maps_styles_and_context() {
        let input = CleanupInput {
            transcript: "um meet at tuesday no sorry wednesday at five".to_string(),
            app_name: Some("Outlook".to_string()),
            field_text: None,
            language: Some("en".to_string()),
            tone: CleanupTone::Neutral,
            style: CleanupStyle::Preserve,
            custom_prompt: None,
        };
        let preserve_prompt = build_scribekey_prompt(&input);
        assert!(preserve_prompt.starts_with("<|startoftext|>### Input:\n[Styling: preserve] [Structure: prose] [Context: email]"));
        assert!(preserve_prompt.contains("scratch that"));
        assert!(preserve_prompt.contains("original phrasing, tone, and formality"));
        assert!(preserve_prompt.ends_with("\n\n### Output:\n"));

        let custom = CleanupInput {
            style: CleanupStyle::Custom,
            custom_prompt: Some("Keep acronyms uppercase.".to_string()),
            ..input
        };
        let custom_prompt = build_scribekey_prompt(&custom);
        assert!(custom_prompt.contains("Keep acronyms uppercase."));
        assert!(custom_prompt.contains("Never output asterisks"));
    }

    #[test]
    fn local_cleanup_sanitizer_strips_asterisks() {
        assert_eq!(
            sanitize_local_cleanup_output("* First point\n* **Second** point###"),
            "- First point\n- Second point"
        );
    }

    #[test]
    fn scribekey_language_gate_filters_non_english() {
        assert!(supports_scribekey_language(Some("en"), "hello world"));
        assert!(supports_scribekey_language(Some("auto"), "hello world"));
        assert!(!supports_scribekey_language(Some("es"), "hola mundo"));
        assert!(!supports_scribekey_language(None, "こんにちは世界"));
    }
}
