use crate::{files, json, Field, PathBuf, Result, Value};
use std::io::Read;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::{WaitForSingleObject, CREATE_NO_WINDOW};

// 命令和日志中保留地址，隐去 URL 携带的登录信息。
pub(crate) fn display_text(text: &str) -> String {
    static URL: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"([a-zA-Z][a-zA-Z0-9+.-]*://)[^\s/@]+@").ok()
    });
    match URL.as_ref() {
        Some(re) => re.replace_all(text, "$1***@").into_owned(),
        None => text.to_owned(),
    }
}

// 优先按严格 UTF-8 解码，非 UTF-8 仓库回退 GBK (CP936) / GB18030 (CP54936)，最后降级 lossy。
pub(crate) fn decode_text(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    if let Some(gbk) = files::decode_codepage(bytes, 936) {
        return gbk;
    }
    if let Some(gb18030) = files::decode_codepage(bytes, 54936) {
        return gb18030;
    }
    String::from_utf8_lossy(bytes).into_owned()
}

// 流式进度读取时保留最多 3 字节未闭合 UTF-8 尾部，避免 16 KiB 分块把中文劈碎。
pub(crate) fn consume_utf8_stream(pending: &mut Vec<u8>, chunk: &[u8]) -> String {
    pending.extend_from_slice(chunk);
    let mut out = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                out.push_str(valid);
                pending.clear();
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len > 0 {
                    if let Ok(prefix) = std::str::from_utf8(&pending[..valid_len]) {
                        out.push_str(prefix);
                    }
                    pending.drain(..valid_len);
                    continue;
                }
                match err.error_len() {
                    None => break,
                    Some(bad_len) => {
                        let invalid = &pending[..bad_len];
                        if let Some(decoded) = files::decode_codepage(invalid, 936)
                            .or_else(|| files::decode_codepage(invalid, 54936))
                        {
                            out.push_str(&decoded);
                        } else {
                            out.push('\u{FFFD}');
                        }
                        pending.drain(..bad_len);
                    }
                }
            }
        }
    }
    out
}

pub struct Desktop {
    git: PathBuf,
    git_editor_exe: Option<PathBuf>,
    pub(crate) state: Mutex<State>,
    pub(crate) repo_rw: RwLock<()>,
    updater: Arc<forkline_backend::updater::UpdateManager>,
}

#[derive(Default)]
pub(crate) struct State {
    pub repo: String,
    pub active: Option<Value>,
    pub active_long_running: bool,
    pub log: Vec<Value>,
    pub auth: Option<(String, Instant, Value)>,
    pub serial: u64,
    closing: bool,
    jobs: Vec<(u64, Arc<OwnedHandle>)>,
}

pub(crate) struct Repo<'a> {
    pub host: &'a Desktop,
    pub path: String,
    pub id: u64,
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

impl Desktop {
    pub fn new() -> Result<Self> {
        let data_dirs = forkline_backend::desktop_store::resolve_data_dir();
        let updater = Arc::new(forkline_backend::updater::UpdateManager::from_runtime(
            &data_dirs,
            std::env::current_exe().ok(),
            env!("CARGO_PKG_VERSION"),
        ));
        Self::with_updater(updater)
    }

