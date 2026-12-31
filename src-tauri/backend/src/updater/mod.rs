pub mod http;
pub mod replace;
pub mod zip;

use crate::desktop_store::DataDirs;
use http::{
    validate_download_url, validate_release_url, DownloadOptions, HttpGetOptions, LoopbackOrigin,
};
use replace::{spawn_detached_replacer, validate_staged_payload, PortableReplacePlan};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_RELEASE_API_URL: &str =
    "https://api.github.com/repos/AsphyxiaChoke/Forkline/releases/latest";
pub const DEFAULT_RELEASE_LATEST_URL: &str =
    "https://github.com/AsphyxiaChoke/Forkline/releases/latest";
pub const DEFAULT_RELEASE_PAGE_URL: &str =
    "https://github.com/AsphyxiaChoke/Forkline/releases";
pub const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
pub const DEFAULT_METADATA_TIMEOUT_MS: i32 = 8_000;
pub const DEFAULT_DOWNLOAD_TIMEOUT_MS: i32 = 30_000;
pub const INSTALL_TOTAL_STEPS: u32 = 4;

const MAX_RELEASE_JSON_BYTES: usize = 512 * 1024;
const MAX_SHA256_FILE_BYTES: usize = 16 * 1024;
const MAX_PORTABLE_ZIP_BYTES: u64 = 256 * 1024 * 1024;
const PORTABLE_UPDATE_RESULT_FILE: &str = "portable-update-result.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: String,
}

/// 严格对齐 `app-update.js` 的 SemVer 解析（允许前缀 `v`、预发布 `-...`、忽略 `+build`）。
pub fn parse_version(value: &str) -> Option<SemVer> {
    let trimmed = value.trim();
    let without_v = trimmed.strip_prefix('v').unwrap_or(trimmed);
    let (without_build, build) = match without_v.split_once('+') {
        Some((head, b)) => (head, Some(b)),
        None => (without_v, None),
    };
    if let Some(b) = build {
        if b.is_empty()
            || !b
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
        {
            return None;
        }
    }
    let (core, prerelease) = match without_build.split_once('-') {
        Some((c, pre)) => (c, Some(pre)),
        None => (without_build, None),
    };
    if let Some(pre) = prerelease {
        if pre.is_empty()
            || !pre
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
        {
            return None;
        }
    }

    let mut parts = core.split('.');
    let major_str = parts.next()?;
    let minor_str = parts.next()?;
    let patch_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if [major_str, minor_str, patch_str]
        .iter()
        .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(SemVer {
        major: major_str.parse().ok()?,
        minor: minor_str.parse().ok()?,
        patch: patch_str.parse().ok()?,
        prerelease: prerelease.unwrap_or("").to_owned(),
    })
}

pub fn normalize_version(value: &str) -> String {
    let Some(parsed) = parse_version(value) else {
        return String::new();
    };
    if parsed.prerelease.is_empty() {
        format!("{}.{}.{}", parsed.major, parsed.minor, parsed.patch)
    } else {
        format!(
            "{}.{}.{}-{}",
            parsed.major, parsed.minor, parsed.patch, parsed.prerelease
        )
    }
}

fn compare_prerelease_segment(a: &str, b: &str) -> Ordering {
    let a_num = !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit());
    let b_num = !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit());
    match (a_num, b_num) {
        (true, true) => match (a.parse::<u128>(), b.parse::<u128>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
        },
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => compare_numeric_aware_str(a, b),
    }
}

