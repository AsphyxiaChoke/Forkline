use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const ZOOM_FACTORS: [f64; 5] = [0.75, 0.8, 0.9, 1.0, 1.1];
pub const DEFAULT_ZOOM_FACTOR: f64 = 0.9;

pub const MAX_DESKTOP_PREFERENCE_VALUE_BYTES: usize = 128 * 1024;
pub const DESKTOP_PREFERENCE_KEYS: [&str; 10] = [
    "forkline-checkout-stashes",
    "forkline-history-columns",
    "forkline-inspector-w",
    "forkline-locale",
    "forkline-recovery-policy",
    "forkline-sidebar-w",
    "forkline-stage-h",
    "forkline-stage-columns",
    "forkline-theme",
    "forkline-ui-diagnostics-v1",
];

pub const MAX_RECENT_REPOSITORIES: usize = 10;
const MAX_REPOSITORY_PATH_CHARS: usize = 4096;
const MAX_REPOSITORY_NAME_CHARS: usize = 512;
const MAX_BRANCH_NAME_CHARS: usize = 1024;

pub const MIN_WINDOW_WIDTH: i32 = 800;
pub const MIN_WINDOW_HEIGHT: i32 = 640;

pub const PREFERENCES_FILE: &str = "desktop-ui-preferences.json";
pub const RECENT_REPOSITORIES_FILE: &str = "desktop-recent-repositories.json";
pub const ZOOM_FILE: &str = "desktop-preferences.json";
pub const WINDOW_STATE_FILE: &str = "desktop-window-state.json";
pub const PORTABLE_MARKER_FILE: &str = "forkline-portable.json";
pub const PORTABLE_ENV: &str = "FORKLINE_PORTABLE";
pub const DATA_DIR_ENV: &str = "FORKLINE_DATA_DIR";
pub const DEFAULT_PORTABLE: bool = cfg!(feature = "portable-default");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirs {
    pub data_dir: PathBuf,
    pub webview2_dir: PathBuf,
    pub portable: bool,
}

impl DataDirs {
    pub fn preferences_path(&self) -> PathBuf {
        self.data_dir.join(PREFERENCES_FILE)
    }

    pub fn recent_repositories_path(&self) -> PathBuf {
        self.data_dir.join(RECENT_REPOSITORIES_FILE)
    }

    pub fn zoom_path(&self) -> PathBuf {
        self.data_dir.join(ZOOM_FILE)
    }

    pub fn window_state_path(&self) -> PathBuf {
        self.data_dir.join(WINDOW_STATE_FILE)
    }
}

struct PortableMarkerConfig {
    portable: bool,
    data_dir: Option<PathBuf>,
}

fn parse_bool_env(value: Option<&str>) -> Option<bool> {
    let trimmed = value?.trim();
    if trimmed == "1" || trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed == "0" || trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn resolve_custom_data_dir(raw: &str, exe_dir: &Path) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() {
        candidate
    } else {
        exe_dir.join(candidate)
    }
}

fn read_portable_marker(exe_dir: &Path) -> Option<PortableMarkerConfig> {
    let candidates = [
        exe_dir.join(PORTABLE_MARKER_FILE),
        exe_dir.join("resources").join(PORTABLE_MARKER_FILE),
    ];
    let marker_path = candidates.into_iter().find(|p| p.is_file())?;
    let Ok(bytes) = fs::read(marker_path) else {
        return Some(PortableMarkerConfig {
            portable: true,
            data_dir: None,
        });
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
        return Some(PortableMarkerConfig {
            portable: true,
            data_dir: None,
        });
    };
    let portable = if let Some(flag) = parsed.get("portable").and_then(Value::as_bool) {
        flag
    } else if let Some(mode) = parsed.get("mode").and_then(Value::as_str) {
        let normalized = mode.trim();
        !(normalized.eq_ignore_ascii_case("installed")
            || normalized.eq_ignore_ascii_case("nsis")
            || normalized.eq_ignore_ascii_case("standard"))
    } else {
        true
    };
    let data_dir = parsed
        .get("dataDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| resolve_custom_data_dir(raw, exe_dir));
    Some(PortableMarkerConfig { portable, data_dir })
}

pub fn resolve_data_dir_with(
    exe_dir: Option<&Path>,
    appdata: Option<&Path>,
    portable_env: Option<&str>,
    data_dir_env: Option<&str>,
    default_portable: bool,
) -> DataDirs {
    let marker = exe_dir.and_then(read_portable_marker);
    let env_portable = parse_bool_env(portable_env);
    let portable = if let Some(flag) = env_portable {
        flag
    } else if let Some(ref cfg) = marker {
        cfg.portable
    } else {
        default_portable
    };

    let env_data_dir = data_dir_env
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| match exe_dir {
            Some(dir) => resolve_custom_data_dir(raw, dir),
            None => PathBuf::from(raw),
        });

    let marker_data_dir = if portable {
        marker.and_then(|cfg| cfg.data_dir)
    } else {
        None
    };

    let data_dir = if let Some(dir) = env_data_dir {
        dir
    } else if let Some(dir) = marker_data_dir {
        dir
    } else if portable {
        if let Some(dir) = exe_dir {
            dir.join("data")
        } else if let Some(dir) = appdata {
            dir.join("forkline")
        } else {
            PathBuf::from("data")
        }
    } else if let Some(dir) = appdata {
        dir.join("forkline")
    } else if let Some(dir) = exe_dir {
        dir.join("data")
    } else {
        PathBuf::from("data")
    };

    let webview2_dir = data_dir.join("webview2");
    DataDirs {
        data_dir,
        webview2_dir,
        portable,
    }
}