    pub fn with_updater(updater: Arc<forkline_backend::updater::UpdateManager>) -> Result<Self> {
        let mut bins = Vec::new();
        if let Some(configured) = std::env::var_os("GIT_BIN") {
            bins.push(PathBuf::from(configured));
        }
        if let Some(path) = std::env::var_os("PATH") {
            bins.extend(std::env::split_paths(&path).filter(|dir| dir.is_absolute()).map(|dir| dir.join("git.exe")));
        }
        for base in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(dir) = std::env::var_os(base) {
                bins.push(PathBuf::from(&dir).join(r"Git\cmd\git.exe"));
                bins.push(PathBuf::from(dir).join(r"Programs\Git\cmd\git.exe"));
            }
        }
        let git = bins.into_iter().find(|path| path.is_absolute() && path.is_file())
            .ok_or("未找到 Git，请安装 Git for Windows 后重试。")?;
        Ok(Self {
            git,
            git_editor_exe: None,
            state: Mutex::default(),
            repo_rw: RwLock::new(()),
            updater,
        })
    }

    pub fn with_git_editor_executable(mut self, path: PathBuf) -> Self {
        self.git_editor_exe = Some(path);
        self
    }

    pub(crate) fn git_editor_executable(&self) -> Result<PathBuf> {
        if let Some(custom) = &self.git_editor_exe {
            return Ok(custom.clone());
        }
        std::env::current_exe().map_err(|e| e.to_string())
    }

    pub fn updater(&self) -> &Arc<forkline_backend::updater::UpdateManager> {
        &self.updater
    }

    pub fn has_active_operation(&self) -> bool {
        self.lock_state().active.is_some()
    }

    pub(crate) fn lock_state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn read_repo(&self) -> RwLockReadGuard<'_, ()> {
        self.repo_rw.read().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn try_read_repo(&self) -> Option<RwLockReadGuard<'_, ()>> {
        match self.repo_rw.try_read() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    pub(crate) fn write_repo(&self) -> RwLockWriteGuard<'_, ()> {
        self.repo_rw.write().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn acquire_repo_read(&self) -> Result<RwLockReadGuard<'_, ()>> {
        if let Some(guard) = self.try_read_repo() {
            return Ok(guard);
        }
        let deadline = Instant::now() + Duration::from_millis(50);
        loop {
            if let Some(guard) = self.try_read_repo() {
                return Ok(guard);
            }
            if !self.lock_state().active_long_running {
                return Ok(self.read_repo());
            }
            if Instant::now() >= deadline {
                return Err("当前还有 Git 操作正在执行，请等待完成后再继续。".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn shutdown(&self) {
        let mut state = self.lock_state();
        state.closing = true;
        for (_, job) in &state.jobs {
            let _ = stop(job);
        }
    }

    pub(crate) fn cancel(&self, id: u64) -> Result<Value> {
        let mut state = self.lock_state();
        let op = state.active.as_mut().ok_or("操作已经结束，请刷新后重试。")?;
        if op["id"] != id || !op.flag("cancellable") {
            return Err("这个操作当前不能取消。".into());
        }
        op["cancelRequested"] = json!(true);
        op["phase"] = json!("cancelling");
        for (owner, job) in &state.jobs {
            if *owner == id {
                let _ = stop(job);
            }
        }
        Ok(json!({"ok":true,"output":"已发送取消请求，正在终止 Git 进程。"}))
    }
}

// 每条命令有独立的 Windows 作业对象，取消或退出只影响持有句柄的子进程树。
fn create_job() -> Result<OwnedHandle> {
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
        let job = OwnedHandle::from_raw_handle(raw);
        let info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };
        if SetInformationJobObject(raw, JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), size_of_val(&info) as u32) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(job)
    }
}

fn stop(job: &OwnedHandle) -> bool {
    unsafe { TerminateJobObject(job.as_raw_handle(), 1) != 0 }
}