fn compare_numeric_aware_str(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut ai = 0usize;
    let mut bi = 0usize;
    while ai < ab.len() && bi < bb.len() {
        if ab[ai].is_ascii_digit() && bb[bi].is_ascii_digit() {
            let a_start = ai;
            while ai < ab.len() && ab[ai].is_ascii_digit() {
                ai += 1;
            }
            let b_start = bi;
            while bi < bb.len() && bb[bi].is_ascii_digit() {
                bi += 1;
            }
            let a_digits = &a[a_start..ai];
            let b_digits = &b[b_start..bi];
            let ord = match (a_digits.parse::<u128>(), b_digits.parse::<u128>()) {
                (Ok(x), Ok(y)) => x.cmp(&y),
                _ => a_digits.len().cmp(&b_digits.len()).then_with(|| a_digits.cmp(b_digits)),
            };
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ac = ab[ai].to_ascii_lowercase();
            let bc = bb[bi].to_ascii_lowercase();
            let ord = ac.cmp(&bc).then_with(|| ab[ai].cmp(&bb[bi]));
            if ord != Ordering::Equal {
                return ord;
            }
            ai += 1;
            bi += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

/// 比较两个 SemVer 字符串：正式版高于同号预发布版；非法版本返回 `Ordering::Equal`（对齐 `app-update.js`）。
pub fn compare_versions(left: &str, right: &str) -> Ordering {
    let (Some(a), Some(b)) = (parse_version(left), parse_version(right)) else {
        return Ordering::Equal;
    };
    let core = a
        .major
        .cmp(&b.major)
        .then_with(|| a.minor.cmp(&b.minor))
        .then_with(|| a.patch.cmp(&b.patch));
    if core != Ordering::Equal {
        return core;
    }
    match (a.prerelease.is_empty(), b.prerelease.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            let mut a_parts = a.prerelease.split('.');
            let mut b_parts = b.prerelease.split('.');
            loop {
                match (a_parts.next(), b_parts.next()) {
                    (Some(ap), Some(bp)) => {
                        let ord = compare_prerelease_segment(ap, bp);
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    (Some(_), None) => return Ordering::Greater,
                    (None, Some(_)) => return Ordering::Less,
                    (None, None) => return Ordering::Equal,
                }
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubReleaseAsset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRelease {
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableAssetPair {
    pub zip_name: String,
    pub zip_url: String,
    pub zip_size: u64,
    pub zip_digest: Option<String>,
    pub sha256_name: String,
    pub sha256_url: String,
}

fn parse_github_digest(digest: Option<&str>) -> Option<String> {
    let raw = digest?.trim();
    let hex = raw
        .strip_prefix("sha256:")
        .or_else(|| raw.strip_prefix("SHA256:"))?;
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

/// 解析 `.sha256` 文件内容：支持 `<64-hex>  <filename>`、`<64-hex> *<filename>` 或裸 64 位 hex。
pub fn parse_sha256_file(content: &str, expected_filename: Option<&str>) -> Result<String, String> {
    let cleaned = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let line = cleaned
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or_else(|| "SHA-256 校验文件内容为空。".to_owned())?;

    let mut tokens = line.split_whitespace();
    let raw_hash = tokens
        .next()
        .ok_or_else(|| "SHA-256 校验文件缺少摘要值。".to_owned())?;
    let hash_hex = raw_hash
        .strip_prefix("sha256:")
        .or_else(|| raw_hash.strip_prefix("SHA256:"))
        .unwrap_or(raw_hash);
    if hash_hex.len() != 64 || !hash_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("SHA-256 校验文件格式不合法（不是 64 位十六进制摘要）。".into());
    }

    if let Some(expected_name) = expected_filename {
        let rest_start = raw_hash.len();
        let rest = line.get(rest_start..).unwrap_or("").trim();
        if !rest.is_empty() {
            let file_token = rest.trim_start_matches('*').trim();
            let base = file_token
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(file_token);
            if !base.eq_ignore_ascii_case(expected_name) {
                return Err(format!(
                    "SHA-256 校验文件中的文件名（{base}）与压缩包（{expected_name}）不匹配。"
                ));
            }
        }
    }

    Ok(hash_hex.to_ascii_lowercase())
}

/// 从 Release 资产列表中匹配 Rust 便携 ZIP（优先 `rust-portable.zip`，兼容 `rust-preview.zip`）及同名 `.sha256`。
pub fn select_portable_assets(
    release: &GitHubRelease,
    target_version: &str,
    loopback: Option<&LoopbackOrigin>,
) -> Option<PortableAssetPair> {
    if release.draft || release.prerelease {
        return None;
    }
    let normalized = normalize_version(target_version);
    if normalized.is_empty() || normalized.contains('-') {
        return None;
    }
    let candidates = [
        format!("Forkline-v{normalized}-windows-x64-rust-portable.zip"),
        format!("Forkline-v{normalized}-windows-x64-rust-preview.zip"),
    ];

    for candidate in &candidates {
        let Some(zip_asset) = release.assets.iter().find(|asset| {
            asset.name.eq_ignore_ascii_case(candidate)
                && (asset.state.is_empty() || asset.state.eq_ignore_ascii_case("uploaded"))
        }) else {
            continue;
        };
        let sha_name = format!("{}.sha256", zip_asset.name);
        let Some(sha_asset) = release.assets.iter().find(|asset| {
            asset.name.eq_ignore_ascii_case(&sha_name)
                && (asset.state.is_empty() || asset.state.eq_ignore_ascii_case("uploaded"))
        }) else {
            continue;
        };

        if validate_download_url(&zip_asset.browser_download_url, loopback).is_err()
            || validate_download_url(&sha_asset.browser_download_url, loopback).is_err()
        {
            continue;
        }

        return Some(PortableAssetPair {
            zip_name: zip_asset.name.clone(),
            zip_url: zip_asset.browser_download_url.clone(),
            zip_size: zip_asset.size,
            zip_digest: parse_github_digest(zip_asset.digest.as_deref()),
            sha256_name: sha_asset.name.clone(),
            sha256_url: sha_asset.browser_download_url.clone(),
        });
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallerUpdateState {
    pub supported: bool,
    pub status: String,
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub release_name: String,
    pub published_at: String,
    pub url: String,
    pub install_supported: bool,
    pub install_mode: String,
    pub portable_asset_ready: bool,
    pub download_action: String,
    pub last_result: Option<Value>,
    pub installing: bool,
    pub install_state: String,
    pub install_message: String,
    pub install_step: u32,
    pub install_total: u32,
    pub download_percent: u32,
    pub install_error: String,
}

#[derive(Debug, Clone)]
pub struct UpdaterConfig {
    pub current_version: String,
    pub data_dir: PathBuf,
    pub exe_path: Option<PathBuf>,
    pub portable: bool,
    pub release_api_url: String,
    pub release_latest_url: String,
    pub cache_ttl: Duration,
    pub metadata_timeout_ms: i32,
    pub download_timeout_ms: i32,
    pub loopback: Option<LoopbackOrigin>,
}

impl UpdaterConfig {
    pub fn from_runtime(data_dirs: &DataDirs, exe_path: Option<PathBuf>, pkg_version: &str) -> Self {
        let env_version = std::env::var("FORKLINE_APP_VERSION")
            .ok()
            .map(|v| normalize_version(&v))
            .filter(|v| !v.is_empty());
        let current_version = env_version.unwrap_or_else(|| normalize_version(pkg_version));

        let release_api_url = std::env::var("FORKLINE_RELEASE_API_URL")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_RELEASE_API_URL.to_owned());

        let release_latest_url = std::env::var("FORKLINE_RELEASE_LATEST_URL")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_RELEASE_LATEST_URL.to_owned());

        let loopback = LoopbackOrigin::from_url_str(&release_api_url)
            .or_else(|| LoopbackOrigin::from_url_str(&release_latest_url));

        Self {
            current_version,
            data_dir: data_dirs.data_dir.clone(),
            exe_path,
            portable: data_dirs.portable,
            release_api_url,
            release_latest_url,
            cache_ttl: DEFAULT_CACHE_TTL,
            metadata_timeout_ms: DEFAULT_METADATA_TIMEOUT_MS,
            download_timeout_ms: DEFAULT_DOWNLOAD_TIMEOUT_MS,
            loopback,
        }
    }
}

#[derive(Debug, Clone)]
struct CachedRelease {
    fetched_at: Instant,
    release: GitHubRelease,
    portable_assets: Option<PortableAssetPair>,
}

pub enum InstallActionResult {
    OpenedReleasePage(InstallerUpdateState),
    PreparedPortableReplace {
        state: InstallerUpdateState,
        apply_file: PathBuf,
        cancel_file: PathBuf,
    },
}

struct InstallFlagGuard<'a>(&'a AtomicBool);

impl Drop for InstallFlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, AtomicOrdering::Release);
    }
}

pub struct UpdateManager {
    config: UpdaterConfig,
    state: Mutex<InstallerUpdateState>,
    cache: Mutex<Option<CachedRelease>>,
    installing_flag: AtomicBool,
    cancel_flag: Arc<AtomicBool>,
}

impl UpdateManager {
    pub fn new(config: UpdaterConfig) -> Self {
        let last_result = Self::peek_error_result(&config.data_dir);
        let install_mode = if config.portable { "portable" } else { "nsis" }.to_owned();
        let initial = InstallerUpdateState {
            supported: true,
            status: "loading".to_owned(),
            current_version: config.current_version.clone(),
            latest_version: String::new(),
            tag_name: String::new(),
            release_name: String::new(),
            published_at: String::new(),
            url: String::new(),
            install_supported: false,
            install_mode,
            portable_asset_ready: false,
            download_action: String::new(),
            last_result,
            installing: false,
            install_state: String::new(),
            install_message: String::new(),
            install_step: 0,
            install_total: INSTALL_TOTAL_STEPS,
            download_percent: 0,
            install_error: String::new(),
        };
        Self {
            config,
            state: Mutex::new(initial),
            cache: Mutex::new(None),
            installing_flag: AtomicBool::new(false),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn from_runtime(data_dirs: &DataDirs, exe_path: Option<PathBuf>, pkg_version: &str) -> Self {
        Self::new(UpdaterConfig::from_runtime(data_dirs, exe_path, pkg_version))
    }

    fn user_agent(&self) -> String {
        if self.config.current_version.is_empty() {
            "Forkline/0.0.0".to_owned()
        } else {
            format!("Forkline/{}", self.config.current_version)
        }
    }

    fn result_file_path(data_dir: &Path) -> PathBuf {
        data_dir.join(PORTABLE_UPDATE_RESULT_FILE)
    }

    fn peek_error_result(data_dir: &Path) -> Option<Value> {
        let raw = fs::read(Self::result_file_path(data_dir)).ok()?;
        let parsed: Value = serde_json::from_slice(&raw).ok()?;
        if parsed.get("state").and_then(Value::as_str) == Some("error") {
            Some(parsed)
        } else {
            None
        }
    }

    pub fn read_update_result(&self, consume: bool) -> Value {
        let path = Self::result_file_path(&self.config.data_dir);
        let Ok(raw) = fs::read(&path) else {
            return json!({ "state": "idle" });
        };
        let parsed = serde_json::from_slice::<Value>(&raw)
            .ok()
            .filter(Value::is_object);
        if consume {
            let _ = fs::remove_file(&path);
        }
        parsed.unwrap_or_else(|| json!({ "state": "idle" }))
    }

    pub fn get_state(&self) -> InstallerUpdateState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn cancel_active(&self) {
        self.cancel_flag.store(true, AtomicOrdering::Release);
    }

    pub fn record_apply_failure<E>(&self, error: &str, mut on_state: E) -> InstallerUpdateState
    where
        E: FnMut(&InstallerUpdateState),
    {
        self.update_state(
            |s| {
                s.installing = false;
                s.install_state = "error".to_owned();
                s.install_message.clear();
                s.install_error = error.to_owned();
            },
            &mut on_state,
        )
    }

    fn update_state<F, E>(&self, mutator: F, on_state: &mut E) -> InstallerUpdateState
    where
        F: FnOnce(&mut InstallerUpdateState),
        E: FnMut(&InstallerUpdateState),
    {
        let snapshot = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            mutator(&mut guard);
            guard.clone()
        };
        on_state(&snapshot);
        snapshot
    }

    fn fetch_latest_release(&self) -> Result<GitHubRelease, String> {
        let ua = self.user_agent();
        let loopback = self.config.loopback.as_ref();
        let api_headers = [
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", "2022-11-28"),
        ];

        let api_result = http::get_bytes(
            &self.config.release_api_url,
            &HttpGetOptions {
                user_agent: &ua,
                headers: &api_headers,
                timeout_ms: self.config.metadata_timeout_ms,
                max_bytes: MAX_RELEASE_JSON_BYTES,
                follow_redirects: false,
            },
            &self.cancel_flag,
            |u| validate_release_url(u, loopback),
        )
        .and_then(|resp| {
            if !(200..300).contains(&resp.status) {
                return Err(format!("GitHub Release API 返回 HTTP {}", resp.status));
            }
            serde_json::from_slice::<GitHubRelease>(&resp.body)
                .map_err(|e| format!("解析 Release API JSON 失败：{e}"))
        });

        if let Ok(release) = api_result {
            if !normalize_version(&release.tag_name).is_empty() {
                return Ok(release);
            }
        }

        // API 限流或失败时，自动回退读取 `/releases/latest` 的 302 Location 响应头提取最新 tag。
        self.fetch_latest_via_redirect(&ua)
    }

    fn fetch_latest_via_redirect(&self, user_agent: &str) -> Result<GitHubRelease, String> {
        let loopback = self.config.loopback.as_ref();
        let head_headers = [("Accept", "text/html")];
        let resp = http::head_no_redirect(
            &self.config.release_latest_url,
            user_agent,
            &head_headers,
            self.config.metadata_timeout_ms,
            |u| validate_release_url(u, loopback),
        )?;
        if !(300..400).contains(&resp.status) {
            return Err(format!("Release 页面返回 HTTP {}", resp.status));
        }
        let location = resp
            .location
            .ok_or_else(|| "Release 重定向缺少 Location 响应头。".to_owned())?;
        let base_url = validate_release_url(&self.config.release_latest_url, loopback)?;
        let resolved = base_url
            .join(&location)
            .map_err(|_| "无法解析 Release 重定向地址。".to_owned())?;
        let tag_name = extract_tag_from_release_path(resolved.path())
            .ok_or_else(|| "Release 重定向路径不包含有效版本标签。".to_owned())?;
        if normalize_version(&tag_name).is_empty() {
            return Err("Release 重定向版本标签不是合法 SemVer。".into());
        }
        let html_url = if validate_release_url(resolved.as_str(), loopback).is_ok() {
            resolved.into()
        } else {
            format!("https://github.com/AsphyxiaChoke/Forkline/releases/tag/{tag_name}")
        };
        Ok(GitHubRelease {
            tag_name: tag_name.clone(),
            name: tag_name,
            html_url,
            published_at: String::new(),
            body: String::new(),
            draft: false,
            prerelease: false,
            assets: Vec::new(),
        })
    }

    fn get_or_fetch_cached(&self) -> Result<CachedRelease, String> {
        {
            let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.as_ref() {
                if entry.fetched_at.elapsed() < self.config.cache_ttl {
                    return Ok(entry.clone());
                }
            }
        }
        let release = self.fetch_latest_release()?;
        let latest = normalize_version(&release.tag_name);
        let portable_assets = if self.config.portable {
            select_portable_assets(&release, &latest, self.config.loopback.as_ref())
        } else {
            None
        };
        let entry = CachedRelease {
            fetched_at: Instant::now(),
            release,
            portable_assets,
        };
        {
            let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(entry.clone());
        }
        Ok(entry)
    }

    fn build_checked_state(
        &self,
        existing: &InstallerUpdateState,
        cached: Result<&CachedRelease, &str>,
    ) -> InstallerUpdateState {
        let mut next = existing.clone();
        next.supported = true;
        next.current_version = self.config.current_version.clone();
        next.install_mode = if self.config.portable {
            "portable".to_owned()
        } else {
            "nsis".to_owned()
        };
        next.install_total = INSTALL_TOTAL_STEPS;
        if !next.installing {
            next.install_state.clear();
            next.install_message.clear();
            next.install_step = 0;
            next.download_percent = 0;
            next.install_error.clear();
        }

        let Ok(entry) = cached else {
            next.status = "unavailable".to_owned();
            next.latest_version.clear();
            next.tag_name.clear();
            next.release_name.clear();
            next.published_at.clear();
            next.url.clear();
            next.install_supported = false;
            next.portable_asset_ready = false;
            next.download_action.clear();
            return next;
        };

        let latest_version = normalize_version(&entry.release.tag_name);
        if latest_version.is_empty() || self.config.current_version.is_empty() {
            next.status = "unavailable".to_owned();
            next.latest_version.clear();
            next.url.clear();
            next.install_supported = false;
            next.portable_asset_ready = false;
            next.download_action.clear();
            return next;
        }

        let available =
            compare_versions(&latest_version, &self.config.current_version) == Ordering::Greater;
        let release_url = resolve_safe_release_page_url(
            &entry.release.html_url,
            &entry.release.tag_name,
            self.config.loopback.as_ref(),
        );
        let portable_ready = available && self.config.portable && entry.portable_assets.is_some();

        next.status = if available { "available" } else { "current" }.to_owned();
        next.latest_version = if available {
            latest_version
        } else {
            self.config.current_version.clone()
        };
        next.tag_name = entry.release.tag_name.clone();
        next.release_name = if entry.release.name.is_empty() {
            entry.release.tag_name.clone()
        } else {
            entry.release.name.clone()
        };
        next.published_at = entry.release.published_at.clone();
        next.url = if available { release_url } else { String::new() };
        next.portable_asset_ready = portable_ready;
        next.install_supported = available && (portable_ready || !next.url.is_empty());
        next.download_action = if !available {
            String::new()
        } else if portable_ready {
            "portable-replace".to_owned()
        } else {
            "open-release".to_owned()
        };
        next
    }

    pub fn check_for_updates<E>(&self, mut on_state: E) -> InstallerUpdateState
    where
        E: FnMut(&InstallerUpdateState),
    {
        if self.installing_flag.load(AtomicOrdering::Acquire) {
            return self.get_state();
        }
        let checking_msg = if self.config.portable {
            "正在检查便携版更新"
        } else {
            "正在检查 Forkline 更新"
        };
        self.update_state(
            |s| {
                s.status = "loading".to_owned();
                s.install_state = "checking".to_owned();
                s.install_message = checking_msg.to_owned();
                s.install_step = 1;
                s.install_error.clear();
            },
            &mut on_state,
        );

        let fetched = self.get_or_fetch_cached();
        self.update_state(
            |s| {
                let built = match &fetched {
                    Ok(entry) => self.build_checked_state(s, Ok(entry)),
                    Err(err) => self.build_checked_state(s, Err(err.as_str())),
                };
                *s = built;
            },
            &mut on_state,
        )
    }

    /// 供 `/api/app-update` 使用：复用 10 分钟缓存并返回与前端完全兼容的更新对象。
    pub fn read_api_update(&self) -> Value {
        let mut noop = |_: &InstallerUpdateState| {};
        let checked = self.check_for_updates(&mut noop);
        let available = checked.status == "available";
        json!({
            "available": available,
            "currentVersion": checked.current_version,
            "latestVersion": checked.latest_version,
            "tagName": checked.tag_name,
            "releaseName": checked.release_name,
            "publishedAt": checked.published_at,
            "url": checked.url,
            "installSupported": checked.install_supported,
            "installMode": checked.install_mode,
            "installTotal": checked.install_total,
            "downloadAction": checked.download_action,
        })
    }

    /// 执行更新安装：
    /// - 便携版且命中合法 Rust ZIP + `.sha256` 资产：下载、SHA-256 严格校验、防 Zip Slip 解压、校验 PE 头并启动独立替换助手；
    /// - 安装版或缺少匹配的便携资产：通过外链白名单在默认浏览器打开官方 GitHub Release 页面。
    pub fn install_update<O, P, E>(
        &self,
        requested_version: &str,
        open_external: O,
        pre_apply_check: P,
        mut on_state: E,
    ) -> Result<InstallActionResult, String>
    where
        O: FnOnce(&str) -> Result<(), String>,
        P: Fn() -> Result<(), String>,
        E: FnMut(&InstallerUpdateState),
    {
        if self
            .installing_flag
            .compare_exchange(false, true, AtomicOrdering::AcqRel, AtomicOrdering::Acquire)
            .is_err()
        {
            return Err("Forkline 更新已经在进行中，请等待当前更新完成。".into());
        }
        let _guard = InstallFlagGuard(&self.installing_flag);
        self.cancel_flag.store(false, AtomicOrdering::Release);

        let result = self.run_install_locked(
            requested_version,
            open_external,
            pre_apply_check,
            &mut on_state,
        );

        if let Err(ref err) = result {
            self.update_state(
                |s| {
                    s.installing = false;
                    s.install_state = "error".to_owned();
                    s.install_message.clear();
                    s.install_error = err.clone();
                },
                &mut on_state,
            );
        }
        result
    }

    fn run_install_locked<O, P, E>(
        &self,
        requested_version: &str,
        open_external: O,
        pre_apply_check: P,
        on_state: &mut E,
    ) -> Result<InstallActionResult, String>
    where
        O: FnOnce(&str) -> Result<(), String>,
        P: Fn() -> Result<(), String>,
        E: FnMut(&InstallerUpdateState),
    {
        let cached = self
            .get_or_fetch_cached()
            .map_err(|_| "暂时无法获取 GitHub 最新发布信息，请稍后重试。".to_owned())?;
        let checked = self.update_state(
            |s| {
                *s = self.build_checked_state(s, Ok(&cached));
            },
            on_state,
        );

        if checked.status != "available" || checked.latest_version.is_empty() {
            return Err("当前没有可安装的新版本。".into());
        }
        let target_version = normalize_version(requested_version);
        if target_version.is_empty() || target_version != checked.latest_version {
            return Err("页面中的目标版本已经过期，请刷新后重新检查更新。".into());
        }

        // 安装模式或缺少匹配的便携 ZIP + .sha256 资产时：降级为浏览器打开官方 GitHub Release 页面。
        let Some(assets) = cached.portable_assets.filter(|_| self.config.portable) else {
            let release_url = if checked.url.is_empty() {
                DEFAULT_RELEASE_PAGE_URL.to_owned()
            } else {
                checked.url.clone()
            };
            open_external(&release_url)?;
            let final_state = self.update_state(
                |s| {
                    s.installing = false;
                    s.install_state = "external".to_owned();
                    s.install_message =
                        "已前往 GitHub 发布页，请下载对应安装包完成更新。".to_owned();
                    s.install_step = 0;
                    s.download_percent = 0;
                    s.install_error.clear();
                },
                on_state,
            );
            return Ok(InstallActionResult::OpenedReleasePage(final_state));
        };

        // 便携版自更新前先校验无正在执行的 Git 任务。
        pre_apply_check()?;

        let exe_path = self
            .config
            .exe_path
            .clone()
            .ok_or_else(|| "无法定位当前 Forkline 可执行文件路径。".to_owned())?;
        let install_dir = exe_path
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "无法定位当前 Forkline 安装目录。".to_owned())?;
        let old_exe_name = exe_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Forkline.exe")
            .to_owned();

        let update_dir = self.config.data_dir.join("updates").join(&target_version);
        if update_dir.exists() {
            let _ = fs::remove_dir_all(&update_dir);
        }
        fs::create_dir_all(&update_dir).map_err(|e| format!("无法创建更新缓存目录：{e}"))?;

        self.update_state(
            |s| {
                s.installing = true;
                s.install_state = "downloading".to_owned();
                s.install_message = "正在下载并校验便携 ZIP 更新".to_owned();
                s.install_step = 2;
                s.download_percent = 0;
                s.install_error.clear();
            },
            on_state,
        );

        let ua = self.user_agent();
        let loopback = self.config.loopback.as_ref();

        // 1. 下载并解析 .sha256 校验文件
        let sha_resp = http::get_bytes(
            &assets.sha256_url,
            &HttpGetOptions {
                user_agent: &ua,
                headers: &[],
                timeout_ms: self.config.metadata_timeout_ms,
                max_bytes: MAX_SHA256_FILE_BYTES,
                follow_redirects: true,
            },
            &self.cancel_flag,
            |u| validate_download_url(u, loopback),
        )?;
        if !(200..300).contains(&sha_resp.status) {
            return Err(format!("下载 SHA-256 校验文件失败：HTTP {}", sha_resp.status));
        }
        let sha_text = std::str::from_utf8(&sha_resp.body)
            .map_err(|_| "SHA-256 校验文件不是有效的 UTF-8 文本。".to_owned())?;
        let expected_sha256 = parse_sha256_file(sha_text, Some(&assets.zip_name))?;
        if let Some(ref gh_digest) = assets.zip_digest {
            if !gh_digest.eq_ignore_ascii_case(&expected_sha256) {
                return Err("SHA-256 校验文件与 GitHub 官方资产摘要不一致，已中止更新。".into());
            }
        }
        let sha_file_path = update_dir.join(&assets.sha256_name);
        fs::write(&sha_file_path, &sha_resp.body)
            .map_err(|e| format!("无法保存 SHA-256 校验文件：{e}"))?;

        // 2. 流式下载 ZIP 到 .part 同时计算 SHA-256 并推送进度
        let zip_part_path = update_dir.join(format!("{}.part", assets.zip_name));
        let zip_path = update_dir.join(&assets.zip_name);
        let expected_size = (assets.zip_size > 0).then_some(assets.zip_size);
        let mut last_percent = 0u32;

        let download_res = http::download_to_file_verified(
            &assets.zip_url,
            &zip_part_path,
            &DownloadOptions {
                user_agent: &ua,
                timeout_ms: self.config.download_timeout_ms,
                max_bytes: MAX_PORTABLE_ZIP_BYTES,
                expected_size,
            },
            &self.cancel_flag,
            |u| validate_download_url(u, loopback),
            |received, total| {
                let pct = match total {
                    Some(t) if t > 0 => ((received.saturating_mul(100)) / t).min(100) as u32,
                    _ => 0,
                };
                if pct != last_percent {
                    last_percent = pct;
                    self.update_state(
                        |s| {
                            s.installing = true;
                            s.install_state = "downloading".to_owned();
                            s.install_message = "正在下载并校验便携 ZIP 更新".to_owned();
                            s.install_step = 2;
                            s.download_percent = pct;
                        },
                        on_state,
                    );
                }
            },
        );
        let downloaded = match download_res {
            Ok(info) => info,
            Err(err) => {
                let _ = fs::remove_file(&zip_part_path);
                return Err(err);
            }
        };

        // 3. 严格比对 SHA-256：不匹配立即删除损坏文件并中止，绝不解包！
        if !downloaded.sha256_hex.eq_ignore_ascii_case(&expected_sha256) {
            let _ = fs::remove_file(&zip_part_path);
            let _ = fs::remove_file(&zip_path);
            return Err(
                "便携版压缩包 SHA-256 校验失败，已立即删除损坏文件并取消更新。".into(),
            );
        }
        fs::rename(&zip_part_path, &zip_path)
            .map_err(|e| format!("无法保存校验通过的压缩包：{e}"))?;

        // 4. 防 Zip Slip 安全解压到 staging 并校验 PE 可执行文件头
        let staging_dir = update_dir.join("staging");
        zip::extract_zip_safely(&zip_path, &staging_dir)?;
        let staged = match validate_staged_payload(&staging_dir) {
            Ok(payload) => payload,
            Err(err) => {
                let _ = fs::remove_dir_all(&staging_dir);
                return Err(err);
            }
        };

        // 5. 再次确认无活跃 Git 操作，启动无窗口独立替换助手并完成就绪握手
        self.update_state(
            |s| {
                s.installing = true;
                s.install_state = "stopping".to_owned();
                s.install_message = "便携 ZIP 已校验就绪，正在停止 Forkline 后台任务".to_owned();
                s.install_step = 3;
                s.download_percent = 100;
            },
            on_state,
        );
        pre_apply_check()?;

        let backup_dir = update_dir.join("backup");
        let ready_file = update_dir.join("helper-ready");
        let apply_file = update_dir.join("apply");
        let cancel_file = update_dir.join("cancel");
        let remove_files =
            replace::legacy_cleanup_files(&staged.files, Some(&old_exe_name), &staged.main_exe_name);
        let plan = PortableReplacePlan {
            install_dir: install_dir.to_string_lossy().into_owned(),
            staging_dir: staged.root_dir.to_string_lossy().into_owned(),
            backup_dir: backup_dir.to_string_lossy().into_owned(),
            data_dir: self.config.data_dir.to_string_lossy().into_owned(),
            parent_pid: std::process::id(),
            target_version: target_version.clone(),
            old_exe_name,
            new_exe_name: staged.main_exe_name,
            files: staged.files,
            remove_files,
            result_file: Self::result_file_path(&self.config.data_dir)
                .to_string_lossy()
                .into_owned(),
            ready_file: ready_file.to_string_lossy().into_owned(),
            apply_file: apply_file.to_string_lossy().into_owned(),
            cancel_file: cancel_file.to_string_lossy().into_owned(),
            skip_relaunch: false,
            retry_attempts: 0,
            retry_delay_ms: 0,
        };

        spawn_detached_replacer(&update_dir, &plan)?;

        let final_state = self.update_state(
            |s| {
                s.installing = true;
                s.install_state = "installing".to_owned();
                s.install_message = "正在替换便携版文件并重启 Forkline".to_owned();
                s.install_step = INSTALL_TOTAL_STEPS;
                s.download_percent = 100;
            },
            on_state,
        );

        Ok(InstallActionResult::PreparedPortableReplace {
            state: final_state,
            apply_file,
            cancel_file,
        })
    }
}

fn extract_tag_from_release_path(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let (_, tag_raw) = trimmed.rsplit_once("/releases/tag/")?;
    if tag_raw.is_empty() || tag_raw.contains('/') {
        return None;
    }
    Some(percent_decode_ascii(tag_raw))
}

fn percent_decode_ascii(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn resolve_safe_release_page_url(
    raw_html_url: &str,
    tag_name: &str,
    loopback: Option<&LoopbackOrigin>,
) -> String {
    if validate_release_url(raw_html_url, loopback).is_ok() {
        return raw_html_url.trim().to_owned();
    }
    let normalized = normalize_version(tag_name);
    if !normalized.is_empty() {
        format!("https://github.com/AsphyxiaChoke/Forkline/releases/tag/v{normalized}")
    } else {
        DEFAULT_RELEASE_PAGE_URL.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crc32fast::Hasher as Crc32Hasher;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use std::thread;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TestTempDir(PathBuf);

    impl TestTempDir {
        fn new(tag: &str) -> Self {
            let id = TEMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "forkline-updater-{tag}-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create test temp dir");
            Self(dir)
        }
    }

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Clone)]
    struct MockRoute {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    struct MockHttpServer {
        base_url: String,
        stop: Arc<AtomicBool>,
        hits: Arc<Mutex<HashMap<String, usize>>>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockHttpServer {
        fn start(routes: HashMap<String, MockRoute>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let port = listener.local_addr().expect("local addr").port();
            listener
                .set_nonblocking(true)
                .expect("set nonblocking");
            let stop = Arc::new(AtomicBool::new(false));
            let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));
            let stop_bg = Arc::clone(&stop);
            let hits_bg = Arc::clone(&hits);

            let handle = thread::spawn(move || {
                while !stop_bg.load(AtomicOrdering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let mut buf = [0u8; 4096];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            if n == 0 {
                                continue;
                            }
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let first_line = req.lines().next().unwrap_or("");
                            let mut parts = first_line.split_whitespace();
                            let method = parts.next().unwrap_or("GET");
                            let path = parts.next().unwrap_or("/");
                            {
                                let mut map = hits_bg.lock().unwrap_or_else(|e| e.into_inner());
                                *map.entry(path.to_owned()).or_insert(0) += 1;
                            }
                            let route = routes.get(path).cloned().unwrap_or(MockRoute {
                                status: 404,
                                headers: vec![],
                                body: b"not found".to_vec(),
                            });
                            let reason = match route.status {
                                200 => "OK",
                                302 => "Found",
                                403 => "Forbidden",
                                500 => "Internal Server Error",
                                _ => "Not Found",
                            };
                            let mut head = format!(
                                "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                                route.status,
                                reason,
                                route.body.len()
                            );
                            for (k, v) in &route.headers {
                                head.push_str(&format!("{k}: {v}\r\n"));
                            }
                            head.push_str("\r\n");
                            let _ = stream.write_all(head.as_bytes());
                            if method != "HEAD" {
                                let _ = stream.write_all(&route.body);
                            }
                            let _ = stream.flush();
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                base_url: format!("http://127.0.0.1:{port}"),
                stop,
                hits,
                handle: Some(handle),
            }
        }

        fn hit_count(&self, path: &str) -> usize {
            self.hits
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(path)
                .copied()
                .unwrap_or(0)
        }
    }

    impl Drop for MockHttpServer {
        fn drop(&mut self) {
            self.stop.store(true, AtomicOrdering::Release);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn make_dummy_pe(tag: &[u8]) -> Vec<u8> {
        let mut data = vec![0u8; 128];
        data[0] = b'M';
        data[1] = b'Z';
        let copy_len = tag.len().min(64);
        data[64..64 + copy_len].copy_from_slice(&tag[..copy_len]);
        data
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        let mut out = String::with_capacity(64);
        for b in digest {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    /// 构造标准 ZIP 字节流（支持 STORE=0、DEFLATE=8 及自定义外部属性以测试 Zip Slip / 符号链接拦截）。
    fn build_test_zip(entries: &[(&str, &[u8], u16, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central_dir = Vec::new();

        for &(name, content, method, ext_attr) in entries {
            let local_offset = out.len() as u32;
            let mut crc_hasher = Crc32Hasher::new();
            crc_hasher.update(content);
            let crc = crc_hasher.finalize();

            let compressed = if method == 8 {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(content).expect("deflate write");
                enc.finish().expect("deflate finish")
            } else {
                content.to_vec()
            };

            let name_bytes = name.as_bytes();
            // Local file header
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&compressed);

            // Central directory entry
            central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central_dir.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes());
            central_dir.extend_from_slice(&20u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&method.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&crc.to_le_bytes());
            central_dir.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central_dir.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&ext_attr.to_le_bytes());
            central_dir.extend_from_slice(&local_offset.to_le_bytes());
            central_dir.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = central_dir.len() as u32;
        out.extend_from_slice(&central_dir);

        // EOCD
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn semver_parsing_and_comparison_aligns_with_app_update() {
        assert_eq!(normalize_version("v1.1.0"), "1.1.0");
        assert_eq!(normalize_version(" 0.2.0-beta.2+build.4 "), "0.2.0-beta.2");
        assert_eq!(normalize_version("not-a-version"), "");
        assert_eq!(normalize_version("1.2"), "");
        assert_eq!(normalize_version("1.2.3-"), "");

        assert_eq!(compare_versions("1.1.0", "1.0.9"), Ordering::Greater);
        assert_eq!(compare_versions("v1.1.0", "1.1.0"), Ordering::Equal);
        assert_eq!(compare_versions("1.1.0-beta.2", "1.1.0"), Ordering::Less);
        assert_eq!(compare_versions("1.1.0", "1.1.0-rc.1"), Ordering::Greater);
        assert_eq!(
            compare_versions("1.1.0-beta.2", "1.1.0-beta.10"),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("1.1.0-alpha.1", "1.1.0-beta.1"),
            Ordering::Less
        );
        assert_eq!(compare_versions("bad", "1.0.0"), Ordering::Equal);
    }

    #[test]
    fn url_allowlist_enforces_official_https_hosts_and_blocks_malicious_urls() {
        assert!(validate_release_url(DEFAULT_RELEASE_API_URL, None).is_ok());
        assert!(validate_release_url(DEFAULT_RELEASE_LATEST_URL, None).is_ok());
        assert!(validate_download_url(
            "https://github.com/AsphyxiaChoke/Forkline/releases/download/v1.1.0/Forkline-v1.1.0-windows-x64-rust-portable.zip",
            None
        )
        .is_ok());
        assert!(validate_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/test.zip",
            None
        )
        .is_ok());
        assert!(validate_download_url(
            "https://release-assets.githubusercontent.com/github-production-release-asset/test.zip",
            None
        )
        .is_ok());

        for bad in [
            "",
            "http://github.com/AsphyxiaChoke/Forkline/releases/latest",
            "http://127.0.0.1:8080/releases/latest",
            "https://raw.githubusercontent.com/user/repo/main/evil.zip",
            "https://evil.example/Forkline.zip",
            "https://user:pass@github.com/AsphyxiaChoke/Forkline/releases/latest",
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "https://github.com/a\nb",
        ] {
            assert!(
                validate_download_url(bad, None).is_err(),
                "expected download allowlist to reject: {bad:?}"
            );
        }
    }

    #[test]
    fn sha256_file_parser_and_portable_asset_priority_work() {
        let hex = "a".repeat(64);
        assert_eq!(
            parse_sha256_file(&hex, Some("Forkline-v1.1.0-windows-x64-rust-portable.zip")).as_deref(),
            Ok(hex.as_str())
        );
        assert_eq!(
            parse_sha256_file(
                &format!("\u{FEFF}{}  *Forkline-v1.1.0-windows-x64-rust-portable.zip\n", hex.to_uppercase()),
                Some("Forkline-v1.1.0-windows-x64-rust-portable.zip")
            )
            .as_deref(),
            Ok(hex.as_str())
        );
        assert!(parse_sha256_file(&format!("{hex}  other.zip"), Some("expected.zip")).is_err());
        assert!(parse_sha256_file("short-hex", None).is_err());

        let release = GitHubRelease {
            tag_name: "v1.1.0".into(),
            name: "v1.1.0".into(),
            html_url: "https://github.com/AsphyxiaChoke/Forkline/releases/tag/v1.1.0".into(),
            published_at: "2026-12-31T00:00:00Z".into(),
            body: String::new(),
            draft: false,
            prerelease: false,
            assets: vec![
                GitHubReleaseAsset {
                    name: "Forkline-v1.1.0-windows-x64-rust-preview.zip".into(),
                    browser_download_url: "https://github.com/AsphyxiaChoke/Forkline/releases/download/v1.1.0/Forkline-v1.1.0-windows-x64-rust-preview.zip".into(),
                    size: 100,
                    state: "uploaded".into(),
                    digest: None,
                },
                GitHubReleaseAsset {
                    name: "Forkline-v1.1.0-windows-x64-rust-preview.zip.sha256".into(),
                    browser_download_url: "https://github.com/AsphyxiaChoke/Forkline/releases/download/v1.1.0/Forkline-v1.1.0-windows-x64-rust-preview.zip.sha256".into(),
                    size: 80,
                    state: "uploaded".into(),
                    digest: None,
                },
                GitHubReleaseAsset {
                    name: "Forkline-v1.1.0-windows-x64-rust-portable.zip".into(),
                    browser_download_url: "https://github.com/AsphyxiaChoke/Forkline/releases/download/v1.1.0/Forkline-v1.1.0-windows-x64-rust-portable.zip".into(),
                    size: 200,
                    state: "uploaded".into(),
                    digest: Some(format!("sha256:{hex}")),
                },
                GitHubReleaseAsset {
                    name: "Forkline-v1.1.0-windows-x64-rust-portable.zip.sha256".into(),
                    browser_download_url: "https://github.com/AsphyxiaChoke/Forkline/releases/download/v1.1.0/Forkline-v1.1.0-windows-x64-rust-portable.zip.sha256".into(),
                    size: 80,
                    state: "uploaded".into(),
                    digest: None,
                },
            ],
        };
        let picked = select_portable_assets(&release, "1.1.0", None).expect("pick portable");
        assert_eq!(
            picked.zip_name,
            "Forkline-v1.1.0-windows-x64-rust-portable.zip"
        );
        assert_eq!(picked.zip_digest.as_deref(), Some(hex.as_str()));
    }

    #[test]
    fn mock_http_api_check_caches_10_minutes_and_falls_back_to_302_redirect_on_403() {
        let dir = TestTempDir::new("mock-api");
        let mut routes = HashMap::new();
        routes.insert(
            "/api/releases/latest".to_owned(),
            MockRoute {
                status: 200,
                headers: vec![("Content-Type".into(), "application/json".into())],
                body: serde_json::to_vec(&json!({
                    "tag_name": "v1.1.0",
                    "name": "Forkline v1.1.0",
                    "html_url": "https://github.com/AsphyxiaChoke/Forkline/releases/tag/v1.1.0",
                    "published_at": "2026-12-31T08:00:00Z",
                    "assets": []
                }))
                .expect("json"),
            },
        );
        let server = MockHttpServer::start(routes);
        let api_url = format!("{}/api/releases/latest", server.base_url);
        let latest_url = format!("{}/web/releases/latest", server.base_url);
        let loopback = LoopbackOrigin::from_url_str(&api_url);

        let manager = UpdateManager::new(UpdaterConfig {
            current_version: "1.0.0".into(),
            data_dir: dir.0.join("data"),
            exe_path: Some(dir.0.join("Forkline.exe")),
            portable: false,
            release_api_url: api_url,
            release_latest_url: latest_url,
            cache_ttl: Duration::from_secs(600),
            metadata_timeout_ms: 4_000,
            download_timeout_ms: 5_000,
            loopback,
        });

        let first = manager.check_for_updates(|_| {});
        assert_eq!(first.status, "available");
        assert_eq!(first.latest_version, "1.1.0");
        assert_eq!(first.install_mode, "nsis");
        assert_eq!(first.download_action, "open-release");
        assert_eq!(server.hit_count("/api/releases/latest"), 1);

        // 10 分钟缓存期内不应重复请求。
        let second = manager.check_for_updates(|_| {});
        assert_eq!(second.latest_version, "1.1.0");
        assert_eq!(server.hit_count("/api/releases/latest"), 1);

        // 安装版点击安装时，应通过外链回调打开官方 Release 页面而不是尝试下载便携包。
        let opened = Arc::new(Mutex::new(String::new()));
        let opened_cb = Arc::clone(&opened);
        let install_res = manager
            .install_update(
                "1.1.0",
                move |url| {
                    *opened_cb.lock().unwrap_or_else(|e| e.into_inner()) = url.to_owned();
                    Ok(())
                },
                || Ok(()),
                |_| {},
            )
            .expect("installed mode fallback succeeds");
        assert!(matches!(install_res, InstallActionResult::OpenedReleasePage(_)));
        assert_eq!(
            opened.lock().unwrap_or_else(|e| e.into_inner()).as_str(),
            "https://github.com/AsphyxiaChoke/Forkline/releases/tag/v1.1.0"
        );

        // 测试 API 403 限流时自动回退 302 Location。
        let mut fallback_routes = HashMap::new();
        fallback_routes.insert(
            "/api/releases/latest".to_owned(),
            MockRoute {
                status: 403,
                headers: vec![],
                body: b"rate limit exceeded".to_vec(),
            },
        );
        fallback_routes.insert(
            "/web/releases/latest".to_owned(),
            MockRoute {
                status: 302,
                headers: vec![(
                    "Location".into(),
                    "/AsphyxiaChoke/Forkline/releases/tag/v1.2.5".into(),
                )],
                body: vec![],
            },
        );
        let fallback_server = MockHttpServer::start(fallback_routes);
        let fb_api = format!("{}/api/releases/latest", fallback_server.base_url);
        let fb_latest = format!("{}/web/releases/latest", fallback_server.base_url);
        let fb_loopback = LoopbackOrigin::from_url_str(&fb_api);

        let fb_manager = UpdateManager::new(UpdaterConfig {
            current_version: "1.1.0".into(),
            data_dir: dir.0.join("data2"),
            exe_path: Some(dir.0.join("Forkline.exe")),
            portable: true,
            release_api_url: fb_api,
            release_latest_url: fb_latest,
            cache_ttl: Duration::from_secs(600),
            metadata_timeout_ms: 4_000,
            download_timeout_ms: 5_000,
            loopback: fb_loopback,
        });

        let fb_state = fb_manager.check_for_updates(|_| {});
        assert_eq!(fb_state.status, "available");
        assert_eq!(fb_state.latest_version, "1.2.5");
        assert_eq!(fb_state.tag_name, "v1.2.5");
        assert!(!fb_state.portable_asset_ready);
        assert_eq!(fb_state.download_action, "open-release");
        assert_eq!(fallback_server.hit_count("/api/releases/latest"), 1);
        assert_eq!(fallback_server.hit_count("/web/releases/latest"), 1);
    }

    #[test]
    fn mock_http_rejects_malicious_redirect_and_tampered_sha256_zip() {
        let dir = TestTempDir::new("mock-tamper");
        let zip_name = "Forkline-v1.1.0-windows-x64-rust-portable.zip";
        let sha_name = "Forkline-v1.1.0-windows-x64-rust-portable.zip.sha256";
        let valid_zip = build_test_zip(&[
            ("Forkline.exe", &make_dummy_pe(b"NEW-MAIN"), 8, 0),
        ]);
        let expected_hash = sha256_hex(&valid_zip);
        let mut tampered_zip = valid_zip.clone();
        let last = tampered_zip.len() - 1;
        tampered_zip[last] ^= 0x01;

        // 1. 1 字节篡改的 ZIP 必须在 SHA-256 阶段被拦截并立即删除文件，绝不解包。
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind probe");
        let probe_port = listener.local_addr().expect("addr").port();
        drop(listener);
        let _ = probe_port;

        let mut routes = HashMap::new();
        routes.insert(
            format!("/dl/{sha_name}"),
            MockRoute {
                status: 200,
                headers: vec![],
                body: format!("{expected_hash}  {zip_name}\n").into_bytes(),
            },
        );
        routes.insert(
            format!("/dl/{zip_name}"),
            MockRoute {
                status: 200,
                headers: vec![],
                body: tampered_zip.clone(),
            },
        );
        routes.insert(
            "/dl/evil-redirect".to_owned(),
            MockRoute {
                status: 302,
                headers: vec![("Location".into(), "https://evil.example/payload.zip".into())],
                body: vec![],
            },
        );

        let server = MockHttpServer::start(routes);
        let api_url = format!("{}/api/releases/latest", server.base_url);
        let loopback = LoopbackOrigin::from_url_str(&api_url);

        // 先验证恶意跳转被 WinHTTP 逐跳白名单阻断。
        let cancel = AtomicBool::new(false);
        let redir_err = http::get_bytes(
            &format!("{}/dl/evil-redirect", server.base_url),
            &HttpGetOptions {
                user_agent: "Forkline/1.0.0",
                headers: &[],
                timeout_ms: 4_000,
                max_bytes: 64 * 1024,
                follow_redirects: true,
            },
            &cancel,
            |u| validate_download_url(u, loopback.as_ref()),
        )
        .expect_err("evil redirect must be rejected");
        assert!(redir_err.contains("白名单"));

        // 构造包含 tampered ZIP 的 Release 服务器验证完整安装拦截。
        let mut tamper_routes = HashMap::new();
        tamper_routes.insert(
            format!("/dl/{sha_name}"),
            MockRoute {
                status: 200,
                headers: vec![],
                body: format!("{expected_hash}  {zip_name}\n").into_bytes(),
            },
        );
        tamper_routes.insert(
            format!("/dl/{zip_name}"),
            MockRoute {
                status: 200,
                headers: vec![],
                body: tampered_zip.clone(),
            },
        );
        let tamper_server = MockHttpServer::start(tamper_routes);
        let tamper_base = tamper_server.base_url.clone();
        // 再启一个含完整 JSON 的 mock 指向 tamper_base（同源 loopback 需同端口，合并到单个 server）。
        drop(tamper_server);

        let listener2 = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port2 = listener2.local_addr().expect("addr").port();
        listener2.set_nonblocking(true).expect("nonblocking");
        let base2 = format!("http://127.0.0.1:{port2}");
        let release_json = serde_json::to_vec(&json!({
            "tag_name": "v1.1.0",
            "name": "Forkline v1.1.0",
            "html_url": format!("{base2}/releases/tag/v1.1.0"),
            "assets": [
                {
                    "name": zip_name,
                    "browser_download_url": format!("{base2}/dl/{zip_name}"),
                    "size": tampered_zip.len(),
                    "state": "uploaded"
                },
                {
                    "name": sha_name,
                    "browser_download_url": format!("{base2}/dl/{sha_name}"),
                    "size": expected_hash.len() + zip_name.len() + 3,
                    "state": "uploaded"
                }
            ]
        }))
        .expect("release json");
        let stop2 = Arc::new(AtomicBool::new(false));
        let stop2_bg = Arc::clone(&stop2);
        let sha_body = format!("{expected_hash}  {zip_name}\n").into_bytes();
        let zip_body = tampered_zip.clone();
        let h2 = thread::spawn(move || {
            while !stop2_bg.load(AtomicOrdering::Acquire) {
                match listener2.accept() {
                    Ok((mut s, _)) => {
                        let _ = s.set_nonblocking(false);
                        let mut b = [0u8; 4096];
                        let n = s.read(&mut b).unwrap_or(0);
                        let req = String::from_utf8_lossy(&b[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let body = if path == "/api/releases/latest" {
                            &release_json
                        } else if path.ends_with(".sha256") {
                            &sha_body
                        } else {
                            &zip_body
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = s.write_all(resp.as_bytes());
                        let _ = s.write_all(body);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let data_dir = dir.0.join("data");
        let manager = UpdateManager::new(UpdaterConfig {
            current_version: "1.0.0".into(),
            data_dir: data_dir.clone(),
            exe_path: Some(dir.0.join("Forkline.exe")),
            portable: true,
            release_api_url: format!("{base2}/api/releases/latest"),
            release_latest_url: format!("{base2}/web/releases/latest"),
            cache_ttl: Duration::from_secs(600),
            metadata_timeout_ms: 4_000,
            download_timeout_ms: 5_000,
            loopback: LoopbackOrigin::from_url_str(&base2),
        });

        let err = manager
            .install_update("1.1.0", |_| Ok(()), || Ok(()), |_| {})
            .err()
            .expect("tampered zip must fail sha256 verification");
        assert!(err.contains("SHA-256"), "unexpected error: {err}");

        // 损坏文件必须被立即删除，且绝不能创建 staging 目录。
        let update_dir = data_dir.join("updates").join("1.1.0");
        assert!(!update_dir.join(zip_name).exists());
        assert!(!update_dir.join(format!("{zip_name}.part")).exists());
        assert!(!update_dir.join("staging").exists());

        let _ = tamper_base;
        stop2.store(true, AtomicOrdering::Release);
        let _ = h2.join();
    }

    #[test]
    fn mock_http_portable_update_verifies_sha256_extracts_and_handshakes_replacer() {
        let dir = TestTempDir::new("mock-portable-ok");
        let zip_name = "Forkline-v1.1.0-windows-x64-rust-portable.zip";
        let sha_name = "Forkline-v1.1.0-windows-x64-rust-portable.zip.sha256";
        let valid_zip = build_test_zip(&[
            ("Forkline.exe", &make_dummy_pe(b"FORKLINE-1.1.0"), 8, 0),
        ]);
        let expected_hash = sha256_hex(&valid_zip);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        listener.set_nonblocking(true).expect("nonblocking");
        let base = format!("http://127.0.0.1:{port}");
        let release_json = serde_json::to_vec(&json!({
            "tag_name": "v1.1.0",
            "name": "Forkline v1.1.0",
            "html_url": format!("{base}/releases/tag/v1.1.0"),
            "assets": [
                {
                    "name": zip_name,
                    "browser_download_url": format!("{base}/dl/{zip_name}"),
                    "size": valid_zip.len(),
                    "state": "uploaded",
                    "digest": format!("sha256:{expected_hash}")
                },
                {
                    "name": sha_name,
                    "browser_download_url": format!("{base}/dl/{sha_name}"),
                    "size": expected_hash.len() + zip_name.len() + 3,
                    "state": "uploaded"
                }
            ]
        }))
        .expect("json");
        let sha_body = format!("{expected_hash}  {zip_name}\n").into_bytes();
        let zip_body = valid_zip.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let h = thread::spawn(move || {
            while !stop_bg.load(AtomicOrdering::Acquire) {
                match listener.accept() {
                    Ok((mut s, _)) => {
                        let _ = s.set_nonblocking(false);
                        let mut b = [0u8; 4096];
                        let n = s.read(&mut b).unwrap_or(0);
                        let req = String::from_utf8_lossy(&b[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        if path == format!("/dl/{zip_name}") {
                            let resp = "HTTP/1.1 302 Found\r\nLocation: /cdn/portable.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = s.write_all(resp.as_bytes());
                            continue;
                        }
                        let body = if path == "/api/releases/latest" {
                            &release_json
                        } else if path.ends_with(".sha256") {
                            &sha_body
                        } else {
                            &zip_body
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = s.write_all(resp.as_bytes());
                        let _ = s.write_all(body);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let data_dir = dir.0.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::write(dir.0.join("Forkline.exe"), make_dummy_pe(b"OLD-1.0.0")).expect("old exe");

        let manager = UpdateManager::new(UpdaterConfig {
            current_version: "1.0.0".into(),
            data_dir: data_dir.clone(),
            exe_path: Some(dir.0.join("Forkline.exe")),
            portable: true,
            release_api_url: format!("{base}/api/releases/latest"),
            release_latest_url: format!("{base}/web/releases/latest"),
            cache_ttl: Duration::from_secs(600),
            metadata_timeout_ms: 4_000,
            download_timeout_ms: 5_000,
            loopback: LoopbackOrigin::from_url_str(&base),
        });

        // 1. 活跃 Git 操作必须阻止安装。
        let busy_err = manager
            .install_update(
                "1.1.0",
                |_| Ok(()),
                || Err("Forkline 还有操作正在执行，请等待完成后再更新。".into()),
                |_| {},
            )
            .err()
            .expect("busy operation must block update");
        assert!(busy_err.contains("正在执行"));

        // 2. 空闲时走完整 302 下载 + SHA-256 + 解压 + PE 校验 + 独立替换助手握手，随后发 cancel 安全取消退出。
        let progress_events = AtomicUsize::new(0);
        let prepared = manager
            .install_update(
                "1.1.0",
                |_| Ok(()),
                || Ok(()),
                |state| {
                    if state.install_state == "downloading" {
                        progress_events.fetch_add(1, AtomicOrdering::Relaxed);
                    }
                },
            )
            .expect("portable update prepares cleanly");

        match prepared {
            InstallActionResult::PreparedPortableReplace {
                state,
                apply_file,
                cancel_file,
            } => {
                assert_eq!(state.install_state, "installing");
                assert_eq!(state.install_step, INSTALL_TOTAL_STEPS);
                assert!(progress_events.load(AtomicOrdering::Relaxed) >= 1);
                assert!(!apply_file.exists());
                // 发 cancel 信号让独立 PowerShell 助手立刻安全退出（不替换测试目录也不杀测试进程）。
                fs::write(&cancel_file, b"cancel").expect("cancel helper");
                thread::sleep(Duration::from_millis(250));
            }
            InstallActionResult::OpenedReleasePage(_) => {
                panic!("expected PreparedPortableReplace in portable mode");
            }
        }

        stop.store(true, AtomicOrdering::Release);
        let _ = h.join();
    }

    #[test]
    fn zip_extractor_blocks_zip_slip_symlinks_data_dir_and_crc_corruption() {
        let dir = TestTempDir::new("zip-sec");

        for malicious_name in [
            "../escape.exe",
            "sub/../../escape.exe",
            "C:\\Windows\\evil.exe",
            "/absolute.exe",
            "data/desktop-ui-preferences.json",
            ".git/config",
            "CON.txt",
        ] {
            let zip_bytes = build_test_zip(&[(malicious_name, b"evil", 0, 0)]);
            let zip_path = dir.0.join("bad.zip");
            let dest = dir.0.join("out");
            fs::write(&zip_path, zip_bytes).expect("write bad zip");
            assert!(
                zip::extract_zip_safely(&zip_path, &dest).is_err(),
                "must reject malicious zip entry: {malicious_name}"
            );
            assert!(!dest.exists(), "failed extraction must clean dest dir");
        }

        // Unix symlink 标志 (0xA000 << 16) 必须被拒绝。
        let symlink_zip = build_test_zip(&[("Forkline.exe", b"target", 0, 0xA000u32 << 16)]);
        let sym_path = dir.0.join("sym.zip");
        let sym_dest = dir.0.join("sym_out");
        fs::write(&sym_path, symlink_zip).expect("write sym zip");
        assert!(zip::extract_zip_safely(&sym_path, &sym_dest).is_err());

        // CRC-32 损坏必须被拦截并清理输出目录。
        let mut corrupt_zip = build_test_zip(&[("Forkline.exe", &make_dummy_pe(b"CRC"), 0, 0)]);
        // 修改本地数据中的最后一个有效字节（位于 LFH+name 之后、CD 之前）
        if let Some(pos) = corrupt_zip.windows(3).position(|w| w == b"CRC") {
            corrupt_zip[pos] = b'X';
        }
        let crc_path = dir.0.join("crc.zip");
        let crc_dest = dir.0.join("crc_out");
        fs::write(&crc_path, corrupt_zip).expect("write crc zip");
        assert!(zip::extract_zip_safely(&crc_path, &crc_dest).is_err());
        assert!(!crc_dest.exists());
    }

    #[test]
    fn portable_replace_preserves_data_dir_validates_pe_and_rolls_back_on_failure() {
        let dir = TestTempDir::new("replace-tx");
        let install = dir.0.join("install");
        let staging = dir.0.join("staging");
        let backup = dir.0.join("backup");
        let user_data = install.join("data");
        fs::create_dir_all(&user_data).expect("user data");
        fs::create_dir_all(&staging).expect("staging");

        let old_main = make_dummy_pe(b"OLD-PREVIEW");
        let old_editor = make_dummy_pe(b"OLD-EDITOR");
        let new_main = make_dummy_pe(b"NEW-FORKLINE");
        let user_prefs = br#"{"version":1,"preferences":{"forkline-theme":"graphite"}}"#;
        let portable_cfg = br#"{"portable":true,"dataDir":"data"}"#;

        fs::write(install.join("Forkline-Preview.exe"), old_main).expect("old main");
        fs::write(install.join("forkline-git-editor.exe"), &old_editor).expect("old editor");
        fs::write(install.join("forkline-portable.json"), portable_cfg).expect("portable cfg");
        fs::write(user_data.join("desktop-ui-preferences.json"), user_prefs).expect("user prefs");

        // 1. 非 PE 头必须被拒绝。
        fs::write(
            staging.join("Forkline.exe"),
            b"not-a-pe-executable-at-all-padding-bytes-012345678901234567890123456789",
        )
        .expect("bad pe");
        assert!(validate_staged_payload(&staging).is_err());

        // 2. 纯单文件 Forkline.exe 事务替换：备份旧文件、替换主程序、安全清理旧 Forkline-Preview.exe 与 forkline-git-editor.exe，完整保留 forkline-portable.json 与 data/。
        fs::write(staging.join("Forkline.exe"), &new_main).expect("good pe");
        let payload = validate_staged_payload(&staging).expect("valid single-file payload");
        assert_eq!(payload.files, ["Forkline.exe"]);
        let outcome = replace::apply_staged_update(
            &install,
            &payload,
            &backup,
            Some("Forkline-Preview.exe"),
        )
        .expect("replace succeeds");
        assert_eq!(outcome.launched_exe, install.join("Forkline.exe"));
        assert!(!install.join("Forkline-Preview.exe").exists());
        assert!(!install.join("forkline-git-editor.exe").exists());
        assert_eq!(fs::read(install.join("Forkline.exe")).expect("read main"), new_main);
        assert_eq!(
            fs::read(install.join("forkline-portable.json")).expect("portable cfg intact"),
            portable_cfg
        );
        assert_eq!(
            fs::read(user_data.join("desktop-ui-preferences.json")).expect("read prefs"),
            user_prefs
        );

        // 3. 模拟清理旧 forkline-git-editor.exe 时被只读共享锁定失败 -> 验证自动回滚恢复 Forkline.exe，同时保护 forkline-portable.json 与 data/！
        fs::write(install.join("forkline-git-editor.exe"), &old_editor).expect("replant legacy editor");
        let v3_main = make_dummy_pe(b"V3-MAIN");
        fs::write(staging.join("Forkline.exe"), v3_main).expect("v3 main");
        let payload_v3 = validate_staged_payload(&staging).expect("valid v3");

        // FILE_SHARE_READ = 1：允许备份读取，阻止删除残留旧文件。
        let locked_editor = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(install.join("forkline-git-editor.exe"))
            .expect("lock legacy editor");

        let fail_err = replace::apply_staged_update(
            &install,
            &payload_v3,
            &dir.0.join("backup-v3"),
            Some("Forkline.exe"),
        )
        .expect_err("locked legacy editor cleanup must fail and trigger rollback");
        assert!(fail_err.contains("自动回滚"), "unexpected error: {fail_err}");

        drop(locked_editor);
        // Forkline.exe 必须已自动回滚回 new_main，残留文件、forkline-portable.json 与 data 目录毫发无损。
        assert_eq!(
            fs::read(install.join("Forkline.exe")).expect("rolled back main"),
            new_main
        );
        assert_eq!(
            fs::read(install.join("forkline-git-editor.exe")).expect("untouched editor"),
            old_editor
        );
        assert_eq!(
            fs::read(install.join("forkline-portable.json")).expect("portable cfg intact"),
            portable_cfg
        );
        assert_eq!(
            fs::read(user_data.join("desktop-ui-preferences.json")).expect("prefs intact"),
            user_prefs
        );
    }

    #[test]
    fn update_result_file_supports_peek_and_consume_semantics() {
        let dir = TestTempDir::new("result-status");
        let data_dir = dir.0.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::write(
            data_dir.join(PORTABLE_UPDATE_RESULT_FILE),
            r#"{"state":"success","targetVersion":"1.1.0"}"#,
        )
        .expect("write result");

        let manager = UpdateManager::new(UpdaterConfig {
            current_version: "1.1.0".into(),
            data_dir: data_dir.clone(),
            exe_path: None,
            portable: true,
            release_api_url: DEFAULT_RELEASE_API_URL.into(),
            release_latest_url: DEFAULT_RELEASE_LATEST_URL.into(),
            cache_ttl: DEFAULT_CACHE_TTL,
            metadata_timeout_ms: DEFAULT_METADATA_TIMEOUT_MS,
            download_timeout_ms: DEFAULT_DOWNLOAD_TIMEOUT_MS,
            loopback: None,
        });

        let peeked = manager.read_update_result(false);
        assert_eq!(peeked["state"], "success");
        assert_eq!(peeked["targetVersion"], "1.1.0");

        let consumed = manager.read_update_result(true);
        assert_eq!(consumed["state"], "success");
        assert_eq!(manager.read_update_result(false)["state"], "idle");
    }

    #[test]
    fn powershell_replacer_script_performs_atomic_replace_preserves_data_and_rolls_back() {
        let dir = TestTempDir::new("ps-e2e");
        let install = dir.0.join("install");
        let staging = dir.0.join("staging");
        let backup = dir.0.join("backup");
        let update_dir = dir.0.join("update-ok");
        let data_dir = install.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&staging).expect("staging dir");

        let old_main = make_dummy_pe(b"PS-OLD-PREVIEW");
        let old_editor = make_dummy_pe(b"PS-OLD-EDITOR");
        let new_main = make_dummy_pe(b"PS-NEW-FORKLINE");
        let user_prefs = br#"{"version":1,"preferences":{"forkline-theme":"forest"}}"#;
        let portable_cfg = br#"{"portable":true,"dataDir":"data"}"#;

        fs::write(install.join("Forkline-Preview.exe"), old_main).expect("old main");
        fs::write(install.join("forkline-git-editor.exe"), &old_editor).expect("old editor");
        fs::write(install.join("forkline-portable.json"), portable_cfg).expect("portable cfg");
        fs::write(data_dir.join("desktop-ui-preferences.json"), user_prefs).expect("user prefs");
        fs::write(staging.join("Forkline.exe"), &new_main).expect("new main");

        // 1. 真实 powershell.exe 执行 PORTABLE_REPLACER_SCRIPT：纯单文件 Forkline.exe 更新 -> 备份 -> 原子替换 -> 清理旧 Forkline-Preview.exe 与 forkline-git-editor.exe -> 保留 forkline-portable.json 与 data/ -> 写 success 结果。
        let mut dummy_parent = std::process::Command::new("cmd.exe")
            .args(["/C", "exit", "0"])
            .spawn()
            .expect("spawn dummy parent");
        let dummy_pid = dummy_parent.id();
        let _ = dummy_parent.wait();

        let result_file = data_dir.join(PORTABLE_UPDATE_RESULT_FILE);
        let ready_file = update_dir.join("helper-ready");
        let apply_file = update_dir.join("apply");
        let cancel_file = update_dir.join("cancel");
        let single_files = vec!["Forkline.exe".to_owned()];
        let plan_ok = PortableReplacePlan {
            install_dir: install.to_string_lossy().into_owned(),
            staging_dir: staging.to_string_lossy().into_owned(),
            backup_dir: backup.to_string_lossy().into_owned(),
            data_dir: data_dir.to_string_lossy().into_owned(),
            parent_pid: dummy_pid,
            target_version: "1.1.0".into(),
            old_exe_name: "Forkline-Preview.exe".into(),
            new_exe_name: "Forkline.exe".into(),
            remove_files: replace::legacy_cleanup_files(
                &single_files,
                Some("Forkline-Preview.exe"),
                "Forkline.exe",
            ),
            files: single_files.clone(),
            result_file: result_file.to_string_lossy().into_owned(),
            ready_file: ready_file.to_string_lossy().into_owned(),
            apply_file: apply_file.to_string_lossy().into_owned(),
            cancel_file: cancel_file.to_string_lossy().into_owned(),
            skip_relaunch: true,
            retry_attempts: 4,
            retry_delay_ms: 40,
        };

        spawn_detached_replacer(&update_dir, &plan_ok).expect("spawn ps replacer ok");
        fs::write(apply_file, b"ready").expect("signal apply");

        let deadline = Instant::now() + Duration::from_secs(10);
        while !result_file.is_file() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        let ok_result: Value = serde_json::from_slice(&fs::read(&result_file).expect("read result"))
            .expect("parse ok result");
        assert_eq!(ok_result["state"], "success", "ps replacer failed: {ok_result}");
        assert_eq!(ok_result["targetVersion"], "1.1.0");
        assert!(!install.join("Forkline-Preview.exe").exists());
        assert!(!install.join("forkline-git-editor.exe").exists());
        assert_eq!(fs::read(install.join("Forkline.exe")).expect("new main"), new_main);
        assert_eq!(
            fs::read(install.join("forkline-portable.json")).expect("portable cfg intact"),
            portable_cfg
        );
        assert_eq!(
            fs::read(data_dir.join("desktop-ui-preferences.json")).expect("prefs intact"),
            user_prefs
        );

        // 2. 真实 powershell.exe 演练升级期间清理被锁定的旧 forkline-git-editor.exe 触发自动回滚：Forkline.exe 必须从备份原子恢复，旧文件、forkline-portable.json 与 data/ 完好无损。
        let _ = fs::remove_file(&result_file);
        fs::write(install.join("forkline-git-editor.exe"), &old_editor).expect("replant legacy editor");
        let v2_main = make_dummy_pe(b"PS-V2-MAIN");
        fs::write(staging.join("Forkline.exe"), v2_main).expect("v2 main");

        let locked_editor = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(install.join("forkline-git-editor.exe"))
            .expect("lock legacy editor");

        let update_fail_dir = dir.0.join("update-fail");
        let ready_fail = update_fail_dir.join("helper-ready");
        let apply_fail = update_fail_dir.join("apply");
        let cancel_fail = update_fail_dir.join("cancel");
        let plan_fail = PortableReplacePlan {
            install_dir: install.to_string_lossy().into_owned(),
            staging_dir: staging.to_string_lossy().into_owned(),
            backup_dir: dir.0.join("backup-fail").to_string_lossy().into_owned(),
            data_dir: data_dir.to_string_lossy().into_owned(),
            parent_pid: dummy_pid,
            target_version: "1.2.0".into(),
            old_exe_name: "Forkline.exe".into(),
            new_exe_name: "Forkline.exe".into(),
            remove_files: replace::legacy_cleanup_files(
                &single_files,
                Some("Forkline.exe"),
                "Forkline.exe",
            ),
            files: single_files,
            result_file: result_file.to_string_lossy().into_owned(),
            ready_file: ready_fail.to_string_lossy().into_owned(),
            apply_file: apply_fail.to_string_lossy().into_owned(),
            cancel_file: cancel_fail.to_string_lossy().into_owned(),
            skip_relaunch: true,
            retry_attempts: 3,
            retry_delay_ms: 40,
        };

        spawn_detached_replacer(&update_fail_dir, &plan_fail).expect("spawn ps replacer fail");
        fs::write(apply_fail, b"ready").expect("signal fail apply");

        let fail_deadline = Instant::now() + Duration::from_secs(10);
        while !result_file.is_file() && Instant::now() < fail_deadline {
            thread::sleep(Duration::from_millis(50));
        }
        drop(locked_editor);

        let fail_result: Value =
            serde_json::from_slice(&fs::read(result_file).expect("read fail result"))
                .expect("parse fail result");
        assert_eq!(fail_result["state"], "error", "expected error: {fail_result}");
        assert_eq!(fail_result["rollbackState"], "complete", "expected rollback: {fail_result}");
        assert_eq!(
            fs::read(install.join("Forkline.exe")).expect("rolled back main"),
            new_main
        );
        assert_eq!(
            fs::read(install.join("forkline-git-editor.exe")).expect("intact editor"),
            old_editor
        );
        assert_eq!(
            fs::read(install.join("forkline-portable.json")).expect("portable cfg intact"),
            portable_cfg
        );
        assert_eq!(
            fs::read(data_dir.join("desktop-ui-preferences.json")).expect("prefs intact"),
            user_prefs
        );
    }
}
