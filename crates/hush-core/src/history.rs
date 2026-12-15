use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};

use crate::settings::RecordingRetention;

pub const SAMPLE_RATE_HZ: u32 = 16_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub created_at: String,
    pub duration_ms: u64,
    pub model_name: String,
    pub language: Option<String>,
    pub text: String,
    #[serde(default)]
    pub raw_text: Option<String>,
    pub audio_file: Option<String>,
    #[serde(default)]
    pub audio_exists: bool,
    #[serde(default)]
    pub starred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct HistoryFile {
    entries: Vec<HistoryEntry>,
}

pub struct HistoryStore {
    history_file: PathBuf,
    recordings_dir: PathBuf,
    entries: Vec<HistoryEntry>,
}

pub struct NewDictation<'a> {
    pub pcm_16k: &'a [f32],
    pub duration_ms: u64,
    pub model_name: String,
    pub language: Option<String>,
    pub text: String,
    pub raw_text: Option<String>,
    pub retention: RecordingRetention,
    pub history_limit: usize,
}

impl HistoryStore {
    pub fn load(history_file: PathBuf, recordings_dir: PathBuf) -> Self {
        let mut entries: Vec<HistoryEntry> = fs::read_to_string(&history_file)
            .ok()
            .and_then(|raw| serde_json::from_str::<HistoryFile>(&raw).ok())
            .map(|f| f.entries)
            .unwrap_or_default();

        for entry in &mut entries {
            entry.audio_exists = entry
                .audio_file
                .as_deref()
                .is_some_and(|name| recordings_dir.join(name).is_file());
        }

        Self {
            history_file,
            recordings_dir,
            entries,
        }
    }

    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn latest_text(&self) -> Option<&str> {
        self.entries
            .first()
            .map(|e| e.text.trim())
            .filter(|t| !t.is_empty())
    }

    pub fn get(&self, id: &str) -> Option<&HistoryEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn add_dictation(&mut self, rec: NewDictation<'_>) -> HistoryEntry {
        let now = Utc::now();
        let id = format!("hush-{}", now.timestamp_millis());
        let audio_file = if rec.retention == RecordingRetention::Never || rec.pcm_16k.is_empty() {
            None
        } else {
            let filename = format!("{id}.wav");
            let full_path = self.recordings_dir.join(&filename);
            if write_wav_16k(&full_path, rec.pcm_16k).is_ok() {
                Some(filename)
            } else {
                None
            }
        };
        let audio_exists = audio_file
            .as_deref()
            .is_some_and(|name| self.recordings_dir.join(name).is_file());

        let entry = HistoryEntry {
            id,
            created_at: now.to_rfc3339(),
            duration_ms: rec.duration_ms,
            model_name: rec.model_name,
            language: rec.language,
            text: rec.text,
            raw_text: rec.raw_text,
            audio_file,
            audio_exists,
            starred: false,
        };

        self.entries.insert(0, entry.clone());
        self.apply_retention(rec.history_limit, rec.retention);
        let _ = self.save();
        entry
    }

