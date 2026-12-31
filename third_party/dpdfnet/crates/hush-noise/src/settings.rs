// Adapted from dpdfnet-denoiser for Hush.
//! User settings (%APPDATA%\hush\noise.json).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct MicSettings {
    pub enabled: bool,
    pub mix: f32,
}

impl Default for MicSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            mix: 1.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub configured: bool,
    /// Master switch: off stops the engine, every microphone passes through untouched.
    pub enabled: bool,
    /// Strength for microphones without their own entry yet.
    pub mix: f32,
    /// "dpdfnet2" (light) or "dpdfnet8" (quality)
    pub model: String,
    /// Per microphone, keyed by endpoint id "{guid}" in lower case.
    pub mics: std::collections::BTreeMap<String, MicSettings>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            configured: false,
            enabled: true,
            mix: 1.0,
            model: "dpdfnet2".into(),
            mics: Default::default(),
        }
    }
}

impl Settings {
    pub fn mic(&self, id: &str) -> MicSettings {
        self.mics.get(id).cloned().unwrap_or(MicSettings {
            enabled: true,
            mix: self.mix,
        })
    }
    pub fn mic_mut(&mut self, id: &str) -> &mut MicSettings {
        let d = MicSettings {
            enabled: true,
            mix: self.mix,
        };
        self.mics.entry(id.to_lowercase()).or_insert(d)
    }
}

fn path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("hush").join("noise.json")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        let p = path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, p)
    }
}