pub fn resolve_data_dir_from(
    exe_dir: Option<&Path>,
    appdata: Option<&Path>,
    portable_env: Option<&str>,
) -> DataDirs {
    resolve_data_dir_with(exe_dir, appdata, portable_env, None, DEFAULT_PORTABLE)
}

pub fn resolve_data_dir() -> DataDirs {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let portable_env = std::env::var(PORTABLE_ENV).ok();
    let data_dir_env = std::env::var(DATA_DIR_ENV).ok();
    resolve_data_dir_with(
        exe_dir.as_deref(),
        appdata.as_deref(),
        portable_env.as_deref(),
        data_dir_env.as_deref(),
        DEFAULT_PORTABLE,
    )
}

pub fn is_allowed_preference_key(key: &str) -> bool {
    DESKTOP_PREFERENCE_KEYS.contains(&key)
}

fn atomic_write_json(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let mut payload = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    payload.push(b'\n');

    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("desktop-store.json");
    let temp = path.with_file_name(format!(
        ".{file_name}.{}-{:016x}.tmp",
        std::process::id(),
        u64::from_le_bytes(nonce)
    ));

    let mut out = File::create_new(&temp).map_err(|e| e.to_string())?;
    let write_res = out.write_all(&payload).and_then(|_| out.sync_all());
    drop(out);

    let replace_res = write_res
        .map_err(|e| e.to_string())
        .and_then(|_| fs::rename(&temp, path).map_err(|e| e.to_string()));
    if replace_res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    replace_res
}

// ---------- UI Preferences (desktop-ui-preferences.json) ----------

fn normalize_preferences_map(raw: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(obj) = raw.as_object() else {
        return out;
    };
    for &key in &DESKTOP_PREFERENCE_KEYS {
        if let Some(stored) = obj.get(key).and_then(Value::as_str) {
            if stored.len() <= MAX_DESKTOP_PREFERENCE_VALUE_BYTES {
                out.insert(key.to_owned(), stored.to_owned());
            }
        }
    }
    out
}

pub fn read_preferences(path: &Path) -> BTreeMap<String, String> {
    let Ok(bytes) = fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeMap::new();
    };
    let Some(prefs) = parsed.get("preferences") else {
        return BTreeMap::new();
    };
    if !prefs.is_object() {
        return BTreeMap::new();
    }
    normalize_preferences_map(prefs)
}

pub fn write_preference(path: &Path, key: &str, value: &str) -> bool {
    if !is_allowed_preference_key(key) || value.len() > MAX_DESKTOP_PREFERENCE_VALUE_BYTES {
        return false;
    }
    let mut prefs = read_preferences(path);
    prefs.insert(key.to_owned(), value.to_owned());
    atomic_write_json(path, &json!({ "version": 1, "preferences": prefs })).is_ok()
}

pub fn remove_preference(path: &Path, key: &str) -> bool {
    if !is_allowed_preference_key(key) {
        return false;
    }
    let mut prefs = read_preferences(path);
    prefs.remove(key);
    atomic_write_json(path, &json!({ "version": 1, "preferences": prefs })).is_ok()
}

