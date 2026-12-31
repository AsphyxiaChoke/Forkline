use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use url::Url;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER};
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_ADDREQ_FLAG_ADD,
    WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

pub const MAX_URL_LEN: usize = 4096;
const MAX_HEADER_BYTES: u32 = 64 * 1024;
const MAX_REDIRECTS: usize = 5;
const READ_CHUNK_BYTES: usize = 64 * 1024;

const ALLOWED_RELEASE_HOSTS: [&str; 2] = ["api.github.com", "github.com"];
const ALLOWED_DOWNLOAD_HOSTS: [&str; 4] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackOrigin {
    pub host: String,
    pub port: u16,
}

impl LoopbackOrigin {
    pub fn from_url_str(raw: &str) -> Option<Self> {
        let parsed = Url::parse(raw.trim()).ok()?;
        if parsed.scheme() != "http" {
            return None;
        }
        let host = parsed.host_str()?.to_ascii_lowercase();
        if !is_loopback_host(&host) {
            return None;
        }
        let port = parsed.port_or_known_default()?;
        Some(Self { host, port })
    }

    fn matches(&self, url: &Url) -> bool {
        if url.scheme() != "http" {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let Some(port) = url.port_or_known_default() else {
            return false;
        };
        host.eq_ignore_ascii_case(&self.host) && port == self.port
    }
}

pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_matches(['[', ']']);
    trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "::1"
}

fn validate_url_with_hosts(
    raw: &str,
    allowed_hosts: &[&str],
    loopback: Option<&LoopbackOrigin>,
) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URL_LEN {
        return Err("更新地址不合法。".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("更新地址包含非法控制字符。".into());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "更新地址格式不合法。".to_owned())?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("更新地址不允许携带身份凭据。".into());
    }
    let Some(host) = parsed.host_str() else {
        return Err("更新地址缺少有效主机名。".into());
    };
    if host.is_empty() {
        return Err("更新地址缺少有效主机名。".into());
    }
    if let Some(origin) = loopback {
        if origin.matches(&parsed) {
            return Ok(parsed);
        }
    }
    if parsed.scheme() != "https" {
        return Err("更新请求仅允许使用 HTTPS 协议。".into());
    }
    let lower = host.to_ascii_lowercase();
    if !allowed_hosts.iter().any(|allowed| *allowed == lower) {
        return Err(format!("拒绝访问未在官方白名单内的更新主机：{lower}"));
    }
    Ok(parsed)
}

pub fn validate_release_url(
    raw: &str,
    loopback: Option<&LoopbackOrigin>,
) -> Result<Url, String> {
    validate_url_with_hosts(raw, &ALLOWED_RELEASE_HOSTS, loopback)
}

pub fn validate_download_url(
    raw: &str,
    loopback: Option<&LoopbackOrigin>,
) -> Result<Url, String> {
    validate_url_with_hosts(raw, &ALLOWED_DOWNLOAD_HOSTS, loopback)
}

