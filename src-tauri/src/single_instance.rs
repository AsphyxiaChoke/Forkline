use std::ffi::OsStr;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_WRITE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL,
    FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

pub const DEFAULT_MUTEX_NAME: &str = "Local\\Forkline.Desktop.SingleInstance";
pub const DEFAULT_PIPE_NAME: &str = "\\\\.\\pipe\\Forkline.Desktop.SingleInstance";
const MAX_PAYLOAD_BYTES: usize = 16 * 1024;
const SHUTDOWN_SENTINEL: &[u8] = b"\0FORKLINE_PIPE_SHUTDOWN";

/// 按数据目录生成独立的单实例互斥名与管道名，对齐 Electron 按 userData 目录隔离便携/安装实例的语义。
pub fn names_for_data_dir(data_dir: &Path) -> (String, String) {
    let key = std::path::absolute(data_dir)
        .map(|p| normalized_dir_key(&p))
        .unwrap_or_else(|_| normalized_dir_key(data_dir));
    let digest = forkline_backend::editor::snapshot(key.as_bytes());
    let suffix = digest.get(..16).unwrap_or(&digest);
    (
        format!("{DEFAULT_MUTEX_NAME}.{suffix}"),
        format!("{DEFAULT_PIPE_NAME}.{suffix}"),
    )
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn normalized_dir_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// 对齐 electron/startup-repository.js：去首尾引号，支持含空格/中文路径。
pub fn normalize_argument(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

/// 从命令行参数中提取首个合法仓库目录，跳过 argv[0]、选项参数及自身程序目录。
pub fn find_startup_repository<I, S>(args: I, app_dir: Option<&Path>) -> Option<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let app_key = app_dir
        .and_then(|dir| std::path::absolute(dir).ok())
        .map(|dir| normalized_dir_key(&dir));
    for raw in args.into_iter().skip(1) {
        let Some(text) = raw.as_ref().to_str() else {
            continue;
        };
        let cleaned = normalize_argument(text);
        if cleaned.is_empty() || cleaned.starts_with('-') {
            continue;
        }
        let Ok(resolved) = std::path::absolute(Path::new(cleaned)) else {
            continue;
        };
        if app_key
            .as_deref()
            .is_some_and(|key| normalized_dir_key(&resolved) == key)
        {
            continue;
        }
        if resolved.is_dir() {
            return Some(resolved);
        }
    }
    None
}

/// 线程安全的待打开仓库路径暂存器，连续收到多个路径时仅保留最新一个。
#[derive(Default)]
pub struct PendingRepository {
    latest: Mutex<Option<String>>,
}

impl PendingRepository {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, path: String) {
        let mut slot = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(path);
    }

    pub fn take(&self) -> Option<String> {
        let mut slot = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        slot.take()
    }
}

pub enum AcquireOutcome {
    Primary(SingleInstanceGuard),
    Secondary,
}

pub struct SingleInstanceGuard {
    _mutex: OwnedHandle,
    pipe_name: String,
    stop: Arc<AtomicBool>,
    server: Option<JoinHandle<()>>,
}

impl SingleInstanceGuard {
    /// 原子创建当前会话 OS Mutex，彻底消除 FindWindowW 并发双开竞态。
    pub fn acquire_named(mutex_name: &str, pipe_name: &str) -> Result<AcquireOutcome, String> {
        let wide = wide_null(mutex_name);
        let (raw, last_err) = unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
            let err = GetLastError();
            (handle, err)
        };
        if raw.is_null() {
            return Err(format!(
                "无法创建单实例互斥锁：{}",
                std::io::Error::from_raw_os_error(last_err as i32)
            ));
        }
        let mutex = unsafe { OwnedHandle::from_raw_handle(raw) };
        if last_err == ERROR_ALREADY_EXISTS {
            drop(mutex);
            return Ok(AcquireOutcome::Secondary);
        }
        Ok(AcquireOutcome::Primary(Self {
            _mutex: mutex,
            pipe_name: pipe_name.to_owned(),
            stop: Arc::new(AtomicBool::new(false)),
            server: None,
        }))
    }

    /// 启动仅限本机客户端的持久化 Named Pipe 服务端（首次创建附加 FILE_FLAG_FIRST_PIPE_INSTANCE 防抢注）。
    pub fn start_listener<F>(&mut self, on_message: F) -> Result<(), String>
    where
        F: Fn(Option<String>) + Send + 'static,
    {
        let pipe_name = self.pipe_name.clone();
        let stop = Arc::clone(&self.stop);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let handle = std::thread::spawn(move || {
            let pipe = match create_pipe_instance(&pipe_name) {
                Ok(pipe) => {
                    let _ = ready_tx.send(Ok(()));
                    pipe
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };

            loop {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let connected = unsafe {
                    let ok = ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut());
                    ok != 0 || GetLastError() == ERROR_PIPE_CONNECTED
                };
                if stop.load(Ordering::Acquire) {
                    unsafe {
                        DisconnectNamedPipe(pipe.as_raw_handle());
                    }
                    break;
                }
                if connected {
                    let payload = read_pipe_payload(&pipe, &stop);
                    unsafe {
                        DisconnectNamedPipe(pipe.as_raw_handle());
                    }
                    if stop.load(Ordering::Acquire) || payload == SHUTDOWN_SENTINEL {
                        break;
                    }
                    let forwarded = std::str::from_utf8(&payload)
                        .ok()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && Path::new(s).is_dir())
                        .map(str::to_owned);
                    on_message(forwarded);
                }
            }
        });

        match ready_rx.recv() {
            Ok(Ok(())) => {
                self.server = Some(handle);
                Ok(())
            }
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err("单实例管道监听线程意外退出。".into())
            }
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.server.take() {
            let _ = send_raw_to_pipe(
                &self.pipe_name,
                SHUTDOWN_SENTINEL,
                Duration::from_millis(300),
            );
            // 若异常客户端连入管道后既不写入也不关闭，主动取消阻塞中的同步 Win32 I/O，防止退出卡死。
            unsafe {
                let _ = CancelSynchronousIo(handle.as_raw_handle());
            }
            let _ = handle.join();
        }
    }
}

