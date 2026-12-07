use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const GITHUB_REPO: &str = "asterxsk/hush";

static API_BLOCKED_UNTIL_SECS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    Idle,
    Checking,
    Current,
    Available,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesktopRelease {
    pub version: String,
    pub tag: String,
    pub published_at: Option<String>,
    pub notes: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_bytes: u64,
    pub sha256: Option<String>,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateSnapshot {
    pub phase: UpdatePhase,
    pub installed: String,
    pub has_update: bool,
    pub latest: Option<DesktopRelease>,
    pub releases: Vec<DesktopRelease>,
    pub selected_version: Option<String>,
    pub downloading: bool,
    pub progress: f32,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub downloaded_path: Option<String>,
    pub downloaded_version: Option<String>,
    pub message: Option<String>,
}

impl Default for UpdateSnapshot {
    fn default() -> Self {
        Self {
            phase: UpdatePhase::Idle,
            installed: env!("CARGO_PKG_VERSION").to_string(),
            has_update: false,
            latest: None,
            releases: Vec::new(),
            selected_version: None,
            downloading: false,
            progress: 0.0,
            received_bytes: 0,
            total_bytes: 0,
            downloaded_path: None,
            downloaded_version: None,
            message: None,
        }
    }
}

#[derive(Debug)]
pub enum UpdateCheckResult {
    Ok {
        releases: Vec<DesktopRelease>,
        silent_if_current: bool,
    },
    Err {
        message: String,
        silent_if_current: bool,
    },
}

#[derive(Debug, Clone)]
pub enum UpdateDownloadEvent {
    Progress {
        received: u64,
        total: u64,
    },
    Finished {
        version: String,
        path: PathBuf,
    },
    Failed(String),
    Cancelled,
}

pub enum InstallOutcome {
    Launched { should_quit: bool, message: Option<String> },
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: Option<String>,
    draft: Option<bool>,
    prerelease: Option<bool>,
    published_at: Option<String>,
    body: Option<String>,
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    size: Option<u64>,
    digest: Option<String>,
    browser_download_url: String,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopPlatform {
    WindowsX64,
    MacosArm64,
    MacosX64,
    LinuxX64 { prefer_deb: bool },
    LinuxArm64 { prefer_deb: bool },
}

pub fn current_platform() -> DesktopPlatform {
    #[cfg(target_os = "windows")]
    {
        DesktopPlatform::WindowsX64
    }
    #[cfg(target_os = "macos")]
    {
        if cfg!(target_arch = "aarch64") {
            DesktopPlatform::MacosArm64
        } else {
            DesktopPlatform::MacosX64
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let prefer_deb = detect_linux_prefer_deb();
        if cfg!(target_arch = "aarch64") {
            DesktopPlatform::LinuxArm64 { prefer_deb }
        } else {
            DesktopPlatform::LinuxX64 { prefer_deb }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn detect_linux_prefer_deb() -> bool {
    if let Ok(exe) = std::env::current_exe() {
        let s = exe.to_string_lossy();
        if s.starts_with("/usr/") {
            return true;
        }
        if let Ok(home) = std::env::var("HOME")
            && s.starts_with(&format!("{home}/.local/"))
        {
            return false;
        }
    }
    Path::new("/usr/bin/dpkg").is_file()
}

pub fn fetch_releases(installed: &str) -> Result<Vec<DesktopRelease>, String> {
    let platform = current_platform();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let blocked_until = API_BLOCKED_UNTIL_SECS.load(Ordering::Relaxed);
    if blocked_until > now_secs {
        return fetch_atom_releases(installed, platform);
    }

    match fetch_api_releases(installed, platform) {
        Ok(rows) => Ok(rows),
        Err(FetchError::RateLimited(reset_secs)) => {
            let until = reset_secs.unwrap_or(now_secs + 300);
            API_BLOCKED_UNTIL_SECS.store(until, Ordering::Relaxed);
            fetch_atom_releases(installed, platform)
        }
        Err(FetchError::Http(code)) => {
            Err(format!("GitHub answered HTTP {code} while checking. Try again."))
        }
        Err(FetchError::Parse) => {
            Err("The release list came back unreadable. Try again.".to_string())
        }
        Err(FetchError::Network) => {
            Err("Could not reach GitHub. Check your connection and try again.".to_string())
        }
    }
}

enum FetchError {
    RateLimited(Option<u64>),
    Http(u16),
    Parse,
    Network,
}

fn build_agent(timeout_secs: u64) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .build();
    ureq::Agent::new_with_config(config)
}

fn fetch_api_releases(
    installed: &str,
    platform: DesktopPlatform,
) -> Result<Vec<DesktopRelease>, FetchError> {
    let agent = build_agent(20);
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases?per_page=20");
    let mut resp = agent
        .get(&url)
        .header("User-Agent", &format!("Hush-updater/{installed}"))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|_| FetchError::Network)?;

    let status = resp.status().as_u16();
    if status != 200 {
        if status == 403 || status == 429 {
            let reset = resp
                .headers()
                .get("x-ratelimit-reset")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .or_else(|| {
                    resp.headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok())
                        .map(|secs| {
                            SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs()
                                + secs
                        })
                });
            return Err(FetchError::RateLimited(reset));
        }
        return Err(FetchError::Http(status));
    }

    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|_| FetchError::Parse)?;
    parse_github_releases_json(&body, platform).map_err(|_| FetchError::Parse)
}

fn fetch_atom_releases(
    installed: &str,
    platform: DesktopPlatform,
) -> Result<Vec<DesktopRelease>, String> {
    let agent = build_agent(20);
    let url = format!("https://github.com/{GITHUB_REPO}/releases.atom");
    let mut resp = agent
        .get(&url)
        .header("User-Agent", &format!("Hush-updater/{installed}"))
        .call()
        .map_err(|_| "Could not reach GitHub. Check your connection and try again.".to_string())?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!(
            "GitHub answered HTTP {status} while checking. Try again."
        ));
    }
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|_| "The release list came back unreadable. Try again.".to_string())?;
    let rows = parse_atom_releases(&body, GITHUB_REPO, platform);
    if rows.is_empty() {
        return Err("The release list came back unreadable. Try again.".to_string());
    }
    Ok(rows)
}

