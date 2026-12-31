use crate::{json, Field, PathBuf, Result, Value};
use std::io::Read;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::{WaitForSingleObject, CREATE_NO_WINDOW};

// 命令和日志中保留地址，隐去 URL 携带的登录信息。
pub(crate) fn display_text(text: &str) -> String {
    static URL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"([a-zA-Z][a-zA-Z0-9+.-]*://)[^\s/@]+@").unwrap()
    });
    URL.replace_all(text, "$1***@").into_owned()
}

pub struct Desktop {
    git: PathBuf,
    pub(crate) state: Mutex<State>,
}

#[derive(Default)]
pub(crate) struct State {
    pub repo: String,
    pub active: Option<Value>,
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
        Ok(Self { git, state: Mutex::default() })
    }

    pub fn shutdown(&self) {
        let mut state = self.state.lock().unwrap();
        state.closing = true;
        for (_, job) in &state.jobs {
            stop(job);
        }
    }

    pub(crate) fn cancel(&self, id: u64) -> Result<Value> {
        let mut state = self.state.lock().unwrap();
        let op = state.active.as_mut().ok_or("操作已经结束，请刷新后重试。")?;
        if op["id"] != id || !op.flag("cancellable") {
            return Err("这个操作当前不能取消。".into());
        }
        op["cancelRequested"] = json!(true);
        op["phase"] = json!("cancelling");
        for (owner, job) in &state.jobs {
            if *owner == id { stop(job); }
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
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(raw, JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), size_of_val(&info) as u32) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(job)
    }
}

fn stop(job: &OwnedHandle) {
    unsafe { TerminateJobObject(job.as_raw_handle(), 1); }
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
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn bytes(&self, args: &[&str], env: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut command = Command::new(&self.host.git);
        if !self.path.is_empty() {
            command.arg("-C").arg(&self.path);
        }
        command.args(["-c", "core.quotepath=false", "--literal-pathspecs"]).args(args);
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

    fn drain(&self, mut stream: impl Read, job: &OwnedHandle, progress: bool) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        let mut chunk = [0; 16384];
        loop {
            let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 { break; }
            if data.len() + n > 32 * 1024 * 1024 {
                stop(job);
                return Err("Git 输出超过 32 MiB，请缩小读取范围。".into());
            }
            data.extend_from_slice(&chunk[..n]);
            if !progress { continue; }
            let mut state = self.host.state.lock().unwrap();
            if let Some(op) = state.active.as_mut().filter(|op| op["id"] == self.id && op.flag("cancellable")) {
                let mut tail = op.s("outputTail").to_owned();
                tail.push_str(&String::from_utf8_lossy(&chunk[..n]).replace('\r', "\n"));
                if tail.len() > 24576 {
                    tail.drain(..tail.ceil_char_boundary(tail.len() - 24572));
                    tail.insert_str(0, "...\n");
                }
                op["outputTail"] = json!(display_text(&tail));
                op["lastOutputAt"] = json!(now());
            }
        }
        Ok(data)
    }

    pub fn execute(&self, mut cmd: Command, label: &str, timeout: u32) -> Result<Vec<u8>> {
        let job = Arc::new(create_job()?);
        let mut child = {
            let mut state = self.host.state.lock().unwrap();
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
        let progress = self.id != 0 && cmd.get_args().any(|arg|arg == "--progress");
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let result = std::thread::scope(|scope| {
            let out = scope.spawn(|| self.drain(stdout, &job, progress));
            let err = scope.spawn(|| self.drain(stderr, &job, progress));
            let timed_out = unsafe { WaitForSingleObject(child.as_raw_handle(), timeout * 1000) } != 0;
            // Git 主进程退出后，不让仍持有管道的辅助进程阻塞回收。
            stop(&job);
            let status = child.wait().map_err(|e| e.to_string())?;
            let stdout = out.join().unwrap()?;
            let stderr = err.join().unwrap()?;
            if timed_out { return Err("Git 操作超时，请检查仓库后重试。".into()); }
            if !status.success() {
                let detail = String::from_utf8_lossy(&stderr).trim().to_string();
                let text = String::from_utf8_lossy(&stdout);
                let message = format!("{detail}\n{text}").trim().to_owned();
                return Err(if message.is_empty() { format!("Git 执行失败：{status}") } else { display_text(&message) });
            }
            Ok(stdout)
        });
        let mut state = self.host.state.lock().unwrap();
        state.jobs.retain(|(_, active)| !Arc::ptr_eq(active, &job));
        if state.active.as_ref().is_some_and(|op| op["id"] == self.id && op.flag("cancelRequested")) {
            return Err("操作已取消".into());
        }
        result
    }
}
