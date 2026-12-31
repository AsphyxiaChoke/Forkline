use serde_json::{json, Value};
use std::path::PathBuf;
use std::fs;
use std::path::Path;

mod branches;
mod files;
mod worktree;
mod writes;
mod git;
pub mod git_editor;
mod state;
mod history;
mod patch;
mod actions;
mod sync;
mod recovery;
mod auth;

pub use git::Desktop;
type Result<T> = std::result::Result<T, String>;

// HEAD 无法直接识别时，由原服务继续用 Git 查询符号引用。
pub fn read_head(git_dir: String) -> String {
    let Ok(head) = fs::read_to_string(Path::new(&git_dir).join("HEAD")) else {
        return String::new();
    };
    let head = head.trim();
    if let Some(target) = head.strip_prefix("ref:") {
        if target.starts_with(char::is_whitespace) {
            return target.trim_start().strip_prefix("refs/heads/").unwrap_or("").to_owned();
        }
    }
    if (40..=64).contains(&head.len()) && head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return "detached HEAD".to_owned();
    }
    String::new()
}

pub fn log_args(selected: String, limit: u32, format: String) -> Vec<String> {
    let mut args = vec![
        "log".into(),
        "--graph".into(),
        "--topo-order".into(),
        // 多取一条判断能否继续向下翻页。
        format!("--max-count={}", limit + 1),
        "--date=relative".into(),
        format!("--pretty=format:%x00{format}"),
    ];
    if selected.is_empty() {
        args.extend(["--branches".into(), "--remotes".into()]);
    } else {
        args.extend(["--first-parent".into(), selected]);
    }
    args
}

#[derive(serde::Serialize)]
pub struct Commit {
    pub sha: String,
    pub short: String,
    pub author: String,
    pub time: String,
    pub message: String,
    pub refs: String,
    pub parents: Vec<String>,
    pub lane: u32,
    pub color: String,
    pub files: Vec<String>,
    pub diff: Vec<String>,
}

pub fn parse_log(output: String, colors: Vec<String>) -> Result<Vec<Commit>> {
    if colors.is_empty() {
        return Err(String::from("缺少图谱颜色"));
    }
    let mut commits = Vec::new();
    for line in output.lines() {
        // 图谱连线也会占一行，只有带字段分隔符的行才是提交。
        let Some((graph, data)) = line.split_once('\0') else { continue };
        let fields: Vec<_> = data.split('\0').collect();
        if fields.len() < 7 {
            continue;
        }
        let lane = (graph.find('*').unwrap_or(0) / 2).min(colors.len() - 1);
        commits.push(Commit {
            sha: fields[0].into(),
            short: fields[1].into(),
            author: if fields[2].is_empty() { "unknown" } else { fields[2] }.into(),
            time: fields[3].into(),
            message: if fields[4].is_empty() { "(无提交信息)" } else { fields[4] }.into(),
            refs: fields[5].into(),
            parents: fields[6].split(' ').filter(|s| !s.is_empty()).map(String::from).collect(),
            lane: lane as u32,
            color: colors[lane].clone(),
            files: Vec::new(),
            diff: Vec::new(),
        });
    }
    Ok(commits)
}

pub struct RefDetails {
    pub branch_output: String,
    pub tracking_output: String,
    pub branch_meta_output: String,
    pub remote_meta_output: String,
    pub tag_output: String,
}

pub fn split_repository_ref_details(output: String) -> RefDetails {
    let mut branches = Vec::new();
    let mut tracking = Vec::new();
    let mut local = Vec::new();
    let mut remote = Vec::new();
    let mut tags = Vec::new();
    for line in output.lines() {
        // 第 11 列是主题，可能含制表符。
        let mut parts = line.splitn(11, '\t');
        let fields: [&str; 11] = std::array::from_fn(|_| parts.next().unwrap_or(""));
        let full = fields[0].trim();
        let name = fields[1].trim();
        if name.is_empty() {
            continue;
        }
        if full.starts_with("refs/heads/") {
            branches.push(full);
            tracking.push([name, fields[8], fields[9]].join("\t"));
            local.push([name, fields[2], fields[3], fields[4], fields[5], fields[10]].join("\t"));
        } else if full.starts_with("refs/remotes/") {
            branches.push(full);
            remote.push([name, fields[2], fields[3]].join("\t"));
        } else if full.starts_with("refs/tags/") {
            tags.push([name, fields[2], fields[3], fields[6], fields[10], fields[7]].join("\t"));
        }
    }
    RefDetails {
        branch_output: branches.join("\n"),
        tracking_output: tracking.join("\n"),
        branch_meta_output: local.join("\n"),
        remote_meta_output: remote.join("\n"),
        tag_output: tags.join("\n"),
    }
}