    pub fn toggle_star(&mut self, id: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.starred = !entry.starred;
            let _ = self.save();
        }
    }

    pub fn update_text(
        &mut self,
        id: &str,
        text: String,
        raw_text: Option<String>,
        model_name: String,
        language: Option<String>,
    ) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.text = text;
            entry.raw_text = raw_text;
            entry.model_name = model_name;
            entry.language = language;
            let _ = self.save();
        }
    }

    pub fn delete_entry(&mut self, id: &str) {
        if let Some(pos) = self.entries.iter().position(|e| e.id == id) {
            let removed = self.entries.remove(pos);
            if let Some(file) = removed.audio_file {
                let _ = fs::remove_file(self.recordings_dir.join(file));
            }
            let _ = self.save();
        }
    }

    pub fn apply_retention(&mut self, history_limit: usize, retention: RecordingRetention) {
        if history_limit > 0 {
            let mut unstarred_seen = 0usize;
            let mut kept = Vec::with_capacity(self.entries.len());
            for entry in self.entries.drain(..) {
                if entry.starred {
                    kept.push(entry);
                } else if unstarred_seen < history_limit {
                    unstarred_seen += 1;
                    kept.push(entry);
                } else if let Some(file) = entry.audio_file {
                    let _ = fs::remove_file(self.recordings_dir.join(file));
                }
            }
            self.entries = kept;
        }

        let max_age = match retention {
            RecordingRetention::Days1 => Some(Duration::days(1)),
            RecordingRetention::Days7 => Some(Duration::days(7)),
            RecordingRetention::Days30 => Some(Duration::days(30)),
            RecordingRetention::PreserveLimit
            | RecordingRetention::Forever
            | RecordingRetention::Never => None,
        };

        let now = Utc::now();
        for entry in &mut self.entries {
            if retention == RecordingRetention::Never && !entry.starred {
                if let Some(file) = entry.audio_file.take() {
                    let _ = fs::remove_file(self.recordings_dir.join(file));
                }
                entry.audio_exists = false;
                continue;
            }
            if let Some(age_limit) = max_age
                && !entry.starred
                && let Ok(parsed) = DateTime::parse_from_rfc3339(&entry.created_at)
                && now.signed_duration_since(parsed.with_timezone(&Utc)) > age_limit
            {
                if let Some(file) = entry.audio_file.take() {
                    let _ = fs::remove_file(self.recordings_dir.join(file));
                }
                entry.audio_exists = false;
            }
            entry.audio_exists = entry
                .audio_file
                .as_deref()
                .is_some_and(|name| self.recordings_dir.join(name).is_file());
        }

        let _ = self.save();
    }

    pub fn audio_path(&self, id: &str) -> Option<PathBuf> {
        let entry = self.get(id)?;
        let file = entry.audio_file.as_deref()?;
        let path = self.recordings_dir.join(file);
        path.is_file().then_some(path)
    }

    pub fn load_pcm_16k(&self, id: &str) -> Result<Vec<f32>, String> {
        let path = self
            .audio_path(id)
            .ok_or_else(|| "Audio file for this entry is no longer available.".to_string())?;
        read_wav_16k(&path)
    }

    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.history_file.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let payload = HistoryFile {
            entries: self.entries.clone(),
        };
        let json = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
        let tmp = self.history_file.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
        if self.history_file.exists() {
            let _ = fs::remove_file(&self.history_file);
        }
        fs::rename(&tmp, &self.history_file).map_err(|e| e.to_string())
    }
}

pub fn write_wav_16k(path: &Path, pcm: &[f32]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let spec = WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE_HZ,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for &sample in pcm {
        let clamped = sample.clamp(-1.0, 1.0);
        let q = (clamped * i16::MAX as f32).round() as i16;
        writer.write_sample(q).map_err(|e| e.to_string())?;
    }
    writer.finalize().map_err(|e| e.to_string())
}

pub fn read_wav_16k(path: &Path) -> Result<Vec<f32>, String> {
    let mut reader = WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    if spec.sample_rate != SAMPLE_RATE_HZ {
        return Err("WAV must be 16 kHz".into());
    }
    let samples: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
        SampleFormat::Int => {
            let scale = if spec.bits_per_sample <= 16 {
                i16::MAX as f32
            } else {
                ((1i64 << (spec.bits_per_sample - 1)) - 1) as f32
            };
            reader
                .samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / scale)
                .collect()
        }
    };
    if spec.channels <= 1 {
        return Ok(samples);
    }
    let ch = spec.channels as usize;
    Ok(samples
        .chunks(ch)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wav_roundtrip_clamps_and_preserves_sample_count() {
        let path = std::env::temp_dir().join(format!("hush-core-wav-{}.wav", std::process::id()));
        write_wav_16k(&path, &[-2., -0.5, 0., 0.5, 2.]).unwrap();
        let samples = read_wav_16k(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(samples.len(), 5);
        assert_eq!(samples[0], -1.);
        assert_eq!(samples[4], 1.);
        assert!((samples[3] - 0.5).abs() < 0.0001);
    }
}
