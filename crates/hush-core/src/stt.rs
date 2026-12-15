use std::io::Cursor;
use std::time::Duration;

use hound::{SampleFormat, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};
use transcribe_engine::CancelToken;

use crate::cleanup::{CleanupError, run_cancellable_blocking};
use crate::history::SAMPLE_RATE_HZ;

pub const GROQ_WHISPER_ENDPOINT: &str = "https://api.groq.com/openai/v1/audio/transcriptions";
pub const GROQ_WHISPER_TRANSLATE_ENDPOINT: &str = "https://api.groq.com/openai/v1/audio/translations";
pub const GROQ_WHISPER_MODEL: &str = "whisper-large-v3-turbo";

pub const GROK_STT_ENDPOINT: &str = "https://api.x.ai/v1/stt";
pub const GROK_STT_MODEL: &str = "grok-voice-transcribe-2.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttProvider {
    Local,
    Groq,
    Grok,
}

impl Default for SttProvider {
    fn default() -> Self {
        Self::Local
    }
}

impl SttProvider {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Local => "Local Model",
            Self::Groq => "Groq Whisper",
            Self::Grok => "Grok STT",
        }
    }

    pub fn model_label(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Groq => GROQ_WHISPER_MODEL,
            Self::Grok => GROK_STT_MODEL,
        }
    }
}

pub fn encode_wav_16k_bytes(pcm: &[f32]) -> Result<Vec<u8>, String> {
    let mut cursor = Cursor::new(Vec::with_capacity(pcm.len() * 2 + 44));
    let spec = WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE_HZ,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    {
        let mut writer = WavWriter::new(&mut cursor, spec).map_err(|e| e.to_string())?;
        for &sample in pcm {
            let clamped = sample.clamp(-1.0, 1.0);
            let q = (clamped * i16::MAX as f32).round() as i16;
            writer.write_sample(q).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
    }
    Ok(cursor.into_inner())
}

fn build_multipart_body(
    boundary: &str,
    fields: &[(&str, String)],
    file_field: &str,
    filename: &str,
    mime: &str,
    bytes: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 1024);
    for (name, val) in fields {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        out.extend_from_slice(val.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    out.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"{file_field}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(bytes);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

pub fn transcribe_cloud(
    provider: SttProvider,
    api_key: &str,
    pcm_16k: &[f32],
    language: &str,
    translate_to_english: bool,
    custom_words: &[String],
    cancel: &CancelToken,
) -> Result<(String, Option<String>, String), CleanupError> {
    let key = api_key.trim().to_string();
    if key.is_empty() {
        return Err(CleanupError::Unauthorized(format!(
            "{} API key is not configured.",
            provider.display_name()
        )));
    }
    if pcm_16k.len() < (SAMPLE_RATE_HZ as usize / 10) {
        return Ok((String::new(), None, provider.model_label().to_string()));
    }

    let wav_bytes =
        encode_wav_16k_bytes(pcm_16k).map_err(|e| CleanupError::Network(e))?;
    let lang = language.trim().to_string();
    let prompt_hint = custom_words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(", ");

    run_cancellable_blocking(cancel, move || {
        let boundary = "----HushMultipartBoundary7f9c2a1e";
        let (url, fields, model_label) = match provider {
            SttProvider::Groq => {
                let mut f = vec![
                    ("model", GROQ_WHISPER_MODEL.to_string()),
                    ("response_format", "verbose_json".to_string()),
                    ("temperature", "0".to_string()),
                ];
                if !translate_to_english && !lang.is_empty() && lang != "auto" {
                    f.push(("language", lang));
                }
                if !prompt_hint.is_empty() {
                    f.push(("prompt", prompt_hint));
                }
                let endpoint = if translate_to_english {
                    GROQ_WHISPER_TRANSLATE_ENDPOINT
                } else {
                    GROQ_WHISPER_ENDPOINT
                };
                (endpoint, f, GROQ_WHISPER_MODEL.to_string())
            }
            SttProvider::Grok => {
                let mut f = vec![
                    ("model", GROK_STT_MODEL.to_string()),
                    ("format", "true".to_string()),
                ];
                if !lang.is_empty() && lang != "auto" {
                    f.push(("language", lang));
                }
                (GROK_STT_ENDPOINT, f, GROK_STT_MODEL.to_string())
            }
            SttProvider::Local => {
                return Err(CleanupError::Unavailable(
                    "Local STT does not use cloud transcription".to_string(),
                ));
            }
        };

        let body = build_multipart_body(
            boundary,
            &fields,
            "file",
            "audio.wav",
            "audio/wav",
            &wav_bytes,
        );

        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(30)))
                .http_status_as_error(false)
                .build(),
        );
        let mut resp = agent
            .post(url)
            .header("Authorization", &format!("Bearer {key}"))
            .header(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send(body.as_slice())
            .map_err(|e| CleanupError::Network(format!("Cloud transcription failed: {e}")))?;

        let status = resp.status().as_u16();
        let text_body = resp.body_mut().read_to_string().unwrap_or_default();
        if status == 401 || status == 403 {
            return Err(CleanupError::Unauthorized(format!(
                "{} API key was rejected (HTTP {status}).",
                provider.display_name()
            )));
        }
        if status == 429 {
            return Err(CleanupError::RateLimited(Duration::from_secs(60)));
        }
        if !(200..300).contains(&status) {
            return Err(CleanupError::Server(
                status,
                text_body.chars().take(180).collect(),
            ));
        }

        let parsed: serde_json::Value = serde_json::from_str(&text_body)
            .map_err(|e| CleanupError::Network(format!("Invalid STT JSON: {e}")))?;
        let text = parsed["text"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();
        let detected_lang = parsed["language"]
            .as_str()
            .map(normalize_language_code)
            .filter(|s| !s.is_empty());
        Ok((text, detected_lang, model_label))
    })
}

fn normalize_language_code(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "english" => "en".to_string(),
        "spanish" => "es".to_string(),
        "french" => "fr".to_string(),
        "german" => "de".to_string(),
        "italian" => "it".to_string(),
        "portuguese" => "pt".to_string(),
        "dutch" => "nl".to_string(),
        "polish" => "pl".to_string(),
        "russian" => "ru".to_string(),
        "ukrainian" => "uk".to_string(),
        "japanese" => "ja".to_string(),
        "chinese" => "zh".to_string(),
        "korean" => "ko".to_string(),
        "hindi" => "hi".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipart_places_option_fields_before_file() {
        let fields = vec![
            ("model", GROK_STT_MODEL.to_string()),
            ("format", "true".to_string()),
        ];
        let body = build_multipart_body("BND", &fields, "file", "a.wav", "audio/wav", b"RIFF");
        let s = String::from_utf8_lossy(&body);
        let model_pos = s.find("name=\"model\"").unwrap();
        let format_pos = s.find("name=\"format\"").unwrap();
        let file_pos = s.find("name=\"file\"").unwrap();
        assert!(model_pos < file_pos);
        assert!(format_pos < file_pos);
    }

    #[test]
    fn wav_encoder_emits_valid_header() {
        let wav = encode_wav_16k_bytes(&[0.0, 0.25, -0.25, 0.5]).unwrap();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
    }
}
