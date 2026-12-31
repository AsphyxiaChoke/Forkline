use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_READ, REG_EXPAND_SZ, REG_SZ,
};

#[cfg(test)]
const WEBVIEW2_CLIENT_GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
pub const WEBVIEW2_SUBKEY_WOW64: &str =
    r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
pub const WEBVIEW2_SUBKEY_NATIVE: &str =
    r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const MAX_REG_VALUE_BYTES: u32 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryRoot {
    LocalMachine,
    CurrentUser,
}

impl RegistryRoot {
    fn as_hkey(self) -> HKEY {
        match self {
            Self::LocalMachine => HKEY_LOCAL_MACHINE,
            Self::CurrentUser => HKEY_CURRENT_USER,
        }
    }
}

pub const WEBVIEW2_PROBE_LOCATIONS: [(RegistryRoot, &str); 4] = [
    (RegistryRoot::LocalMachine, WEBVIEW2_SUBKEY_WOW64),
    (RegistryRoot::LocalMachine, WEBVIEW2_SUBKEY_NATIVE),
    (RegistryRoot::CurrentUser, WEBVIEW2_SUBKEY_NATIVE),
    (RegistryRoot::CurrentUser, WEBVIEW2_SUBKEY_WOW64),
];

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

/// 校验注册表 `pv` 字段：非空、非 `0.0.0.0` 且以版本号数字组成。
pub fn is_valid_webview2_version(raw: &str) -> bool {
    let trimmed = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if trimmed.is_empty() || trimmed == "0.0.0.0" {
        return false;
    }
    let mut has_nonzero = false;
    let mut saw_part = false;
    for part in trimmed.split('.') {
        saw_part = true;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        if part.bytes().any(|b| b != b'0') {
            has_nonzero = true;
        }
    }
    saw_part && has_nonzero
}

pub fn detect_version_with<F>(mut query: F) -> Option<String>
where
    F: FnMut(RegistryRoot, &str) -> Option<String>,
{
    for (root, subkey) in WEBVIEW2_PROBE_LOCATIONS {
        if let Some(value) = query(root, subkey) {
            let trimmed = value.trim_matches(|c: char| c == '\0' || c.is_whitespace());
            if is_valid_webview2_version(trimmed) {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn query_registry_pv(root: RegistryRoot, subkey: &str) -> Option<String> {
    let wide_subkey: Vec<u16> = subkey.encode_utf16().chain([0]).collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    let open_status = unsafe {
        RegOpenKeyExW(
            root.as_hkey(),
            wide_subkey.as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if open_status != ERROR_SUCCESS || hkey.is_null() {
        return None;
    }
    let key_guard = RegKeyGuard(hkey);

    let wide_value = windows_sys::w!("pv");
    let mut value_type: u32 = 0;
    let mut byte_len: u32 = 0;
    let size_status = unsafe {
        RegQueryValueExW(
            key_guard.0,
            wide_value,
            std::ptr::null(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut byte_len,
        )
    };
    if size_status != ERROR_SUCCESS
        || byte_len == 0
        || byte_len > MAX_REG_VALUE_BYTES
        || !matches!(value_type, REG_SZ | REG_EXPAND_SZ)
    {
        return None;
    }

    let mut raw_bytes = vec![0u8; byte_len as usize];
    let read_status = unsafe {
        RegQueryValueExW(
            key_guard.0,
            wide_value,
            std::ptr::null(),
            &mut value_type,
            raw_bytes.as_mut_ptr(),
            &mut byte_len,
        )
    };
    if read_status != ERROR_SUCCESS || !matches!(value_type, REG_SZ | REG_EXPAND_SZ) {
        return None;
    }

    let actual_len = (byte_len as usize).min(raw_bytes.len());
    let units: Vec<u16> = raw_bytes[..actual_len]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

pub fn detect_installed_version() -> Option<String> {
    detect_version_with(query_registry_pv)
}

pub fn missing_runtime_message() -> String {
    concat!(
        "未检测到 Microsoft Edge WebView2 运行时（需要有效运行时版本）。\n\n",
        "请安装 Microsoft Edge WebView2 Runtime 后重新启动 Forkline：\n",
        "https://developer.microsoft.com/microsoft-edge/webview2/"
    )
    .to_owned()
}

pub fn ensure_webview2_available() -> Result<String, String> {
    detect_installed_version().ok_or_else(missing_runtime_message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_webview2_version_strings() {
        assert!(is_valid_webview2_version("131.0.2903.70"));
        assert!(is_valid_webview2_version("  128.0.2739.67\0 "));
        assert!(!is_valid_webview2_version(""));
        assert!(!is_valid_webview2_version("   "));
        assert!(!is_valid_webview2_version("0.0.0.0"));
        assert!(!is_valid_webview2_version("0.0.0.0\0"));
        assert!(!is_valid_webview2_version("abc.def"));
        assert!(!is_valid_webview2_version("1.2..3"));
    }

    #[test]
    fn probes_all_hklm_and_hkcu_locations_and_skips_zero_versions() {
        let mut probed = Vec::new();
        let found = detect_version_with(|root, subkey| {
            probed.push((root, subkey.to_owned()));
            match (root, subkey) {
                (RegistryRoot::LocalMachine, WEBVIEW2_SUBKEY_WOW64) => Some("0.0.0.0".into()),
                (RegistryRoot::CurrentUser, WEBVIEW2_SUBKEY_NATIVE) => {
                    Some("132.0.2957.115\0".into())
                }
                _ => None,
            }
        });
        assert_eq!(found.as_deref(), Some("132.0.2957.115"));
        assert_eq!(probed.len(), 3);
        assert_eq!(probed[0].0, RegistryRoot::LocalMachine);
        assert_eq!(probed[2].0, RegistryRoot::CurrentUser);

        let missing = detect_version_with(|_, _| None);
        assert!(missing.is_none());
        assert!(missing_runtime_message().contains("WebView2"));
        assert!(missing_runtime_message().contains("https://developer.microsoft.com/"));
    }

    #[test]
    fn real_registry_probe_does_not_panic() {
        let detected = detect_installed_version();
        if let Some(ver) = detected {
            assert!(is_valid_webview2_version(&ver));
        }
        assert!(WEBVIEW2_SUBKEY_WOW64.contains(WEBVIEW2_CLIENT_GUID));
        assert!(WEBVIEW2_SUBKEY_NATIVE.contains(WEBVIEW2_CLIENT_GUID));
    }
}