// ---------- Recent Repositories (desktop-recent-repositories.json) ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentRepository {
    pub path: String,
    pub name: String,
    pub branch: String,
    pub last_opened: String,
}

fn bounded_trimmed(value: Option<&str>, max_chars: usize) -> String {
    let Some(text) = value else {
        return String::new();
    };
    text.trim().chars().take(max_chars).collect()
}

fn normalized_repo_key(path: &str) -> String {
    bounded_trimmed(Some(path), MAX_REPOSITORY_PATH_CHARS)
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

// 轻量零依赖 ISO-8601 时间解析（用于按 lastOpened 排序和去重取新）。
fn parse_iso_timestamp_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't' | b' '))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let year: i64 = s.get(..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    let hour: u32 = s.get(11..13)?.parse().ok()?;
    let minute: u32 = s.get(14..16)?.parse().ok()?;
    let second: u32 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }

    let mut rest = s.get(19..).unwrap_or("");
    let mut millis: i64 = 0;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits: String = after_dot
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        rest = after_dot.get(digits.len()..).unwrap_or("");
        if !digits.is_empty() {
            let mut padded = digits;
            while padded.len() < 3 {
                padded.push('0');
            }
            millis = padded.get(..3)?.parse().ok()?;
        }
    }

    let mut tz_offset_secs: i64 = 0;
    if let Some(r) = rest.strip_prefix('Z').or_else(|| rest.strip_prefix('z')) {
        if !r.is_empty() {
            return None;
        }
    } else if !rest.is_empty() {
        let (sign, tz) = if let Some(t) = rest.strip_prefix('+') {
            (1i64, t)
        } else {
            let t = rest.strip_prefix('-')?;
            (-1i64, t)
        };
        let (tz_h, tz_m) = if let Some((h, m)) = tz.split_once(':') {
            (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?)
        } else if tz.len() == 4 {
            (tz.get(..2)?.parse::<i64>().ok()?, tz.get(2..4)?.parse::<i64>().ok()?)
        } else {
            return None;
        };
        if tz_h > 23 || tz_m > 59 {
            return None;
        }
        tz_offset_secs = sign * (tz_h * 3600 + tz_m * 60);
    }

    // Howard Hinnant civil-from-days 逆变换：精确计算自 1970-01-01 的天数。
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m_adj = i64::from(month) + if month > 2 { -3 } else { 9 };
    let doy = (153 * m_adj + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;

    let secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second))?
        .checked_sub(tz_offset_secs)?;
    secs.checked_mul(1000)?.checked_add(millis)
}

pub fn normalize_recent_repositories(value: &Value) -> Vec<RecentRepository> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    struct Entry {
        record: RecentRepository,
        time: i64,
        index: usize,
    }

    let mut dedup: HashMap<String, Entry> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let repo_path = bounded_trimmed(obj.get("path").and_then(Value::as_str), MAX_REPOSITORY_PATH_CHARS);
        if repo_path.is_empty() {
            continue;
        }
        let key = normalized_repo_key(&repo_path);
        if key.is_empty() {
            continue;
        }
        let raw_name = bounded_trimmed(obj.get("name").and_then(Value::as_str), MAX_REPOSITORY_NAME_CHARS);
        let name = if raw_name.is_empty() {
            repo_path.clone()
        } else {
            raw_name
        };
        let branch = bounded_trimmed(obj.get("branch").and_then(Value::as_str), MAX_BRANCH_NAME_CHARS);
        let raw_time = obj.get("lastOpened").and_then(Value::as_str).unwrap_or("");
        let parsed_time = parse_iso_timestamp_ms(raw_time);
        let last_opened = if parsed_time.is_some() {
            raw_time.trim().to_owned()
        } else {
            String::new()
        };
        let time = parsed_time.unwrap_or(0);
        let entry = Entry {
            record: RecentRepository {
                path: repo_path,
                name,
                branch,
                last_opened,
            },
            time,
            index,
        };
        let should_replace = dedup.get(&key).is_none_or(|prev| entry.time > prev.time);
        if should_replace {
            dedup.insert(key, entry);
        }
    }

    let mut entries: Vec<Entry> = dedup.into_values().collect();
    entries.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.index.cmp(&b.index)));
    entries
        .into_iter()
        .take(MAX_RECENT_REPOSITORIES)
        .map(|e| e.record)
        .collect()
}