impl Repo<'_> {
    pub fn git(&self, args: &[&str]) -> Result<String> {
        self.git_env(args, &[])
    }

    pub fn run(&self, args: Vec<String>) -> Result<String> {
        self.git(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    pub fn git_env(&self, args: &[&str], env: &[(&str, &str)]) -> Result<String> {
        let bytes = self.bytes(args, env)?;
        Ok(decode_text(&bytes))
    }

    pub fn bytes(&self, args: &[&str], env: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut command = Command::new(&self.host.git);
        if !self.path.is_empty() {
            command.arg("-C").arg(&self.path);
        }
        command
            .args([
                "-c",
                "core.quotepath=false",
                "-c",
                "i18n.logOutputEncoding=UTF-8",
                "--literal-pathspecs",
            ])
            .args(args);
        for &(key, value) in env { command.env(key, value); }
        let mut display = vec!["git".to_owned()];
        if !self.path.is_empty() { display.extend(["-C".into(), self.path.clone()]); }
        for part in args {
            let mut label = display_text(part);
            if label.len() > 256 || label.contains('\n') { label = "...".into(); }
            display.push(label);
        }
        let timeout = match args.first().copied().unwrap_or_default() {
            "fetch" | "pull" | "push" | "clone" | "submodule" => 600,
            "ls-remote" => 60,
            "credential-manager" | "credential-manager-core" => 5,
            _ if self.id != 0 => 240,
            _ => 60,
        };
        self.execute(command, &display.join(" "), timeout)
    }

    pub fn value(&self, args: &[&str]) -> Result<String> {
        Ok(self.git(args)?.trim().to_owned())
    }

    pub fn at(&self, path: &str) -> Repo<'_> {
        Repo { host: self.host, path: path.to_owned(), id: self.id }
    }

    fn append_progress_text(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut state = self.host.lock_state();
        if let Some(op) = state.active.as_mut().filter(|op| op["id"] == self.id && op.flag("cancellable")) {
            let mut tail = op.s("outputTail").to_owned();
            tail.push_str(&text.replace('\r', "\n"));
            if tail.len() > 24576 {
                tail.drain(..tail.ceil_char_boundary(tail.len() - 24572));
                tail.insert_str(0, "...\n");
            }
            op["outputTail"] = json!(display_text(&tail));
            op["lastOutputAt"] = json!(now());
        }
    }

    fn drain(&self, mut stream: impl Read, job: &OwnedHandle, progress: bool) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        let mut chunk = [0; 16384];
        let mut pending = Vec::with_capacity(4);
        loop {
            let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                if progress && !pending.is_empty() {
                    let tail = decode_text(&pending);
                    self.append_progress_text(&tail);
                }
                break;
            }
            if data.len() + n > 32 * 1024 * 1024 {
                let _ = stop(job);
                return Err("Git 输出超过 32 MiB，请缩小读取范围。".into());
            }
            data.extend_from_slice(&chunk[..n]);
            if !progress { continue; }
            let text = consume_utf8_stream(&mut pending, &chunk[..n]);
            self.append_progress_text(&text);
        }
        Ok(data)
    }

    pub fn execute(&self, mut cmd: Command, label: &str, timeout: u32) -> Result<Vec<u8>> {
        let job = Arc::new(create_job()?);
        let mut child = {
            let mut state = self.host.lock_state();
            if state.closing { return Err("正在退出".into()); }
            let operation = state.active.as_mut().filter(|op| op["id"] == self.id);
            if operation.as_ref().is_some_and(|op| op.flag("cancelRequested")) {
                return Err("操作已取消".into());
            }
            let mut child = cmd.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null())
                .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
                let error = std::io::Error::last_os_error();
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.to_string());
            }
            if let Some(op) = operation {
                op["command"] = json!(label);
                op["pid"] = json!(child.id());
                op["commandStartedAt"] = json!(now());
            }
            state.jobs.push((self.id, Arc::clone(&job)));
            child
        };
        // 任务准备阶段还会查询远端和索引，只有实际传输命令输出才属于进度。
        let progress = self.id != 0 && cmd.get_args().any(|arg| arg == "--progress");
        let stdout = child.stdout.take().ok_or("无法获取 Git 标准输出管道")?;
        let stderr = child.stderr.take().ok_or("无法获取 Git 错误输出管道")?;
        let result = std::thread::scope(|scope| {
            let out = scope.spawn(|| self.drain(stdout, &job, progress));
            let err = scope.spawn(|| self.drain(stderr, &job, progress));
            let wait_ms = timeout.saturating_mul(1000);
            let wait_status = unsafe { WaitForSingleObject(child.as_raw_handle(), wait_ms) };
            let wait_os_error = if wait_status == WAIT_FAILED {
                Some(std::io::Error::last_os_error().to_string())
            } else {
                None
            };
            // Git 主进程退出后，不让仍持有管道的辅助进程阻塞回收。
            let _ = stop(&job);
            let status = child.wait().map_err(|e| e.to_string())?;
            let stdout = out.join().map_err(|_| "Git 标准输出读取线程异常终止".to_owned())??;
            let stderr = err.join().map_err(|_| "Git 错误输出读取线程异常终止".to_owned())??;
            if let Some(os_err) = wait_os_error {
                return Err(format!("等待 Git 进程状态失败：{os_err}"));
            }
            if wait_status == WAIT_TIMEOUT {
                return Err("Git 操作超时，请检查仓库后重试。".into());
            }
            if wait_status != WAIT_OBJECT_0 {
                return Err(format!("等待 Git 进程返回异常状态：{wait_status:#x}"));
            }
            if !status.success() {
                let detail = decode_text(&stderr).trim().to_string();
                let text = decode_text(&stdout);
                let message = format!("{detail}\n{text}").trim().to_owned();
                return Err(if message.is_empty() { format!("Git 执行失败：{status}") } else { display_text(&message) });
            }
            Ok(stdout)
        });
        let mut state = self.host.lock_state();
        state.jobs.retain(|(_, active)| !Arc::ptr_eq(active, &job));
        if state.active.as_ref().is_some_and(|op| op["id"] == self.id && op.flag("cancelRequested")) {
            return Err("操作已取消".into());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_text_preserves_utf8_and_decodes_gbk_and_gb18030() {
        assert_eq!(decode_text("中文 UTF-8 正常".as_bytes()), "中文 UTF-8 正常");
        // "中文" in GBK (CP936)
        assert_eq!(decode_text(&[0xD6, 0xD0, 0xCE, 0xC4]), "中文");
        // "𠀀" (U+20000) in GB18030 (CP54936) = 95 32 82 36
        assert_eq!(decode_text(&[0x95, 0x32, 0x82, 0x36]), "𠀀");
        // Unmapped / broken single byte gracefully falls back without panic.
        assert_eq!(decode_text(&[0xFF]), "\u{FFFD}");
    }

    #[test]
    fn consume_utf8_stream_handles_multibyte_chinese_split_across_chunks() {
        let source = "正在抓取远端分支：说明𠀀完成\n";
        let bytes = source.as_bytes();
        let mut pending = Vec::new();
        let mut assembled = String::new();
        // 逐字节喂入，强迫每个 3 字节与 4 字节 UTF-8 字符跨越分块边界。
        for byte in bytes {
            assembled.push_str(&consume_utf8_stream(&mut pending, std::slice::from_ref(byte)));
        }
        assert!(pending.is_empty());
        assert_eq!(assembled, source);
        assert!(!assembled.contains('\u{FFFD}'));
    }

    #[test]
    fn display_text_masks_url_credentials_without_panicking() {
        let masked = display_text("fatal: https://user:top-secret@example.com/org/repo.git failed");
        assert!(masked.contains("https://***@example.com/org/repo.git"));
        assert!(!masked.contains("top-secret"));
    }
}
