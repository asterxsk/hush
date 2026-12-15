use std::path::PathBuf;

use directories::BaseDirs;

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub app_data_dir: PathBuf,
    pub default_models_dir: PathBuf,
    pub cleanup_models_dir: PathBuf,
    pub recordings_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub webview_dir: PathBuf,
    pub updates_dir: PathBuf,
    pub settings_file: PathBuf,
    pub history_file: PathBuf,
    pub secrets_fallback_file: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let base = BaseDirs::new();
        let data_dir = base
            .as_ref()
            .map(|b| b.data_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let local_dir = base
            .as_ref()
            .map(|b| b.data_local_dir().to_path_buf())
            .unwrap_or_else(|| data_dir.clone());
        let _cache_dir = base
            .as_ref()
            .map(|b| b.cache_dir().to_path_buf())
            .unwrap_or_else(|| local_dir.clone());

        let app_data_dir = data_dir.join("hush");
        let default_models_dir = app_data_dir.join("models");
        let cleanup_models_dir = app_data_dir.join("cleanup-models");
        let recordings_dir = app_data_dir.join("recordings");

        #[cfg(target_os = "windows")]
        let (logs_dir, webview_dir, updates_dir) = {
            let local_data_dir = local_dir.join("Hush");
            (
                local_data_dir.join("logs"),
                local_data_dir.join("webview").join("app"),
                local_data_dir.join("updates"),
            )
        };

        #[cfg(target_os = "macos")]
        let (logs_dir, webview_dir, updates_dir) = {
            let home_logs = base
                .as_ref()
                .map(|b| b.home_dir().join("Library").join("Logs").join("Hush"))
                .unwrap_or_else(|| local_dir.join("Hush").join("logs"));
            (
                home_logs,
                _cache_dir.join("Hush").join("webview").join("app"),
                _cache_dir.join("Hush").join("updates"),
            )
        };

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let (logs_dir, webview_dir, updates_dir) = {
            (
                local_dir.join("hush").join("logs"),
                _cache_dir.join("hush").join("webview").join("app"),
                _cache_dir.join("hush").join("updates"),
            )
        };

        let settings_file = app_data_dir.join("settings.json");
        let history_file = app_data_dir.join("history.json");
        let secrets_fallback_file = app_data_dir.join("secrets.json");

        Self {
            app_data_dir,
            default_models_dir,
            cleanup_models_dir,
            recordings_dir,
            logs_dir,
            webview_dir,
            updates_dir,
            settings_file,
            history_file,
            secrets_fallback_file,
        }
    }

    pub fn ensure_dirs(&self, configured_models_dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.app_data_dir)?;
        std::fs::create_dir_all(&self.cleanup_models_dir)?;
        std::fs::create_dir_all(&self.recordings_dir)?;
        std::fs::create_dir_all(&self.logs_dir)?;
        std::fs::create_dir_all(&self.webview_dir)?;
        std::fs::create_dir_all(&self.updates_dir)?;
        std::fs::create_dir_all(configured_models_dir)?;
        Ok(())
    }

    pub fn bundled_vad_model_path() -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
        {
            candidates.push(exe_dir.join("models").join("silero-vad-v6.2-F32.gguf"));
            candidates.push(exe_dir.join("silero-vad-v6.2-F32.gguf"));
            // macOS .app bundle: Hush.app/Contents/MacOS/hush -> Contents/Resources/models/
            candidates.push(
                exe_dir
                    .join("..")
                    .join("Resources")
                    .join("models")
                    .join("silero-vad-v6.2-F32.gguf"),
            );
            // Linux FHS layout: /usr/bin/hush -> /usr/share/hush/models/
            candidates.push(
                exe_dir
                    .join("..")
                    .join("share")
                    .join("hush")
                    .join("models")
                    .join("silero-vad-v6.2-F32.gguf"),
            );
        }
        #[cfg(target_os = "linux")]
        candidates.push(PathBuf::from("/usr/share/hush/models/silero-vad-v6.2-F32.gguf"));

        candidates.push(PathBuf::from("assets/models/silero-vad-v6.2-F32.gguf"));
        candidates.into_iter().find(|p| p.is_file())
    }

    pub fn bundled_cleanup_binary_path() -> Option<PathBuf> {
        let bin_name = if cfg!(target_os = "windows") {
            "hush-cleanup.exe"
        } else {
            "hush-cleanup"
        };
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
        {
            candidates.push(exe_dir.join(bin_name));
            candidates.push(exe_dir.join("..").join("Resources").join(bin_name));
            candidates.push(exe_dir.join("..").join("libexec").join("hush").join(bin_name));
        }
        #[cfg(target_os = "linux")]
        {
            candidates.push(PathBuf::from("/usr/libexec/hush/hush-cleanup"));
            candidates.push(PathBuf::from("/usr/lib/hush/hush-cleanup"));
        }
        candidates.push(PathBuf::from("target/native/cleanup-win-build").join(bin_name));
        candidates.push(PathBuf::from("target/native/cleanup-build").join(bin_name));
        candidates.into_iter().find(|p| p.is_file())
    }
}