pub fn read_recent_repositories(path: &Path) -> Vec<RecentRepository> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    if parsed.is_array() {
        return normalize_recent_repositories(&parsed);
    }
    match parsed.get("repositories") {
        Some(repos) if repos.is_array() => normalize_recent_repositories(repos),
        _ => Vec::new(),
    }
}

pub fn write_recent_repositories(path: &Path, value: &Value) -> Result<Vec<RecentRepository>, String> {
    let repositories = normalize_recent_repositories(value);
    atomic_write_json(path, &json!({ "version": 1, "repositories": repositories }))?;
    Ok(repositories)
}

// ---------- Desktop Zoom (desktop-preferences.json) ----------

pub fn normalize_zoom_factor(value: f64) -> f64 {
    if !value.is_finite() {
        return DEFAULT_ZOOM_FACTOR;
    }
    let mut closest = DEFAULT_ZOOM_FACTOR;
    for candidate in ZOOM_FACTORS {
        if (candidate - value).abs() < (closest - value).abs() {
            closest = candidate;
        }
    }
    closest
}

pub fn step_zoom_factor(value: f64, direction: i32) -> f64 {
    let current = normalize_zoom_factor(value);
    let idx = ZOOM_FACTORS
        .iter()
        .position(|&candidate| (candidate - current).abs() < 1e-6)
        .unwrap_or(2);
    let next = if direction > 0 {
        (idx + 1).min(ZOOM_FACTORS.len() - 1)
    } else if direction < 0 {
        idx.saturating_sub(1)
    } else {
        idx
    };
    ZOOM_FACTORS[next]
}

pub fn read_zoom_factor(path: &Path) -> f64 {
    let Ok(bytes) = fs::read(path) else {
        return DEFAULT_ZOOM_FACTOR;
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
        return DEFAULT_ZOOM_FACTOR;
    };
    parsed
        .get("zoomFactor")
        .and_then(Value::as_f64)
        .map(normalize_zoom_factor)
        .unwrap_or(DEFAULT_ZOOM_FACTOR)
}

pub fn write_zoom_factor(path: &Path, value: f64) -> Result<f64, String> {
    let normalized = normalize_zoom_factor(value);
    atomic_write_json(path, &json!({ "zoomFactor": normalized }))?;
    Ok(normalized)
}

// ---------- Window State (desktop-window-state.json) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub bounds: Option<WindowBounds>,
    pub is_maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            bounds: None,
            is_maximized: true,
        }
    }
}

fn valid_bounds(bounds: WindowBounds) -> Option<WindowBounds> {
    if bounds.width <= 0 || bounds.height <= 0 {
        return None;
    }
    Some(bounds)
}

fn intersection_area(a: WindowBounds, b: WindowBounds) -> i64 {
    let ax1 = i64::from(a.x);
    let ay1 = i64::from(a.y);
    let ax2 = ax1 + i64::from(a.width);
    let ay2 = ay1 + i64::from(a.height);

    let bx1 = i64::from(b.x);
    let by1 = i64::from(b.y);
    let bx2 = bx1 + i64::from(b.width);
    let by2 = by1 + i64::from(b.height);

    let w = (ax2.min(bx2) - ax1.max(bx1)).max(0);
    let h = (ay2.min(by2) - ay1.max(by1)).max(0);
    w.saturating_mul(h)
}

pub fn fit_bounds_to_work_area(bounds: WindowBounds, work_area: WindowBounds) -> WindowBounds {
    let min_w = MIN_WINDOW_WIDTH.min(work_area.width);
    let min_h = MIN_WINDOW_HEIGHT.min(work_area.height);
    let width = bounds.width.clamp(min_w, work_area.width);
    let height = bounds.height.clamp(min_h, work_area.height);
    let max_x = work_area.x.saturating_add(work_area.width - width);
    let max_y = work_area.y.saturating_add(work_area.height - height);
    let x = bounds.x.clamp(work_area.x, max_x);
    let y = bounds.y.clamp(work_area.y, max_y);
    WindowBounds {
        x,
        y,
        width,
        height,
    }
}