pub fn parse_github_releases_json(
    body: &str,
    platform: DesktopPlatform,
) -> Result<Vec<DesktopRelease>, serde_json::Error> {
    let raw: Vec<GhRelease> = serde_json::from_str(body)?;
    let mut out = Vec::new();
    for row in raw {
        if row.draft.unwrap_or(false) || row.prerelease.unwrap_or(false) {
            continue;
        }
        let raw_tag = row.tag_name.unwrap_or_default().trim().to_string();
        let version = raw_tag
            .strip_prefix('v')
            .or_else(|| raw_tag.strip_prefix('V'))
            .unwrap_or(&raw_tag)
            .to_string();
        if version.is_empty() {
            continue;
        }
        let html_url = row
            .html_url
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/tag/{raw_tag}"));

        let picked = pick_platform_asset(&row.assets, platform);
        let (asset_name, asset_url, asset_bytes, sha256) = match picked {
            Some(asset) => {
                let sha = asset
                    .digest
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .strip_prefix("sha256:")
                    .unwrap_or_else(|| asset.digest.as_deref().unwrap_or("").trim())
                    .trim();
                (
                    asset.name.clone(),
                    asset.browser_download_url.clone(),
                    asset.size.unwrap_or(0),
                    if sha.is_empty() {
                        None
                    } else {
                        Some(sha.to_string())
                    },
                )
            }
            None => (String::new(), String::new(), 0, None),
        };

        out.push(DesktopRelease {
            version,
            tag: raw_tag,
            published_at: row.published_at.filter(|s| !s.trim().is_empty()),
            notes: row.body.unwrap_or_default().trim().to_string(),
            asset_name,
            asset_url,
            asset_bytes,
            sha256,
            html_url,
        });
    }
    out.sort_by(|a, b| compare_versions(&b.version, &a.version));
    Ok(out)
}