use git::{Repo, now};

struct Temp(PathBuf);

impl Temp {
    fn write(content: &[u8]) -> Result<Self> {
        use std::io::Write;
        let key = getrandom::u64().map_err(|e|e.to_string())?;
        let path = std::env::temp_dir().join(format!("forkline-{key:016x}.tmp"));
        let mut file = fs::File::create_new(&path).map_err(|e|e.to_string())?;
        let temp = Self(path);
        let result = file.write_all(content);
        drop(file);
        result.map_err(|e|e.to_string())?;
        Ok(temp)
    }

    fn path(&self) -> String { self.0.to_string_lossy().into_owned() }
}

impl Drop for Temp {
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}

trait Field {
    fn s(&self, key: &str) -> &str;
    fn flag(&self, key: &str) -> bool;
    fn rows(&self, key: &str) -> &[Value];
}

impl Field for Value {
    fn s(&self, key: &str) -> &str { self[key].as_str().unwrap_or_default() }
    fn flag(&self, key: &str) -> bool { self[key] == true }
    fn rows(&self, key: &str) -> &[Value] { self[key].as_array().map(Vec::as_slice).unwrap_or_default() }
}

fn normalized(path: &str) -> String {
    path.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn name(text: &str) -> Result<&str> {
    let value = text.trim();
    if value.is_empty() || value.starts_with('-') || value.contains("..") || value.contains("@{")
        || value.contains(['\\', ':', '~', '^', '?', '*', '[']) || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("引用名称不合法，请刷新后重试。".into());
    }
    Ok(value)
}

fn oid(text: &str) -> Result<&str> {
    if !(7..=64).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("提交 SHA 不合法".into());
    }
    Ok(text)
}

fn file_name(text: &str) -> Result<String> {
    let file = text.replace('\\', "/");
    if file.is_empty() || file.contains(['\0', ':']) || file.split('/').any(|part| {
        matches!(part, "" | "." | "..") || part.trim_end_matches([' ', '.']).eq_ignore_ascii_case(".git")
    }) {
        return Err("文件路径不合法".into());
    }
    Ok(file)
}

fn output(text: impl Into<String>) -> Value {
    json!({"ok":true, "output":text.into()})
}

pub(crate) fn local_time_checked(millis: u64) -> Option<String> {
    use windows_sys::Win32::{Foundation::*, System::Time::*};
    let ticks = millis.checked_add(11_644_473_600_000)?.checked_mul(10_000)?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut t = SYSTEMTIME::default();
    let converted = unsafe {
        FileTimeToSystemTime(&file, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut t) != 0
    };
    if !converted {
        return None;
    }
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    ))
}

fn local_time(millis: u64) -> String {
    local_time_checked(millis).unwrap_or_else(|| "1970-01-01 00:00:00".to_owned())
}

fn is_long_running_action(action: &str) -> bool {
    matches!(
        action,
        "fetch"
            | "fetchRemote"
            | "push"
            | "pull"
            | "pullRebase"
            | "forcePushLease"
            | "cloneRepository"
            | "initSubmodules"
            | "updateSubmodules"
    )
}

struct ActiveOpGuard<'a> {
    desktop: &'a Desktop,
    id: u64,
    record_log: bool,
    finished: bool,
}

impl<'a> ActiveOpGuard<'a> {
    fn new(desktop: &'a Desktop, id: u64, record_log: bool) -> Self {
        Self { desktop, id, record_log, finished: false }
    }