#[derive(Debug, Clone)]
pub struct HttpBytesResponse {
    pub status: u32,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct HttpHeadResponse {
    pub status: u32,
    pub location: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadResult {
    pub bytes_written: u64,
    pub sha256_hex: String,
}

#[derive(Debug, Clone, Copy)]
pub struct HttpGetOptions<'a> {
    pub user_agent: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub timeout_ms: i32,
    pub max_bytes: usize,
    pub follow_redirects: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct DownloadOptions<'a> {
    pub user_agent: &'a str,
    pub timeout_ms: i32,
    pub max_bytes: u64,
    pub expected_size: Option<u64>,
}

struct WinHttpHandle(*mut core::ffi::c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn to_wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn format_winhttp_error(context: &str) -> String {
    let code = unsafe { GetLastError() };
    format!("{context}（WinHTTP 错误码：{code}）")
}

fn open_session(user_agent: &str, loopback_request: bool, timeout_ms: i32) -> Result<WinHttpHandle, String> {
    let wide_ua = to_wide(user_agent);
    let raw = if loopback_request {
        unsafe {
            WinHttpOpen(
                wide_ua.as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        }
    } else {
        let auto = unsafe {
            WinHttpOpen(
                wide_ua.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if !auto.is_null() {
            auto
        } else {
            unsafe {
                WinHttpOpen(
                    wide_ua.as_ptr(),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                )
            }
        }
    };
    if raw.is_null() {
        return Err(format_winhttp_error("无法初始化网络会话"));
    }
    let handle = WinHttpHandle(raw);
    let ok = unsafe { WinHttpSetTimeouts(handle.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms) };
    if ok == 0 {
        return Err(format_winhttp_error("无法设置网络请求超时"));
    }
    Ok(handle)
}

fn open_and_send(
    session: &WinHttpHandle,
    url: &Url,
    method: &str,
    headers: &[(&str, &str)],
) -> Result<(WinHttpHandle, WinHttpHandle), String> {
    let raw_host = url.host_str().ok_or_else(|| "更新地址缺少主机名。".to_owned())?;
    let host_clean = raw_host.trim_matches(['[', ']']);
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "无法解析更新地址端口。".to_owned())?;
    let wide_host = to_wide(host_clean);
    let conn_raw = unsafe { WinHttpConnect(session.0, wide_host.as_ptr(), port, 0) };
    if conn_raw.is_null() {
        return Err(format_winhttp_error("无法连接更新服务器"));
    }
    let conn = WinHttpHandle(conn_raw);

    let mut object = url.path().to_owned();
    if object.is_empty() {
        object.push('/');
    }
    if let Some(q) = url.query() {
        object.push('?');
        object.push_str(q);
    }

    let wide_verb = to_wide(method);
    let wide_object = to_wide(&object);
    let flags = if url.scheme() == "https" {
        WINHTTP_FLAG_SECURE
    } else {
        0
    };
    let req_raw = unsafe {
        WinHttpOpenRequest(
            conn.0,
            wide_verb.as_ptr(),
            wide_object.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if req_raw.is_null() {
        return Err(format_winhttp_error("无法创建更新 HTTP 请求"));
    }
    let req = WinHttpHandle(req_raw);

    // 禁用自动重定向：每一跳 Location 都由 Rust 严格校验白名单后再手动跟进。
    let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    let opt_ok = unsafe {
        WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&policy as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    if opt_ok == 0 {
        return Err(format_winhttp_error("无法配置更新请求重定向策略"));
    }

    if !headers.is_empty() {
        let mut header_block = String::new();
        for (k, v) in headers {
            header_block.push_str(k);
            header_block.push_str(": ");
            header_block.push_str(v);
            header_block.push_str("\r\n");
        }
        let wide_headers: Vec<u16> = header_block.encode_utf16().collect();
        let header_len = u32::try_from(wide_headers.len())
            .map_err(|_| "请求头长度超出限制。".to_owned())?;
        let add_ok = unsafe {
            WinHttpAddRequestHeaders(
                req.0,
                wide_headers.as_ptr(),
                header_len,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            )
        };
        if add_ok == 0 {
            return Err(format_winhttp_error("无法附加更新请求头"));
        }
    }

    let send_ok = unsafe {
        WinHttpSendRequest(
            req.0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            0,
            0,
        )
    };
    if send_ok == 0 {
        return Err(format_winhttp_error("发送更新请求失败"));
    }
    let recv_ok = unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) };
    if recv_ok == 0 {
        return Err(format_winhttp_error("接收更新响应失败"));
    }
    Ok((conn, req))
}

fn query_status_code(req: &WinHttpHandle) -> Result<u32, String> {
    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format_winhttp_error("无法读取 HTTP 状态码"));
    }
    Ok(status)
}

fn query_header_string(req: &WinHttpHandle, query_id: u32) -> Option<String> {
    let mut byte_len: u32 = 0;
    let first = unsafe {
        WinHttpQueryHeaders(
            req.0,
            query_id,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut byte_len,
            std::ptr::null_mut(),
        )
    };
    if first != 0 || byte_len == 0 || byte_len > MAX_HEADER_BYTES {
        return None;
    }
    if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let units = (byte_len as usize).div_ceil(2);
    let mut buf = vec![0u16; units];
    let ok = unsafe {
        WinHttpQueryHeaders(
            req.0,
            query_id,
            std::ptr::null(),
            buf.as_mut_ptr().cast(),
            &mut byte_len,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let actual_units = (byte_len as usize) / 2;
    let slice = buf.get(..actual_units).unwrap_or(&buf);
    let text = String::from_utf16_lossy(slice);
    let trimmed = text.trim_end_matches('\0').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn is_redirect_status(status: u32) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn resolve_redirect<F>(current: &Url, req: &WinHttpHandle, validate_url: &F) -> Result<Url, String>
where
    F: Fn(&str) -> Result<Url, String>,
{
    let location = query_header_string(req, WINHTTP_QUERY_LOCATION)
        .ok_or_else(|| "更新服务器返回了缺少 Location 的重定向响应。".to_owned())?;
    let joined = current
        .join(&location)
        .map_err(|_| "无法解析更新服务器重定向地址。".to_owned())?;
    validate_url(joined.as_str())
}

pub fn head_no_redirect<F>(
    raw_url: &str,
    user_agent: &str,
    headers: &[(&str, &str)],
    timeout_ms: i32,
    validate_url: F,
) -> Result<HttpHeadResponse, String>
where
    F: Fn(&str) -> Result<Url, String>,
{
    let url = validate_url(raw_url)?;
    let is_loopback = url.host_str().is_some_and(is_loopback_host);
    let session = open_session(user_agent, is_loopback, timeout_ms)?;
    let (_conn, req) = open_and_send(&session, &url, "HEAD", headers)?;
    let status = query_status_code(&req)?;
    let location = query_header_string(&req, WINHTTP_QUERY_LOCATION);
    Ok(HttpHeadResponse { status, location })
}

pub fn get_bytes<F>(
    raw_url: &str,
    options: &HttpGetOptions<'_>,
    cancel: &AtomicBool,
    validate_url: F,
) -> Result<HttpBytesResponse, String>
where
    F: Fn(&str) -> Result<Url, String>,
{
    let mut current = validate_url(raw_url)?;
    for hop in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Acquire) {
            return Err("更新请求已取消。".into());
        }
        let is_loopback = current.host_str().is_some_and(is_loopback_host);
        let session = open_session(options.user_agent, is_loopback, options.timeout_ms)?;
        let req_headers = if hop == 0 { options.headers } else { &[] };
        let (_conn, req) = open_and_send(&session, &current, "GET", req_headers)?;
        let status = query_status_code(&req)?;
        if options.follow_redirects && is_redirect_status(status) {
            if hop == MAX_REDIRECTS {
                return Err("更新下载重定向次数过多。".into());
            }
            current = resolve_redirect(&current, &req, &validate_url)?;
            continue;
        }
        let mut body = Vec::new();
        let mut chunk = vec![0u8; READ_CHUNK_BYTES];
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err("更新请求已取消。".into());
            }
            let mut read_len: u32 = 0;
            let ok = unsafe {
                WinHttpReadData(
                    req.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut read_len,
                )
            };
            if ok == 0 {
                return Err(format_winhttp_error("读取更新响应数据失败"));
            }
            if read_len == 0 {
                break;
            }
            let n = (read_len as usize).min(chunk.len());
            if body.len().saturating_add(n) > options.max_bytes {
                return Err("更新响应体积超出安全上限。".into());
            }
            body.extend_from_slice(&chunk[..n]);
        }
        return Ok(HttpBytesResponse { status, body });
    }
    Err("更新请求重定向次数过多。".into())
}

pub fn download_to_file_verified<F, P>(
    raw_url: &str,
    dest_path: &Path,
    options: &DownloadOptions<'_>,
    cancel: &AtomicBool,
    validate_url: F,
    mut on_progress: P,
) -> Result<DownloadResult, String>
where
    F: Fn(&str) -> Result<Url, String>,
    P: FnMut(u64, Option<u64>),
{
    let mut current = validate_url(raw_url)?;
    for hop in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Acquire) {
            return Err("更新下载已取消。".into());
        }
        let is_loopback = current.host_str().is_some_and(is_loopback_host);
        let session = open_session(options.user_agent, is_loopback, options.timeout_ms)?;
        let (_conn, req) = open_and_send(&session, &current, "GET", &[])?;
        let status = query_status_code(&req)?;
        if is_redirect_status(status) {
            if hop == MAX_REDIRECTS {
                return Err("更新下载重定向次数过多。".into());
            }
            current = resolve_redirect(&current, &req, &validate_url)?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Err(format!("便携版下载失败：HTTP {status}"));
        }

        let content_length = query_header_string(&req, WINHTTP_QUERY_CONTENT_LENGTH)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0);
        let total_hint = options.expected_size.filter(|&n| n > 0).or(content_length);
        if let Some(total) = total_hint {
            if total > options.max_bytes {
                return Err("便携版压缩包大小超出安全上限。".into());
            }
        }

        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("无法创建更新缓存目录：{e}"))?;
        }
        let _ = std::fs::remove_file(dest_path);
        let mut out = File::create_new(dest_path).map_err(|e| format!("无法创建下载文件：{e}"))?;
        let mut hasher = Sha256::new();
        let mut written: u64 = 0;
        let mut chunk = vec![0u8; READ_CHUNK_BYTES];

        let stream_res: Result<(), String> = loop {
            if cancel.load(Ordering::Acquire) {
                break Err("更新下载已取消。".into());
            }
            let mut read_len: u32 = 0;
            let ok = unsafe {
                WinHttpReadData(
                    req.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut read_len,
                )
            };
            if ok == 0 {
                break Err(format_winhttp_error("读取便携版压缩包数据失败"));
            }
            if read_len == 0 {
                break Ok(());
            }
            let n = (read_len as usize).min(chunk.len());
            let next_written = written.saturating_add(n as u64);
            if next_written > options.max_bytes {
                break Err("便携版压缩包实际体积超出安全上限，已中止下载。".into());
            }
            if let Some(expected) = options.expected_size.filter(|&s| s > 0) {
                if next_written > expected {
                    break Err("便携版压缩包体积与官方元数据不符，已中止下载。".into());
                }
            }
            let slice = &chunk[..n];
            if let Err(e) = out.write_all(slice) {
                break Err(format!("写入下载缓存失败：{e}"));
            }
            hasher.update(slice);
            written = next_written;
            on_progress(written, total_hint);
        };

        let flush_res = stream_res.and_then(|_| {
            out.sync_all()
                .map_err(|e| format!("刷盘下载缓存失败：{e}"))
        });
        drop(out);

        if let Err(err) = flush_res {
            let _ = std::fs::remove_file(dest_path);
            return Err(err);
        }

        if let Some(expected) = options.expected_size.filter(|&s| s > 0) {
            if written != expected {
                let _ = std::fs::remove_file(dest_path);
                return Err("便携版压缩包下载不完整，体积与官方元数据不符。".into());
            }
        }

        let digest = hasher.finalize();
        let mut hex = String::with_capacity(64);
        for byte in digest {
            hex.push_str(&format!("{byte:02x}"));
        }
        return Ok(DownloadResult {
            bytes_written: written,
            sha256_hex: hex,
        });
    }
    Err("更新下载重定向次数过多。".into())
}