fn pick_platform_asset(assets: &[GhAsset], platform: DesktopPlatform) -> Option<&GhAsset> {
    let find_matching = |pred: &dyn Fn(&str) -> bool| -> Option<&GhAsset> {
        assets.iter().find(|a| pred(&a.name.to_ascii_lowercase()))
    };
    match platform {
        DesktopPlatform::WindowsX64 => {
            find_matching(&|n| n.ends_with(".exe") && n.contains("setup"))
                .or_else(|| find_matching(&|n| n.ends_with(".exe")))
                .or_else(|| find_matching(&|n| n.ends_with(".zip") && n.contains("windows")))
        }
        DesktopPlatform::MacosArm64 => {
            find_matching(&|n| n.ends_with(".pkg") && (n.contains("arm64") || n.contains("aarch64")))
                .or_else(|| {
                    find_matching(&|n| {
                        n.ends_with(".dmg") && (n.contains("arm64") || n.contains("aarch64"))
                    })
                })
        }
        DesktopPlatform::MacosX64 => {
            find_matching(&|n| n.ends_with(".pkg") && (n.contains("x86_64") || n.contains("x64")))
                .or_else(|| {
                    find_matching(&|n| {
                        n.ends_with(".dmg") && (n.contains("x86_64") || n.contains("x64"))
                    })
                })
        }
        DesktopPlatform::LinuxX64 { prefer_deb } => {
            let deb = || {
                find_matching(&|n| {
                    n.ends_with(".deb") && (n.contains("amd64") || n.contains("x86_64"))
                })
            };
            let tar = || {
                find_matching(&|n| {
                    n.ends_with(".tar.gz") && (n.contains("x86_64") || n.contains("amd64"))
                })
            };
            if prefer_deb {
                deb().or_else(tar)
            } else {
                tar().or_else(deb)
            }
        }
        DesktopPlatform::LinuxArm64 { prefer_deb } => {
            let deb = || {
                find_matching(&|n| {
                    n.ends_with(".deb") && (n.contains("arm64") || n.contains("aarch64"))
                })
            };
            let tar = || {
                find_matching(&|n| {
                    n.ends_with(".tar.gz") && (n.contains("aarch64") || n.contains("arm64"))
                })
            };
            if prefer_deb {
                deb().or_else(tar)
            } else {
                tar().or_else(deb)
            }
        }
    }
}

fn fallback_asset_name(version: &str, platform: DesktopPlatform) -> String {
    match platform {
        DesktopPlatform::WindowsX64 => format!("Hush-Setup-{version}.exe"),
        DesktopPlatform::MacosArm64 => format!("Hush-Installer-{version}-macos-arm64.pkg"),
        DesktopPlatform::MacosX64 => format!("Hush-Installer-{version}-macos-x86_64.pkg"),
        DesktopPlatform::LinuxX64 { prefer_deb: true } => format!("hush_{version}_amd64.deb"),
        DesktopPlatform::LinuxX64 { prefer_deb: false } => {
            format!("hush-{version}-linux-x86_64.tar.gz")
        }
        DesktopPlatform::LinuxArm64 { prefer_deb: true } => format!("hush_{version}_arm64.deb"),
        DesktopPlatform::LinuxArm64 { prefer_deb: false } => {
            format!("hush-{version}-linux-aarch64.tar.gz")
        }
    }
}

