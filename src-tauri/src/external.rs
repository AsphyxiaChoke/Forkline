use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const MAX_EXTERNAL_URL_LEN: usize = 4096;

/// 严格校验外链：仅允许非同源的 http/https 且包含合法主机名、无控制字符。
pub fn validate_external_url(raw: &str, app_origin: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_EXTERNAL_URL_LEN {
        return Err("外部链接地址不合法。".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("外部链接包含非法控制字符。".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "外部链接格式不合法。".to_owned())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("仅允许通过系统默认浏览器打开 http 或 https 链接。".into());
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err("外部链接缺少有效主机名。".into());
    }
    if parsed
        .origin()
        .ascii_serialization()
        .eq_ignore_ascii_case(app_origin)
    {
        return Err("不能将应用内部地址作为外部链接打开。".into());
    }
    Ok(parsed.into())
}

/// 通过 Windows 系统默认浏览器打开经白名单校验的外部链接。
pub fn open_external_url(raw: &str, app_origin: &str) -> Result<(), String> {
    let validated = validate_external_url(raw, app_origin)?;
    let verb = windows_sys::w!("open");
    let wide_url: Vec<u16> = validated.encode_utf16().chain([0]).collect();
    // 按 Win32 ShellExecuteW 规范，返回值 > 32 表示调用成功。
    let status = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb,
            wide_url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if status <= 32 {
        return Err(format!("无法调用系统默认浏览器打开链接（错误代码：{status}）。"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_ORIGIN: &str = "http://tauri.localhost";

    #[test]
    fn allows_valid_http_and_https_external_urls() {
        let https = validate_external_url(
            "https://github.com/AsphyxiaChoke/Forkline/releases/tag/v1.0.0",
            TEST_ORIGIN,
        );
        assert_eq!(
            https.as_deref(),
            Ok("https://github.com/AsphyxiaChoke/Forkline/releases/tag/v1.0.0")
        );

        let http = validate_external_url(
            "  http://gitlab.internal:8080/group/repo/-/commit/abc1234?view=1  ",
            TEST_ORIGIN,
        );
        assert_eq!(
            http.as_deref(),
            Ok("http://gitlab.internal:8080/group/repo/-/commit/abc1234?view=1")
        );
    }

    #[test]
    fn rejects_dangerous_schemes_unc_and_control_characters() {
        for bad in [
            "",
            "   ",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "cmd:/c calc",
            "ms-msdt:/id PCWDiagnostic",
            r"\\127.0.0.1\c$\Windows\System32\cmd.exe",
            r"C:\Windows\System32\cmd.exe",
            "https://example.com/a\nb",
            "https://example.com/a\rb",
            "https://example.com/a\0b",
            "https://example.com/a\tb",
            "http://tauri.localhost/index.html",
            "HTTP://TAURI.LOCALHOST/api/state",
            "https://",
        ] {
            assert!(
                validate_external_url(bad, TEST_ORIGIN).is_err(),
                "expected rejection for URL: {bad:?}"
            );
        }
    }

    #[test]
    fn rejects_oversized_urls() {
        let long_url = format!("https://example.com/{}", "a".repeat(MAX_EXTERNAL_URL_LEN));
        assert!(validate_external_url(&long_url, TEST_ORIGIN).is_err());
    }

    #[test]
    fn open_external_url_rejects_disallowed_scheme_before_shell_call() {
        assert!(open_external_url("javascript:alert(1)", TEST_ORIGIN).is_err());
        assert!(open_external_url("file:///C:/Windows/win.ini", TEST_ORIGIN).is_err());
    }
}
