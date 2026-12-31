use serde_json::{json, Value};
use std::path::PathBuf;
use std::fs;
use std::path::Path;

mod branches;
mod files;
mod worktree;
mod writes;
mod git;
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

fn local_time(millis: u64) -> String {
    use windows_sys::Win32::{Foundation::*, System::Time::*};
    let ticks = (millis + 11644473600000) * 10000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut t = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&file, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut t);
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

impl Desktop {
    pub fn request(&self, req: Value) -> Value {
        let page = req.s("path").trim_start_matches("/api/");
        let mut response = self.dispatch(page, &req).unwrap_or_else(|error| json!({"error":error}));
        if matches!(page,"action" | "operations" | "operations/cancel" | "state" | "open") || response.get("error").is_some() {
            let state = self.state.lock().unwrap();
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
        match page {
            "operations" => return Ok(json!({})),
            "operations/cancel" => return self.cancel(body["id"].as_u64().or_else(|| body.s("id").parse().ok()).unwrap_or_default()),
            "app-update/status" => return Ok(json!({"status":"unsupported"})),
            "app-update" => return Ok(json!({"available":false,"installSupported":false,"installMode":"tauri","currentVersion":env!("CARGO_PKG_VERSION")})),
            "app-update/install" => return Err("桌面版请使用完整压缩包升级。".into()),
            _ => {}
        }
        let mut repo = Repo { host:self, path:String::new(), id:0 };
        let writing = matches!(page,"action"|"open") || (post && page == "worktree-file");
        {
            let mut state = self.state.lock().unwrap();
            repo.path = state.repo.clone();
            let expected = req.s("repo");
            if page != "open" && page != "browse" {
                if !expected.is_empty() && normalized(expected) != normalized(&repo.path) {
                    return Err("页面仓库已经切换，请刷新或重新打开目标仓库后再操作。".into());
                }
                if !repo.path.is_empty() && expected.is_empty() && matches!(page,"action"|"worktree-file"|"commit-file"|"reflog"|"auth-diagnostics"|"system-credentials/open") {
                    return Err("页面缺少仓库上下文。请刷新后再试。".into());
                }
            }
            if writing {
                if state.active.is_some() { return Err("当前还有 Git 操作正在执行，请等待完成后再继续。".into()); }
                state.serial += 1;
                repo.id = state.serial;
                let action = if page == "action" { body.s("action") } else { page };
                let cancel = matches!(action,"fetch"|"fetchRemote"|"push"|"pull"|"pullRebase"|"forcePushLease"|"cloneRepository"|"initSubmodules"|"updateSubmodules");
                let start = now();
                state.active = Some(json!({"id":repo.id,"action":action,"label":actions::label(action),
                    "command":"","phase":"preparing","startedAt":start,"startedTime":local_time(start),
                    "pid":0,"outputTail":"","cancellable":cancel,"cancelSupported":cancel,"cancelRequested":false}));
            }
        }
        let result = repo.handle(page, query, body, post);
        if !writing { return result; }
        let mut state = self.state.lock().unwrap();
        let mut op = state.active.take().unwrap();
        let cancelled = op.flag("cancelRequested");
        if page == "action" {
            let end = now();
            op["finishedAt"] = json!(end);
            op["time"] = json!(local_time(end));
            op["durationMs"] = json!(end.saturating_sub(op["startedAt"].as_u64().unwrap_or(0)));
            op["status"] = json!(if cancelled {"cancelled"} else if result.is_ok() {"success"} else {"error"});
            let detail = match &result { Ok(v) => v.s("output"), Err(e) => e };
            op["summary"] = json!(git::display_text(detail).chars().take(700).collect::<String>());
            op["id"] = json!(format!("{end}-{}",repo.id));
            state.log.insert(0, op);
            state.log.truncate(40);
        }
        if cancelled { return Ok(json!({"cancelled":true,"error":"操作已取消"})); }
        result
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
        self.host.state.lock().unwrap().repo = root;
        Ok(state)
    }
}