pub fn parse_atom_releases(
    xml: &str,
    repo: &str,
    platform: DesktopPlatform,
) -> Vec<DesktopRelease> {
    let mut rows = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<entry>") {
        let after_start = &rest[start + "<entry>".len()..];
        let Some(end) = after_start.find("</entry>") else {
            break;
        };
        let entry = &after_start[..end];
        rest = &after_start[end + "</entry>".len()..];

        let href = extract_attr(entry, "<link", "href").unwrap_or_default();
        if !href.contains("/tag/") {
            continue;
        }
        let tag = href
            .rsplit("/tag/")
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '/' || c == '"' || c == ' ')
            .to_string();
        let version = tag
            .strip_prefix('v')
            .or_else(|| tag.strip_prefix('V'))
            .unwrap_or(&tag)
            .to_string();
        if version.is_empty() {
            continue;
        }
        let updated = extract_tag_text(entry, "updated");
        let content = extract_tag_text(entry, "content").unwrap_or_default();
        let asset_name = fallback_asset_name(&version, platform);
        let asset_url =
            format!("https://github.com/{repo}/releases/download/{tag}/{asset_name}");
        let html_url = format!("https://github.com/{repo}/releases/tag/{tag}");
        rows.push(DesktopRelease {
            version,
            tag,
            published_at: updated,
            notes: html_to_plain_text(&content),
            asset_name,
            asset_url,
            asset_bytes: 0,
            sha256: None,
            html_url,
        });
    }
    rows.sort_by(|a, b| compare_versions(&b.version, &a.version));
    rows
}

fn extract_attr(xml: &str, tag_prefix: &str, attr: &str) -> Option<String> {
    let pos = xml.find(tag_prefix)?;
    let slice = &xml[pos..];
    let end = slice.find('>')?;
    let tag_slice = &slice[..end];
    let needle = format!("{attr}=\"");
    let a_pos = tag_slice.find(&needle)?;
    let val_start = &tag_slice[a_pos + needle.len()..];
    let a_end = val_start.find('"')?;
    Some(val_start[..a_end].to_string())
}

fn extract_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = xml.find(&open)?;
    let after = &xml[start + open.len()..];
    let gt = after.find('>')?;
    let content_start = &after[gt + 1..];
    let close = format!("</{tag}>");
    let end = content_start.find(&close)?;
    Some(content_start[..end].trim().to_string())
}

fn html_to_plain_text(html: &str) -> String {
    let decoded = html
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</li>", "\n");
    let mut stripped = String::with_capacity(decoded.len());
    let mut in_tag = false;
    for ch in decoded.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => stripped.push(ch),
            _ => {}
        }
    }
    stripped
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    match (version_parts(a), version_parts(b)) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(l), Some(r)) => l.cmp(&r),
    }
}

pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    compare_versions(candidate, current) == std::cmp::Ordering::Greater
}

fn version_parts(v: &str) -> Option<[u64; 3]> {
    let trimmed = v
        .trim()
        .strip_prefix('v')
        .or_else(|| v.trim().strip_prefix('V'))
        .unwrap_or(v.trim());
    let core = trimmed
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some([major, minor, patch])
}