pub fn normalize_window_state(state: WindowState, work_areas: &[WindowBounds]) -> WindowState {
    let Some(bounds) = state.bounds.and_then(valid_bounds) else {
        return WindowState::default();
    };
    let mut best: Option<(WindowBounds, i64)> = None;
    for &area in work_areas {
        let Some(valid_area) = valid_bounds(area) else {
            continue;
        };
        let overlap = intersection_area(bounds, valid_area);
        if best.is_none_or(|(_, prev)| overlap > prev) {
            best = Some((valid_area, overlap));
        }
    }
    let Some((matched_area, overlap)) = best else {
        return WindowState::default();
    };
    if overlap == 0 {
        return WindowState::default();
    }
    WindowState {
        bounds: Some(fit_bounds_to_work_area(bounds, matched_area)),
        is_maximized: state.is_maximized,
    }
}

pub fn read_window_state(path: &Path, work_areas: &[WindowBounds]) -> WindowState {
    let Ok(bytes) = fs::read(path) else {
        return WindowState::default();
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
        return WindowState::default();
    };
    let bounds = parsed.get("bounds").and_then(|b| {
        let x = b.get("x")?.as_f64()?;
        let y = b.get("y")?.as_f64()?;
        let width = b.get("width")?.as_f64()?;
        let height = b.get("height")?.as_f64()?;
        if ![x, y, width, height].iter().all(|v| v.is_finite()) {
            return None;
        }
        valid_bounds(WindowBounds {
            x: x.round() as i32,
            y: y.round() as i32,
            width: width.round() as i32,
            height: height.round() as i32,
        })
    });
    let is_maximized = parsed
        .get("isMaximized")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    normalize_window_state(
        WindowState {
            bounds,
            is_maximized,
        },
        work_areas,
    )
}

