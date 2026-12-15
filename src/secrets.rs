use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

const KEYRING_SERVICE: &str = "com.asterxsk.hush";
pub const KNOWN_SECRET_PROVIDERS: &[&str] = &["groq", "cerebras", "gemini", "grok"];

#[derive(Debug, Clone, Serialize)]
pub struct ApiKeyStatus {
    pub has_key: bool,
    pub masked: Option<String>,
    pub storage: String,
}

#[derive(Debug, Clone)]
pub struct SecretStore {
    fallback_file: PathBuf,
}

impl SecretStore {
    pub fn new(fallback_file: PathBuf) -> Self {
        Self { fallback_file }
    }

    pub fn get_key(&self, provider: &str) -> Option<String> {
        let name = normalize_provider(provider)?;
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, name) {
            if let Ok(secret) = entry.get_password() {
                let trimmed = secret.trim().to_string();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
        self.read_fallback_map()
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn set_key(&self, provider: &str, value: &str) -> Result<String, String> {
        let name = normalize_provider(provider)
            .ok_or_else(|| "Unsupported provider".to_string())?;
        let trimmed = value.trim();
        if trimmed.is_empty() {
            self.delete_key(name)?;
            return Ok("none".to_string());
        }

        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, name)
            && entry.set_password(trimmed).is_ok()
        {
            let _ = self.remove_from_fallback(name);
            return Ok("keychain".to_string());
        }

        let mut map = self.read_fallback_map();
        map.insert(name.to_string(), trimmed.to_string());
        self.write_fallback_map(&map)?;
        Ok("file".to_string())
    }

    pub fn delete_key(&self, provider: &str) -> Result<(), String> {
        let name = normalize_provider(provider)
            .ok_or_else(|| "Unsupported provider".to_string())?;
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, name) {
            let _ = entry.delete_credential();
        }
        self.remove_from_fallback(name)
    }

    pub fn all_statuses(&self) -> HashMap<String, ApiKeyStatus> {
        let fallback = self.read_fallback_map();
        let mut out = HashMap::new();
        for &provider in KNOWN_SECRET_PROVIDERS {
            let keyring_val = keyring::Entry::new(KEYRING_SERVICE, provider)
                .ok()
                .and_then(|e| e.get_password().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            if let Some(secret) = keyring_val {
                out.insert(
                    provider.to_string(),
                    ApiKeyStatus {
                        has_key: true,
                        masked: Some(mask_key(&secret)),
                        storage: "keychain".to_string(),
                    },
                );
            } else if let Some(secret) = fallback.get(provider).filter(|s| !s.trim().is_empty()) {
                out.insert(
                    provider.to_string(),
                    ApiKeyStatus {
                        has_key: true,
                        masked: Some(mask_key(secret)),
                        storage: "file".to_string(),
                    },
                );
            } else {
                out.insert(
                    provider.to_string(),
                    ApiKeyStatus {
                        has_key: false,
                        masked: None,
                        storage: "none".to_string(),
                    },
                );
            }
        }
        out
    }

    fn read_fallback_map(&self) -> HashMap<String, String> {
        fs::read_to_string(&self.fallback_file)
            .ok()
            .and_then(|raw| serde_json::from_str::<HashMap<String, String>>(&raw).ok())
            .unwrap_or_default()
    }

    fn remove_from_fallback(&self, provider: &str) -> Result<(), String> {
        if !self.fallback_file.is_file() {
            return Ok(());
        }
        let mut map = self.read_fallback_map();
        if map.remove(provider).is_some() {
            if map.is_empty() {
                let _ = fs::remove_file(&self.fallback_file);
            } else {
                self.write_fallback_map(&map)?;
            }
        }
        Ok(())
    }

    fn write_fallback_map(&self, map: &HashMap<String, String>) -> Result<(), String> {
        if let Some(parent) = self.fallback_file.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating secrets dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(map)
            .map_err(|e| format!("Failed serializing secrets: {e}"))?;
        let tmp = self.fallback_file.with_extension("json.tmp");
        write_restricted_file(&tmp, json.as_bytes())?;
        if self.fallback_file.exists() {
            let _ = fs::remove_file(&self.fallback_file);
        }
        fs::rename(&tmp, &self.fallback_file)
            .map_err(|e| format!("Failed saving secrets file: {e}"))
    }
}

fn write_restricted_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("Failed creating secrets file: {e}"))?;
        f.write_all(bytes)
            .map_err(|e| format!("Failed writing secrets file: {e}"))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, bytes).map_err(|e| format!("Failed writing secrets file: {e}"))
    }
}

fn normalize_provider(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "groq" => Some("groq"),
        "cerebras" => Some("cerebras"),
        "gemini" | "google" => Some("gemini"),
        "grok" | "xai" => Some("grok"),
        _ => None,
    }
}

pub fn mask_key(secret: &str) -> String {
    let chars: Vec<char> = secret.trim().chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_key_never_reveals_middle() {
        assert_eq!(mask_key("gsk_1234567890abcdef"), "gsk_••••cdef");
        assert_eq!(mask_key("short"), "••••••••");
    }
}