    fn finalize(&mut self, result: Option<&Result<Value>>) -> bool {
        if self.finished {
            return false;
        }
        self.finished = true;
        let mut state = self.desktop.lock_state();
        state.active_long_running = false;
        let Some(mut op) = state.active.take() else {
            return false;
        };
        let cancelled = op.flag("cancelRequested");
        if self.record_log {
            let end = now();
            op["finishedAt"] = json!(end);
            op["time"] = json!(local_time(end));
            op["durationMs"] = json!(end.saturating_sub(op["startedAt"].as_u64().unwrap_or(0)));
            let (status, detail) = if cancelled {
                ("cancelled", "操作已取消")
            } else {
                match result {
                    Some(Ok(v)) => ("success", v.s("output")),
                    Some(Err(e)) => ("error", e.as_str()),
                    None => ("error", "内部状态异常，操作已安全中止。"),
                }
            };
            op["status"] = json!(status);
            op["summary"] = json!(git::display_text(detail).chars().take(700).collect::<String>());
            op["id"] = json!(format!("{end}-{}", self.id));
            state.log.insert(0, op);
            state.log.truncate(40);
        }
        cancelled
    }

    fn finish(mut self, result: Result<Value>) -> Result<Value> {
        let cancelled = self.finalize(Some(&result));
        if cancelled {
            return Ok(json!({"cancelled": true, "error": "操作已取消"}));
        }
        result
    }
}

impl Drop for ActiveOpGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.finalize(None);
        }
    }
}

impl Desktop {
    fn validate_repo_context(page: &str, expected: &str, current: &str) -> Result<()> {
        if page != "open" && page != "browse" {
            if !expected.is_empty() && normalized(expected) != normalized(current) {
                return Err("页面仓库已经切换，请刷新或重新打开目标仓库后再操作。".into());
            }
            if !current.is_empty()
                && expected.is_empty()
                && matches!(
                    page,
                    "action"
                        | "worktree-file"
                        | "commit-file"
                        | "reflog"
                        | "auth-diagnostics"
                        | "system-credentials/open"
                )
            {
                return Err("页面缺少仓库上下文。请刷新后再试。".into());
            }
        }
        Ok(())
    }

    pub fn request(&self, req: Value) -> Value {
        let page = req.s("path").trim_start_matches("/api/");
        let mut response = self.dispatch(page, &req).unwrap_or_else(|error| json!({"error":error}));
        if matches!(page,"action" | "operations" | "operations/cancel" | "state" | "open") || response.get("error").is_some() {
            let state = self.lock_state();
            response["operationLog"] = json!(state.log);
            let mut running = Vec::new();
            if let Some(mut op) = state.active.clone() {
                let elapsed = now().saturating_sub(op["startedAt"].as_u64().unwrap_or(0));
                op["durationMs"] = json!(elapsed);
                op["elapsed"] = json!(format!("{} 秒",elapsed/1000));
                op["id"] = json!(op["id"].to_string());
                if op.flag("cancelRequested") { op["cancellable"] = json!(false); }
                else if op["pid"] != 0 { op["phase"] = json!("running"); }
                running.push(op);
            }
            response["runningOperations"] = json!(running);
        }
        response
    }