pub fn write_window_state(path: &Path, state: WindowState) -> Result<(), String> {
    let bounds = state.bounds.and_then(valid_bounds);
    atomic_write_json(
        path,
        &json!({
            "bounds": bounds,
            "isMaximized": state.is_maximized
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "forkline-store-{tag}-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resolve_data_dir_supports_portable_default_markers_and_env_overrides() {
        let dir = TempDir::new("resolve");
        let exe = dir.0.join("bin");
        let appdata = dir.0.join("appdata");
        fs::create_dir_all(&exe).expect("exe dir");

        // 1. 默认非便携构建（NSIS 安装版）：无 marker 时走 %APPDATA%\forkline；即便同目录已存在 data/ 也不得误切便携模式。
        let installed = resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, false);
        assert!(!installed.portable);
        assert_eq!(installed.data_dir, appdata.join("forkline"));
        assert_eq!(installed.webview2_dir, appdata.join("forkline").join("webview2"));

        fs::create_dir_all(exe.join("data")).expect("preexisting local data dir");
        let installed_with_local_data =
            resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, false);
        assert!(!installed_with_local_data.portable);
        assert_eq!(installed_with_local_data.data_dir, appdata.join("forkline"));
        assert_eq!(
            installed_with_local_data.webview2_dir,
            appdata.join("forkline").join("webview2")
        );
        fs::remove_dir(exe.join("data")).expect("remove local data dir");

        // 2. portable-default 构建：空目录且无 forkline-portable.json 自动进入便携模式 (<exe_dir>/data)。
        let portable_default = resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, true);
        assert!(portable_default.portable);
        assert_eq!(portable_default.data_dir, exe.join("data"));
        assert_eq!(portable_default.webview2_dir, exe.join("data").join("webview2"));

        // 3. 当前编译特性与 resolve_data_dir_from 保持一致。
        let compiled_default = resolve_data_dir_from(Some(&exe), Some(&appdata), None);
        assert_eq!(compiled_default.portable, DEFAULT_PORTABLE);

        // 4. FORKLINE_PORTABLE=1 / 0 显式覆盖编译期默认值。
        let env_portable = resolve_data_dir_with(Some(&exe), Some(&appdata), Some("1"), None, false);
        assert!(env_portable.portable);
        assert_eq!(env_portable.data_dir, exe.join("data"));

        let env_disable = resolve_data_dir_with(Some(&exe), Some(&appdata), Some("0"), None, true);
        assert!(!env_disable.portable);
        assert_eq!(env_disable.data_dir, appdata.join("forkline"));

        // 5. FORKLINE_DATA_DIR 环境变量最高优先级覆盖数据目录（支持绝对与相对路径）。
        let custom_env_abs = dir.0.join("custom-env-data");
        let env_dir = resolve_data_dir_with(
            Some(&exe),
            Some(&appdata),
            None,
            Some(&custom_env_abs.to_string_lossy()),
            true,
        );
        assert!(env_dir.portable);
        assert_eq!(env_dir.data_dir, custom_env_abs);
        assert_eq!(env_dir.webview2_dir, custom_env_abs.join("webview2"));

        // 6. 同目录已有 forkline-portable.json 支持自定义 dataDir 与 portable: false/true 显式覆盖。
        fs::write(
            exe.join(PORTABLE_MARKER_FILE),
            br#"{"portable": true, "dataDir": "profile-data"}"#,
        )
        .expect("marker custom dataDir");
        let marker_custom = resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, false);
        assert!(marker_custom.portable);
        assert_eq!(marker_custom.data_dir, exe.join("profile-data"));

        fs::write(exe.join(PORTABLE_MARKER_FILE), br#"{"portable": false}"#)
            .expect("marker portable false");
        let marker_disabled = resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, true);
        assert!(!marker_disabled.portable);
        assert_eq!(marker_disabled.data_dir, appdata.join("forkline"));

        // portable: false 或 mode: "installed" 同时含 dataDir 时必须屏蔽 marker dataDir 并回落 %APPDATA%\forkline。
        fs::write(
            exe.join(PORTABLE_MARKER_FILE),
            br#"{"portable": false, "dataDir": "profile-data"}"#,
        )
        .expect("marker portable false with dataDir");
        let marker_disabled_with_dir =
            resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, true);
        assert!(!marker_disabled_with_dir.portable);
        assert_eq!(marker_disabled_with_dir.data_dir, appdata.join("forkline"));

        fs::write(
            exe.join(PORTABLE_MARKER_FILE),
            br#"{"mode": "installed", "dataDir": "profile-data"}"#,
        )
        .expect("marker mode installed with dataDir");
        let marker_installed_with_dir =
            resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, true);
        assert!(!marker_installed_with_dir.portable);
        assert_eq!(marker_installed_with_dir.data_dir, appdata.join("forkline"));

        // 7. 旧版空 {} marker 仍向后兼容启用便携模式。
        fs::write(exe.join(PORTABLE_MARKER_FILE), b"{}").expect("legacy marker");
        let marker_legacy = resolve_data_dir_with(Some(&exe), Some(&appdata), None, None, false);
        assert!(marker_legacy.portable);
        assert_eq!(marker_legacy.data_dir, exe.join("data"));
    }

    #[test]
    fn preferences_enforce_whitelist_128kib_limit_and_atomic_write() {
        let dir = TempDir::new("prefs");
        let file = dir.0.join(PREFERENCES_FILE);

        assert!(write_preference(&file, "forkline-theme", "graphite"));
        assert!(write_preference(&file, "forkline-locale", "en"));
        assert!(!write_preference(&file, "evil-unknown-key", "1"));
        assert!(!write_preference(
            &file,
            "forkline-theme",
            &"a".repeat(MAX_DESKTOP_PREFERENCE_VALUE_BYTES + 1)
        ));
        // 多字节中文按 UTF-8 字节数计，不能超过 128 KiB。
        let oversized_cjk = "中".repeat(MAX_DESKTOP_PREFERENCE_VALUE_BYTES / 3 + 2);
        assert!(!write_preference(&file, "forkline-ui-diagnostics-v1", &oversized_cjk));

        let read = read_preferences(&file);
        assert_eq!(read.get("forkline-theme").map(String::as_str), Some("graphite"));
        assert_eq!(read.get("forkline-locale").map(String::as_str), Some("en"));
        assert!(!read.contains_key("evil-unknown-key"));

        assert!(remove_preference(&file, "forkline-locale"));
        assert!(!remove_preference(&file, "evil-unknown-key"));
        let after = read_preferences(&file);
        assert!(!after.contains_key("forkline-locale"));
        assert_eq!(after.get("forkline-theme").map(String::as_str), Some("graphite"));
    }

    #[test]
    fn recent_repositories_deduplicate_windows_paths_sort_desc_and_cap_at_10() {
        let dir = TempDir::new("recent");
        let file = dir.0.join(RECENT_REPOSITORIES_FILE);

        let mut rows = vec![
            json!({"path": "D:\\Work\\Demo\\", "name": "DemoOld", "branch": "main", "lastOpened": "2026-12-30T10:00:00.000Z"}),
            json!({"path": "d:/work/demo", "name": "DemoNew", "branch": "dev", "lastOpened": "2026-12-31T12:00:00.000Z"}),
        ];
        for i in 0..12 {
            rows.push(json!({
                "path": format!("C:\\repos\\r{i}"),
                "name": format!("r{i}"),
                "branch": "main",
                "lastOpened": format!("2026-12-{:02}T08:00:00Z", 10 + i)
            }));
        }

        let written = write_recent_repositories(&file, &Value::Array(rows)).expect("write recent");
        assert_eq!(written.len(), MAX_RECENT_REPOSITORIES);
        assert_eq!(written[0].name, "DemoNew");
        assert_eq!(written[0].branch, "dev");

        let reloaded = read_recent_repositories(&file);
        assert_eq!(reloaded, written);
    }

    #[test]
    fn zoom_snaps_steps_and_persists() {
        let dir = TempDir::new("zoom");
        let file = dir.0.join(ZOOM_FILE);
        assert_eq!(read_zoom_factor(&file), DEFAULT_ZOOM_FACTOR);
        assert_eq!(normalize_zoom_factor(0.82), 0.8);
        assert_eq!(normalize_zoom_factor(f64::NAN), DEFAULT_ZOOM_FACTOR);
        assert_eq!(step_zoom_factor(0.9, 1), 1.0);
        assert_eq!(step_zoom_factor(1.1, 1), 1.1);
        assert_eq!(step_zoom_factor(0.75, -1), 0.75);

        let saved = write_zoom_factor(&file, 1.04).expect("save zoom");
        assert_eq!(saved, 1.0);
        assert_eq!(read_zoom_factor(&file), 1.0);
    }

    #[test]
    fn window_state_fits_to_active_monitor_and_discards_disconnected_display() {
        let dir = TempDir::new("winstate");
        let file = dir.0.join(WINDOW_STATE_FILE);
        let displays = [
            WindowBounds { x: 0, y: 0, width: 1920, height: 1040 },
            WindowBounds { x: 1920, y: 0, width: 1280, height: 720 },
        ];

        // 副屏上略微越界的窗口应被校正回副屏工作区。
        let second_screen = WindowState {
            bounds: Some(WindowBounds { x: 2500, y: 100, width: 1200, height: 700 }),
            is_maximized: false,
        };
        write_window_state(&file, second_screen).expect("write state");
        let restored = read_window_state(&file, &displays);
        assert!(!restored.is_maximized);
        assert_eq!(
            restored.bounds,
            Some(WindowBounds { x: 2000, y: 20, width: 1200, height: 700 })
        );

        // 副屏断开后仅剩主屏，失效坐标必须丢弃并回退默认最大化。
        let primary_only = [displays[0]];
        let fallback = read_window_state(&file, &primary_only);
        assert_eq!(fallback, WindowState::default());
    }

    #[test]
    fn corrupt_store_files_fall_back_safely_and_legacy_array_recent_repos_load() {
        let dir = TempDir::new("corrupt");
        let bad_prefs = dir.0.join(PREFERENCES_FILE);
        let bad_zoom = dir.0.join(ZOOM_FILE);
        let bad_win = dir.0.join(WINDOW_STATE_FILE);
        let legacy_recent = dir.0.join(RECENT_REPOSITORIES_FILE);

        fs::write(&bad_prefs, b"{broken json").expect("write bad prefs");
        fs::write(&bad_zoom, b"not-json").expect("write bad zoom");
        fs::write(&bad_win, b"{\"bounds\": \"bad\"}").expect("write bad win");
        fs::write(
            &legacy_recent,
            r#"[{"path":"D:\\A","name":"A","branch":"main","lastOpened":"2026-12-31T10:00:00+08:00"},{"path":"D:\\B","name":"B","branch":"dev","lastOpened":"2026-12-31T03:00:00Z"}]"#,
        )
        .expect("write legacy recent");

        assert!(read_preferences(&bad_prefs).is_empty());
        assert_eq!(read_zoom_factor(&bad_zoom), DEFAULT_ZOOM_FACTOR);
        assert_eq!(read_window_state(&bad_win, &[]), WindowState::default());

        // 03:00Z (11:00+08:00) 晚于 10:00+08:00，B 应排在前面。
        let repos = read_recent_repositories(&legacy_recent);
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].name, "B");
        assert_eq!(repos[1].name, "A");
    }
}