pub fn download_release(
    release: &DesktopRelease,
    updates_dir: &Path,
    installed: &str,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<UpdateDownloadEvent>,
    wake: &(impl Fn() + Send + Sync),
) {
    if release.asset_url.is_empty() || release.asset_name.is_empty() {
        let _ = tx.send(UpdateDownloadEvent::Failed(
            "No installer is published for this operating system yet.".to_string(),
        ));
        wake();
        return;
    }

    if let Err(err) = fs::create_dir_all(updates_dir) {
        let _ = tx.send(UpdateDownloadEvent::Failed(format!(
            "Could not prepare updates folder: {err}"
        )));
        wake();
        return;
    }

    let safe_name = Path::new(&release.asset_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("hush-update.bin");
    let target = updates_dir.join(safe_name);
    let part = updates_dir.join(format!("{safe_name}.part"));

    // Prune older downloaded installers so cache stays tidy.
    if let Ok(entries) = fs::read_dir(updates_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() && p != target {
                let _ = fs::remove_file(p);
            }
        }
    }

    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build(),
    );

    let resp = match agent
        .get(&release.asset_url)
        .header("User-Agent", &format!("Hush/{installed}"))
        .call()
    {
        Ok(r) => r,
        Err(_) => {
            let _ = tx.send(UpdateDownloadEvent::Failed(
                "The download did not finish. Try again.".to_string(),
            ));
            wake();
            return;
        }
    };

    if resp.status().as_u16() != 200 {
        let _ = tx.send(UpdateDownloadEvent::Failed(format!(
            "GitHub answered HTTP {} while downloading.",
            resp.status().as_u16()
        )));
        wake();
        return;
    }

    let header_len = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let total = if header_len > 0 {
        header_len
    } else {
        release.asset_bytes
    };

    let mut file = match File::create(&part) {
        Ok(f) => f,
        Err(err) => {
            let _ = tx.send(UpdateDownloadEvent::Failed(format!(
                "Could not create download file: {err}"
            )));
            wake();
            return;
        }
    };

    let mut reader = resp.into_body().into_reader();
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    let mut received: u64 = 0;
    let mut last_emit = Instant::now();

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&part);
            let _ = tx.send(UpdateDownloadEvent::Cancelled);
            wake();
            return;
        }
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(err) = file.write_all(&buf[..n]) {
                    drop(file);
                    let _ = fs::remove_file(&part);
                    let _ = tx.send(UpdateDownloadEvent::Failed(format!(
                        "Could not write update file: {err}"
                    )));
                    wake();
                    return;
                }
                hasher.update(&buf[..n]);
                received += n as u64;
                if last_emit.elapsed() >= Duration::from_millis(120) {
                    last_emit = Instant::now();
                    let _ = tx.send(UpdateDownloadEvent::Progress { received, total });
                    wake();
                }
            }
            Err(_) => {
                drop(file);
                let _ = fs::remove_file(&part);
                let _ = tx.send(UpdateDownloadEvent::Failed(
                    "The download did not finish. Try again.".to_string(),
                ));
                wake();
                return;
            }
        }
    }

    if file.flush().is_err() {
        drop(file);
        let _ = fs::remove_file(&part);
        let _ = tx.send(UpdateDownloadEvent::Failed(
            "Could not finish writing update file.".to_string(),
        ));
        wake();
        return;
    }
    drop(file);

    if let Some(expected_sha) = &release.sha256 {
        let actual_sha = format!("{:x}", hasher.finalize());
        if !actual_sha.eq_ignore_ascii_case(expected_sha) {
            let _ = fs::remove_file(&part);
            let _ = tx.send(UpdateDownloadEvent::Failed(
                "The download came through damaged. Try again.".to_string(),
            ));
            wake();
            return;
        }
    } else if !sanity_check_downloaded_file(&part, safe_name) {
        let _ = fs::remove_file(&part);
        let _ = tx.send(UpdateDownloadEvent::Failed(
            "The download came through damaged. Try again.".to_string(),
        ));
        wake();
        return;
    }

    if release.asset_bytes > 0 {
        let actual_len = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if actual_len != release.asset_bytes {
            let _ = fs::remove_file(&part);
            let _ = tx.send(UpdateDownloadEvent::Failed(
                "The download is incomplete. Try again.".to_string(),
            ));
            wake();
            return;
        }
    }

    let _ = fs::remove_file(&target);
    if fs::rename(&part, &target).is_err() {
        let _ = fs::remove_file(&part);
        let _ = tx.send(UpdateDownloadEvent::Failed(
            "Could not save downloaded update.".to_string(),
        ));
        wake();
        return;
    }

    let _ = tx.send(UpdateDownloadEvent::Progress {
        received,
        total: total.max(received),
    });
    let _ = tx.send(UpdateDownloadEvent::Finished {
        version: release.version.clone(),
        path: target,
    });
    wake();
}