fn create_pipe_instance(pipe_name: &str) -> Result<OwnedHandle, String> {
    let wide = wide_null(pipe_name);
    let raw = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            MAX_PAYLOAD_BYTES as u32,
            1000,
            std::ptr::null(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(format!(
            "无法创建单实例通信管道：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn read_pipe_payload(pipe: &OwnedHandle, stop: &AtomicBool) -> Vec<u8> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                pipe.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            break;
        }
        let take = (read as usize).min(MAX_PAYLOAD_BYTES.saturating_sub(data.len()));
        data.extend_from_slice(&buf[..take]);
        if data.len() >= MAX_PAYLOAD_BYTES {
            break;
        }
    }
    data
}

pub fn send_to_primary(
    pipe_name: &str,
    repo_path: Option<&Path>,
    timeout: Duration,
) -> Result<(), String> {
    let bytes = repo_path
        .map(|p| p.to_string_lossy().into_owned().into_bytes())
        .unwrap_or_default();
    if bytes.len() > MAX_PAYLOAD_BYTES {
        return Err("待转发仓库路径过长。".into());
    }
    send_raw_to_pipe(pipe_name, &bytes, timeout)
}

fn send_raw_to_pipe(pipe_name: &str, payload: &[u8], timeout: Duration) -> Result<(), String> {
    let wide = wide_null(pipe_name);
    let deadline = Instant::now() + timeout;
    loop {
        let raw = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if raw != INVALID_HANDLE_VALUE {
            let pipe = unsafe { OwnedHandle::from_raw_handle(raw) };
            let mut offset = 0usize;
            while offset < payload.len() {
                let mut written = 0u32;
                let remaining = &payload[offset..];
                let chunk_len = remaining.len().min(u32::MAX as usize) as u32;
                let ok = unsafe {
                    WriteFile(
                        pipe.as_raw_handle(),
                        remaining.as_ptr(),
                        chunk_len,
                        &mut written,
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(format!(
                        "写入单实例通信管道失败：{}",
                        std::io::Error::last_os_error()
                    ));
                }
                offset += written as usize;
                if written == 0 {
                    break;
                }
            }
            unsafe {
                FlushFileBuffers(pipe.as_raw_handle());
            }
            return Ok(());
        }

        let err = unsafe { GetLastError() };
        if Instant::now() >= deadline {
            return Err(format!(
                "连接已有实例管道超时：{}",
                std::io::Error::from_raw_os_error(err as i32)
            ));
        }
        if err == ERROR_PIPE_BUSY {
            unsafe {
                WaitNamedPipeW(wide.as_ptr(), 100);
            }
        } else {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicU64;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    fn unique_names(tag: &str) -> (String, String) {
        let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        (
            format!("Local\\Forkline.Test.{tag}.{pid}.{id}"),
            format!("\\\\.\\pipe\\Forkline.Test.{tag}.{pid}.{id}"),
        )
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn create(tag: &str) -> Self {
            let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "forkline-si-{tag}-{}-{id}",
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
    fn parses_quoted_windows_repo_argument_and_skips_app_dir_and_flags() {
        let app_dir = TempDir::create("app");
        let repo_dir = TempDir::create("中文 仓库");
        let quoted_repo = format!("\"{}\"", repo_dir.0.display());
        let args = [
            "Forkline-Preview.exe".to_owned(),
            "--devtools".to_owned(),
            app_dir.0.to_string_lossy().into_owned(),
            quoted_repo,
        ];
        let found = find_startup_repository(&args, Some(&app_dir.0));
        assert_eq!(found.as_deref(), Some(repo_dir.0.as_path()));
    }

    #[test]
    fn ignores_nonexistent_paths_and_files() {
        let dir = TempDir::create("file-only");
        let file = dir.0.join("readme.txt");
        fs::write(&file, b"hello").expect("write file");
        let args = [
            "Forkline-Preview.exe".to_owned(),
            dir.0.join("missing-dir").to_string_lossy().into_owned(),
            file.to_string_lossy().into_owned(),
        ];
        assert!(find_startup_repository(&args, None).is_none());
    }

    #[test]
    fn mutex_enforces_single_instance_and_pipe_forwards_repo_path() {
        let (mutex_name, pipe_name) = unique_names("mutex-pipe");
        let repo_dir = TempDir::create("forwarded-repo");

        let mut primary = match SingleInstanceGuard::acquire_named(&mutex_name, &pipe_name)
            .expect("acquire primary")
        {
            AcquireOutcome::Primary(guard) => guard,
            AcquireOutcome::Secondary => panic!("first instance must be primary"),
        };

        let second = SingleInstanceGuard::acquire_named(&mutex_name, &pipe_name)
            .expect("acquire secondary");
        assert!(matches!(second, AcquireOutcome::Secondary));

        let (tx, rx) = mpsc::channel();
        primary
            .start_listener(move |msg| {
                let _ = tx.send(msg);
            })
            .expect("start listener");

        send_to_primary(&pipe_name, Some(&repo_dir.0), Duration::from_secs(2))
            .expect("send repo path");
        let received = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive forwarded repo");
        assert_eq!(received.as_deref(), Some(repo_dir.0.to_string_lossy().as_ref()));

        send_to_primary(&pipe_name, None, Duration::from_secs(2))
            .expect("send activate-only signal");
        let activate_only = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive activate-only signal");
        assert_eq!(activate_only, None);

        drop(primary);

        // 释放锁后新实例可以重新成为主实例。
        let reacquired = SingleInstanceGuard::acquire_named(&mutex_name, &pipe_name)
            .expect("reacquire after drop");
        assert!(matches!(reacquired, AcquireOutcome::Primary(_)));
    }

    #[test]
    fn pending_repository_keeps_latest_and_clears_on_take() {
        let pending = PendingRepository::new();
        assert_eq!(pending.take(), None);
        pending.set("D:\\repo-a".into());
        pending.set("D:\\repo-b".into());
        assert_eq!(pending.take().as_deref(), Some("D:\\repo-b"));
        assert_eq!(pending.take(), None);
    }

    #[test]
    fn pipe_ignores_non_directory_forwarded_payload_but_still_wakes_primary() {
        let (mutex_name, pipe_name) = unique_names("non-dir-payload");
        let mut primary = match SingleInstanceGuard::acquire_named(&mutex_name, &pipe_name)
            .expect("acquire primary")
        {
            AcquireOutcome::Primary(guard) => guard,
            AcquireOutcome::Secondary => panic!("first instance must be primary"),
        };

        let (tx, rx) = mpsc::channel();
        primary
            .start_listener(move |msg| {
                let _ = tx.send(msg);
            })
            .expect("start listener");

        let bogus = PathBuf::from("Z:\\nonexistent-forkline-path-should-be-filtered");
        send_to_primary(&pipe_name, Some(&bogus), Duration::from_secs(2))
            .expect("send non-dir path");
        let received = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive callback");
        assert_eq!(received, None);
    }

    #[test]
    fn names_for_data_dir_normalizes_equivalent_paths_and_isolates_distinct_dirs() {
        let a1 = names_for_data_dir(Path::new(r"D:\Forkline\data\"));
        let a2 = names_for_data_dir(Path::new("d:/forkline/data"));
        let b = names_for_data_dir(Path::new(r"C:\Users\Administrator\AppData\Roaming\forkline"));
        assert_eq!(a1, a2);
        assert_ne!(a1.0, b.0);
        assert_ne!(a1.1, b.1);
        assert!(a1.0.starts_with(DEFAULT_MUTEX_NAME));
        assert!(a1.1.starts_with(DEFAULT_PIPE_NAME));
    }

    #[test]
    fn drop_unblocks_even_when_client_holds_pipe_open_and_first_pipe_blocks_squatting() {
        let (mutex_name, pipe_name) = unique_names("cancel-io");
        let mut primary = match SingleInstanceGuard::acquire_named(&mutex_name, &pipe_name)
            .expect("acquire primary")
        {
            AcquireOutcome::Primary(guard) => guard,
            AcquireOutcome::Secondary => panic!("first instance must be primary"),
        };
        primary.start_listener(|_| {}).expect("start listener");

        // FILE_FLAG_FIRST_PIPE_INSTANCE 应拒绝重复创建同名管道。
        assert!(create_pipe_instance(&pipe_name).is_err());

        // 打开客户端管道后故意不写入也不关闭，模拟异常挂起客户端。
        let wide = wide_null(&pipe_name);
        let raw_client = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(raw_client, INVALID_HANDLE_VALUE);
        let _held_client = unsafe { OwnedHandle::from_raw_handle(raw_client) };
        std::thread::sleep(Duration::from_millis(50));

        let started = Instant::now();
        drop(primary);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "Drop must not hang on stalled pipe client (elapsed {:?})",
            started.elapsed()
        );
    }
}