    fn dispatch(&self, page: &str, req: &Value) -> Result<Value> {
        let body = &req["body"];
        let query = &req["query"];
        let post = req.s("method") == "POST";
        if post != matches!(page,"open"|"action"|"operations/cancel"|"system-credentials/open"|"history-rewrite-queue-preview"|"app-update/install")
            && page != "worktree-file" {
            return Err("请求方式不合法".into());
        }
        // 免锁控制面：绝不阻塞在仓库读写锁上，确保长任务期间进度查询、取消和浏览畅通。
        match page {
            "operations" => return Ok(json!({})),
            "operations/cancel" => return self.cancel(body["id"].as_u64().or_else(|| body.s("id").parse().ok()).unwrap_or_default()),
            "app-update/status" => {
                let consume = matches!(
                    query.s("consume").to_ascii_lowercase().as_str(),
                    "1" | "true"
                );
                return Ok(self.updater().read_update_result(consume));
            }
            "app-update" => return Ok(self.updater().read_api_update()),
            "app-update/install" => return Err("请通过设置页桌面更新器执行更新。".into()),
            "browse" => {
                let current_repo = self.lock_state().repo.clone();
                return files::browse(query.s("path"), &current_repo);
            }
            "system-credentials/open" => {
                let current_repo = self.lock_state().repo.clone();
                Self::validate_repo_context(page, req.s("repo"), &current_repo)?;
                return auth::open_credentials();
            }
            _ => {}
        }

        let writing = matches!(page, "action" | "open") || (post && page == "worktree-file");
        if writing {
            let (mut repo, op_guard) = {
                let mut state = self.lock_state();
                Self::validate_repo_context(page, req.s("repo"), &state.repo)?;
                if state.active.is_some() {
                    return Err("当前还有 Git 操作正在执行，请等待完成后再继续。".into());
                }
                state.serial += 1;
                let id = state.serial;
                let action = if page == "action" { body.s("action") } else { page };
                let long_running = is_long_running_action(action);
                let start = now();
                state.active_long_running = long_running;
                state.active = Some(json!({
                    "id": id,
                    "action": action,
                    "label": actions::label(action),
                    "command": "",
                    "phase": "preparing",
                    "startedAt": start,
                    "startedTime": local_time(start),
                    "pid": 0,
                    "outputTail": "",
                    "cancellable": long_running,
                    "cancelSupported": long_running,
                    "cancelRequested": false
                }));
                let repo = Repo { host: self, path: state.repo.clone(), id };
                (repo, ActiveOpGuard::new(self, id, page == "action"))
            };
            let _write_lock = self.write_repo();
            repo.path = self.lock_state().repo.clone();
            let result = repo.handle(page, query, body, post);
            let finished = op_guard.finish(result);
            drop(_write_lock);
            return finished;
        }

        let _read_lock = self.acquire_repo_read()?;
        let repo = {
            let state = self.lock_state();
            Self::validate_repo_context(page, req.s("repo"), &state.repo)?;
            Repo { host: self, path: state.repo.clone(), id: 0 }
        };
        repo.handle(page, query, body, post)
    }
}