fn sanity_check_downloaded_file(path: &Path, filename: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() < 64 {
        return false;
    }
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut head = [0u8; 8];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".exe") {
        head[0] == b'M' && head[1] == b'Z'
    } else if lower.ends_with(".zip") {
        head[0] == 0x50 && head[1] == 0x4B
    } else if lower.ends_with(".pkg") {
        &head[..4] == b"xar!"
    } else if lower.ends_with(".deb") {
        &head[..8] == b"!<arch>\n"
    } else if lower.ends_with(".tar.gz") {
        head[0] == 0x1F && head[1] == 0x8B
    } else {
        meta.len() >= 4096
    }
}

pub fn launch_installer(path: &Path) -> Result<InstallOutcome, String> {
    if !path.is_file() {
        return Err("The download is gone. Download it again.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let lower = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if lower.ends_with(".exe") {
            let wide: Vec<u16> = path
                .as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let verb: Vec<u16> = "open\0".encode_utf16().collect();
            let rc = unsafe {
                windows::Win32::UI::Shell::ShellExecuteW(
                    None,
                    windows::core::PCWSTR(verb.as_ptr()),
                    windows::core::PCWSTR(wide.as_ptr()),
                    windows::core::PCWSTR::null(),
                    windows::core::PCWSTR::null(),
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
                )
            };
            if (rc.0 as isize) <= 32 {
                return Err("Windows could not launch the Hush installer.".to_string());
            }
            return Ok(InstallOutcome::Launched {
                should_quit: false,
                message: Some(
                    "Installer launched. Follow the wizard to finish updating Hush.".to_string(),
                ),
            });
        }
        if let Some(dir) = path.parent() {
            crate::platform_window::open_folder(dir);
        }
        return Ok(InstallOutcome::Launched {
            should_quit: false,
            message: Some("Opened the downloaded update archive in Explorer.".to_string()),
        });
    }

    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Could not open macOS installer: {e}"))?;
        drop(status);
        return Ok(InstallOutcome::Launched {
            should_quit: false,
            message: Some(
                "Installer opened. Follow the macOS Installer to finish updating Hush.".to_string(),
            ),
        });
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let lower = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if lower.ends_with(".tar.gz") {
            let parent = path.parent().unwrap_or_else(|| Path::new("/tmp"));
            let extract_dir = parent.join("extracted");
            let _ = fs::remove_dir_all(&extract_dir);
            fs::create_dir_all(&extract_dir)
                .map_err(|e| format!("Could not prepare extract folder: {e}"))?;
            let status = std::process::Command::new("tar")
                .arg("-xzf")
                .arg(path)
                .arg("-C")
                .arg(&extract_dir)
                .status()
                .map_err(|e| format!("Could not extract update archive: {e}"))?;
            if !status.success() {
                return Err("Failed to extract the downloaded update archive.".to_string());
            }
            let install_sh = fs::read_dir(&extract_dir)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path().join("install.sh"))
                .find(|p| p.is_file());
            if let Some(script) = install_sh {
                let st = std::process::Command::new("sh")
                    .arg(&script)
                    .status()
                    .map_err(|e| format!("Could not run install.sh: {e}"))?;
                if !st.success() {
                    return Err("Update install script failed.".to_string());
                }
                if let Ok(home) = std::env::var("HOME") {
                    let bin = PathBuf::from(home).join(".local/bin/hush");
                    if bin.is_file() {
                        let _ = std::process::Command::new(bin).arg("--show").spawn();
                    }
                }
                return Ok(InstallOutcome::Launched {
                    should_quit: true,
                    message: Some("Update installed. Relaunching Hush…".to_string()),
                });
            }
            crate::platform_window::open_folder(&extract_dir);
            return Ok(InstallOutcome::Launched {
                should_quit: false,
                message: Some("Extracted update archive.".to_string()),
            });
        }

        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Could not open package installer: {e}"))?;
        Ok(InstallOutcome::Launched {
            should_quit: false,
            message: Some(
                "Opened package installer. Follow the prompt to finish updating Hush.".to_string(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer_version("0.1.4", "0.1.3"));
        assert!(is_newer_version("0.10.0", "0.9.9"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(!is_newer_version("0.1.3", "0.1.3"));
        assert!(!is_newer_version("0.1.2", "0.1.3"));
    }

    #[test]
    fn picks_right_asset_per_desktop_os() {
        let json = r#"[
            {
                "tag_name": "v0.1.4",
                "draft": false,
                "prerelease": false,
                "published_at": "2026-12-08T10:00:00Z",
                "body": "Spring animations & built-in updater",
                "assets": [
                    {"name": "Hush-Setup-0.1.4.exe", "size": 100, "digest": "sha256:aaa", "browser_download_url": "https://ex/win.exe"},
                    {"name": "Hush-Installer-0.1.4-macos-arm64.pkg", "size": 200, "digest": "sha256:bbb", "browser_download_url": "https://ex/mac-arm.pkg"},
                    {"name": "Hush-Installer-0.1.4-macos-x86_64.pkg", "size": 201, "browser_download_url": "https://ex/mac-x64.pkg"},
                    {"name": "hush_0.1.4_amd64.deb", "size": 300, "browser_download_url": "https://ex/lin.deb"},
                    {"name": "hush-0.1.4-linux-x86_64.tar.gz", "size": 301, "browser_download_url": "https://ex/lin.tar.gz"},
                    {"name": "hush_0.1.4_arm64.deb", "size": 302, "browser_download_url": "https://ex/lin-arm.deb"},
                    {"name": "hush-0.1.4-linux-aarch64.tar.gz", "size": 303, "browser_download_url": "https://ex/lin-arm.tar.gz"},
                    {"name": "Hush-0.1.4-android.apk", "size": 400, "browser_download_url": "https://ex/app.apk"}
                ]
            }
        ]"#;

        let win = parse_github_releases_json(json, DesktopPlatform::WindowsX64).unwrap();
        assert_eq!(win[0].asset_name, "Hush-Setup-0.1.4.exe");
        assert_eq!(win[0].sha256.as_deref(), Some("aaa"));

        let mac_arm = parse_github_releases_json(json, DesktopPlatform::MacosArm64).unwrap();
        assert_eq!(mac_arm[0].asset_name, "Hush-Installer-0.1.4-macos-arm64.pkg");

        let mac_x64 = parse_github_releases_json(json, DesktopPlatform::MacosX64).unwrap();
        assert_eq!(mac_x64[0].asset_name, "Hush-Installer-0.1.4-macos-x86_64.pkg");

        let lin_deb =
            parse_github_releases_json(json, DesktopPlatform::LinuxX64 { prefer_deb: true })
                .unwrap();
        assert_eq!(lin_deb[0].asset_name, "hush_0.1.4_amd64.deb");

        let lin_tar =
            parse_github_releases_json(json, DesktopPlatform::LinuxX64 { prefer_deb: false })
                .unwrap();
        assert_eq!(lin_tar[0].asset_name, "hush-0.1.4-linux-x86_64.tar.gz");

        let lin_arm =
            parse_github_releases_json(json, DesktopPlatform::LinuxArm64 { prefer_deb: true })
                .unwrap();
        assert_eq!(lin_arm[0].asset_name, "hush_0.1.4_arm64.deb");
    }

    #[test]
    fn parses_atom_feed_fallback() {
        let xml = r#"
            <feed>
              <entry>
                <link rel="alternate" type="text/html" href="https://github.com/asterxsk/hush/releases/tag/v0.1.4"/>
                <updated>2026-12-08T10:00:00Z</updated>
                <content type="html">&lt;p&gt;Spring animations &amp;amp; updater&lt;/p&gt;</content>
              </entry>
            </feed>
        "#;
        let rows = parse_atom_releases(xml, GITHUB_REPO, DesktopPlatform::WindowsX64);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].version, "0.1.4");
        assert_eq!(
            rows[0].asset_url,
            "https://github.com/asterxsk/hush/releases/download/v0.1.4/Hush-Setup-0.1.4.exe"
        );
        assert!(rows[0].notes.contains("Spring animations"));
    }
}