impl Repo<'_> {
    fn handle(&self, page: &str, q: &Value, b: &Value, post: bool) -> Result<Value> {
        if page == "open" { return self.open(b.s("path"), b.flag("progressive")); }
        if page == "browse" { return files::browse(q.s("path"), &self.path); }
        if page == "action" && matches!(b.s("action"),"cloneRepository"|"initRepository") {
            return self.setup_repo(b);
        }
        if self.path.is_empty() { return state::sample(page, q); }
        match page {
            "action" => self.action(b),
            "state" | "open-details" | "ref-state" | "state-details" => self.repository_state(page,q),
            "worktree" => self.worktree(q),
            "sync-state" => self.sync_panel(),
            "auth-diagnostics" => self.diagnostics(matches!(q.s("refresh"),"1"|"true")),
            "system-credentials/open" => auth::open_credentials(),
            "reflog" => Ok(json!({"reflogEntries": self.reflog()?})),
            "worktree-file" if post => self.save(b),
            "worktree-file" | "commit-file" | "worktree-diff" => self.file_view(page,q),
            "commit" | "patch" | "file-history" | "file-blame" | "compare" | "stash" => self.history(page,q),
            "history-rewrite-preview" => self.preview(q, false),
            "history-rewrite-queue-preview" => self.preview(b, true),
            _ => Err("未知请求".into()),
        }
    }

    fn open(&self, path: &str, progressive: bool) -> Result<Value> {
        let path = files::resolve(path)?;
        if !path.is_dir() { return Err("请选择文件夹".into()); }
        let root = self.at(&path.to_string_lossy()).value(&["rev-parse","--show-toplevel"])
            .map_err(|_| "请选择有效的 Git 仓库。")?.replace('/', "\\");
        let state = self.at(&root).repository_state(if progressive { "progressive" } else { "state" }, &Value::Null)?;
        self.host.lock_state().repo = root;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    #[test]
    fn local_time_checked_formats_valid_timestamp_and_guards_overflow() {
        let formatted = local_time_checked(1_700_000_000_000).expect("valid timestamp");
        assert_eq!(formatted.len(), 19);
        assert!(formatted.starts_with("2023-11-"));
        assert!(local_time_checked(u64::MAX).is_none());
        assert_eq!(local_time(u64::MAX), "1970-01-01 00:00:00");
    }

    #[test]
    fn active_op_guard_clears_active_state_after_panic() {
        let desktop = Desktop::new().expect("git installed");
        {
            let mut state = desktop.lock_state();
            state.serial = 1;
            state.active_long_running = true;
            state.active = Some(json!({
                "id": 1,
                "action": "commit",
                "label": "创建提交",
                "startedAt": now(),
                "cancelRequested": false
            }));
        }

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = ActiveOpGuard::new(&desktop, 1, true);
            panic!("simulated panic during write");
        }));
        assert!(panicked.is_err());

        let state = desktop.lock_state();
        assert!(state.active.is_none());
        assert!(!state.active_long_running);
        assert_eq!(state.log.len(), 1);
        assert_eq!(state.log[0]["status"], "error");
        assert!(state.log[0]["summary"].as_str().unwrap_or("").contains("异常"));
    }

    #[test]
    fn repo_rw_blocks_reads_during_short_write_and_unblocks_after() {
        let desktop = Arc::new(Desktop::new().expect("git installed"));
        let barrier = Arc::new(Barrier::new(2));
        let write_guard = desktop.write_repo();

        let d_reader = Arc::clone(&desktop);
        let b_reader = Arc::clone(&barrier);
        let reader = std::thread::spawn(move || {
            b_reader.wait();
            let started = Instant::now();
            let _read_guard = d_reader.acquire_repo_read().expect("short write read succeeds");
            started.elapsed()
        });

        barrier.wait();
        std::thread::sleep(Duration::from_millis(90));
        drop(write_guard);

        let waited = reader.join().expect("reader thread joined");
        assert!(
            waited >= Duration::from_millis(70),
            "reader must wait until short write finishes, waited {waited:?}"
        );
    }

    #[test]
    fn long_running_write_returns_busy_for_reads_while_control_plane_never_blocks() {
        let desktop = Arc::new(Desktop::new().expect("git installed"));
        {
            let mut state = desktop.lock_state();
            state.serial = 42;
            state.active_long_running = true;
            state.active = Some(json!({
                "id": 42,
                "action": "fetch",
                "label": "抓取远端",
                "startedAt": now(),
                "pid": 0,
                "cancellable": true,
                "cancelSupported": true,
                "cancelRequested": false
            }));
        }
        let _write_guard = desktop.write_repo();

        // 控制面请求不得阻塞在 repo_rw 上。
        let ops_started = Instant::now();
        let ops = desktop.request(json!({"path": "/api/operations", "method": "GET"}));
        assert!(ops_started.elapsed() < Duration::from_millis(50));
        assert_eq!(ops["runningOperations"].as_array().map(Vec::len), Some(1));

        let cancel_started = Instant::now();
        let cancelled = desktop.request(json!({
            "path": "/api/operations/cancel",
            "method": "POST",
            "body": {"id": 42}
        }));
        assert!(cancel_started.elapsed() < Duration::from_millis(50));
        assert_eq!(cancelled["ok"], true);

        // 读请求在长任务持写锁时应快速返回忙碌错误，避免线程堆积。
        let read_started = Instant::now();
        let read_err = desktop.acquire_repo_read().expect_err("long write should return busy");
        assert!(read_err.contains("正在执行"));
        assert!(read_started.elapsed() < Duration::from_millis(400));
    }

    #[test]
    fn parse_status_handles_renames_conflicts_and_untracked() {
        let raw = "R  新名.txt\0旧名.txt\0UU 冲突.txt\0?? 未跟踪.txt\0MM 改动.txt\0";
        let files = worktree::parse_status(raw.to_owned());
        assert_eq!(files.len(), 4);
        assert_eq!(files[0].file, "新名.txt");
        assert_eq!(files[0].previous_file, "旧名.txt");
        assert_eq!(files[0].state, "R");
        assert!(files[0].staged);
        assert!(files[1].conflict);
        assert_eq!(files[1].state, "C");
        assert_eq!(files[2].index_status, "?");
        assert!(files[2].unstaged);
        assert!(files[3].staged && files[3].unstaged);
    }

    #[test]
    fn parse_index_sorts_multi_stage_conflict_entries() {
        let raw = "100644 bbb 3\tconflict.txt\x00100644 aaa 1\tconflict.txt\x00100644 ccc 2\tconflict.txt\0";
        let parsed = worktree::parse_index(vec![raw.to_owned()]);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0][0], "conflict.txt");
        assert_eq!(parsed[0][1], "100644:aaa:1,100644:bbb:3,100644:ccc:2");
    }

    #[test]
    fn parse_log_extracts_lanes_and_rejects_empty_colors() {
        assert!(parse_log(String::new(), vec![]).is_err());
        let raw = "| * \x001234567890abcdef\x001234567\0作者\x001 hour ago\0修复\0HEAD -> main\0abcdef0 1111111\n|/\n";
        let commits = parse_log(raw.to_owned(), vec!["#111".into(), "#222".into()]).expect("parse log");
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].lane, 1);
        assert_eq!(commits[0].color, "#222");
        assert_eq!(commits[0].parents, ["abcdef0", "1111111"]);
    }

    #[test]
    fn split_repository_ref_details_separates_heads_remotes_and_tags() {
        let raw = concat!(
            "refs/heads/main\tmain\taaaaaaa\taaa\t1h\t100\t\tcommit\torigin/main\t[ahead 1]\tsubject\twith\ttab\n",
            "refs/remotes/origin/main\torigin/main\tbbbbbbb\tbbb\t2h\t90\t\tcommit\t\t\tremote subj\n",
            "refs/tags/v1.0.0\tv1.0.0\tccccccc\tccc\t\t\t3h\ttag\t\t\trelease\n"
        );
        let details = split_repository_ref_details(raw.to_owned());
        assert!(details.branch_output.contains("refs/heads/main"));
        assert!(details.branch_output.contains("refs/remotes/origin/main"));
        assert!(details.tracking_output.contains("main\torigin/main\t[ahead 1]"));
        assert!(details.branch_meta_output.contains("subject\twith\ttab"));
        assert!(details.remote_meta_output.contains("origin/main\tbbbbbbb\tbbb"));
        assert!(details.tag_output.contains("v1.0.0\tccccccc\tccc\t3h\trelease\ttag"));
    }

    #[test]
    fn api_app_update_and_status_use_real_update_manager_without_tauri_stub() {
        use forkline_backend::updater::{UpdateManager, UpdaterConfig};
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
        let port = listener.local_addr().expect("addr").port();
        let base = format!("http://127.0.0.1:{port}");
        let body = serde_json::to_vec(&json!({
            "tag_name": "v1.1.0",
            "name": "Forkline v1.1.0",
            "html_url": "https://github.com/AsphyxiaChoke/Forkline/releases/tag/v1.1.0",
            "published_at": "2026-12-31T10:00:00Z",
            "assets": []
        }))
        .expect("json");
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 2048];
                let _ = stream.read(&mut req);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let temp_dir = std::env::temp_dir().join(format!(
            "forkline-repo-update-api-{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&temp_dir);
        fs::write(
            temp_dir.join("portable-update-result.json"),
            r#"{"state":"success","targetVersion":"1.1.0"}"#,
        )
        .expect("write result");

        let api_url = format!("{base}/releases/latest");
        let updater = Arc::new(UpdateManager::new(UpdaterConfig {
            current_version: "1.0.0".into(),
            data_dir: temp_dir.clone(),
            exe_path: None,
            portable: true,
            release_api_url: api_url.clone(),
            release_latest_url: format!("{base}/web/latest"),
            cache_ttl: Duration::from_secs(600),
            metadata_timeout_ms: 4_000,
            download_timeout_ms: 5_000,
            loopback: forkline_backend::updater::http::LoopbackOrigin::from_url_str(&api_url),
        }));
        let desktop = Desktop::with_updater(updater).expect("git installed");

        let update = desktop.request(json!({"path": "/api/app-update", "method": "GET"}));
        assert_eq!(update["available"], true);
        assert_eq!(update["currentVersion"], "1.0.0");
        assert_eq!(update["latestVersion"], "1.1.0");
        assert_eq!(update["installMode"], "portable");
        assert_ne!(update["installMode"], "tauri");

        let status = desktop.request(json!({
            "path": "/api/app-update/status",
            "method": "GET",
            "query": {"consume": "1"}
        }));
        assert_eq!(status["state"], "success");
        assert_eq!(status["targetVersion"], "1.1.0");

        let after_consume = desktop.request(json!({
            "path": "/api/app-update/status",
            "method": "GET"
        }));
        assert_eq!(after_consume["state"], "idle");

        let _ = handle.join();
        let _ = fs::remove_dir_all(temp_dir);
    }
}
