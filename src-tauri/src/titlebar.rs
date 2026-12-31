use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
};

const DEFAULT_CAPTION_HEX: &str = "#0b0f15";
const DEFAULT_TEXT_HEX: &str = "#edf3fb";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleBarTheme {
    pub caption_colorref: u32,
    pub text_colorref: u32,
    pub dark_mode: bool,
}

impl Default for TitleBarTheme {
    fn default() -> Self {
        normalize_theme(Some(DEFAULT_CAPTION_HEX), Some(DEFAULT_TEXT_HEX))
    }
}

/// 将 #RRGGBB 解析为 Win32 COLORREF (0x00BBGGRR)。
pub fn parse_hex_colorref(input: &str) -> Option<u32> {
    let hex = input.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(hex.get(..2)?, 16).ok()?;
    let g = u8::from_str_radix(hex.get(2..4)?, 16).ok()?;
    let b = u8::from_str_radix(hex.get(4..6)?, 16).ok()?;
    Some(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

/// 按感知亮度判断是否为暗色标题栏，用于切换 DWM 深浅色标题栏按钮样式。
pub fn is_dark_colorref(colorref: u32) -> bool {
    let r = f64::from(colorref & 0xFF);
    let g = f64::from((colorref >> 8) & 0xFF);
    let b = f64::from((colorref >> 16) & 0xFF);
    (0.299 * r + 0.587 * g + 0.114 * b) < 140.0
}

pub fn normalize_theme(color: Option<&str>, symbol_color: Option<&str>) -> TitleBarTheme {
    let caption = color
        .and_then(parse_hex_colorref)
        .or_else(|| parse_hex_colorref(DEFAULT_CAPTION_HEX))
        .unwrap_or(0x0015_0F0B);
    let text = symbol_color
        .and_then(parse_hex_colorref)
        .or_else(|| parse_hex_colorref(DEFAULT_TEXT_HEX))
        .unwrap_or(0x00FB_F3ED);
    TitleBarTheme {
        caption_colorref: caption,
        text_colorref: text,
        dark_mode: is_dark_colorref(caption),
    }
}

/// 通过 Win32 DWM API 设置 Windows 原生标题栏背景色、文字色及深浅模式（旧版 Windows 静默兼容）。
pub fn apply_to_window(window: &tauri::WebviewWindow, theme: TitleBarTheme) {
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let dark: i32 = i32::from(theme.dark_mode);
    let caption: u32 = theme.caption_colorref;
    let text: u32 = theme.text_colorref;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_CAPTION_COLOR as u32,
            (&caption as *const u32).cast(),
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_TEXT_COLOR as u32,
            (&text as *const u32).cast(),
            size_of::<u32>() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_rgb_into_win32_bgr_colorref() {
        assert_eq!(parse_hex_colorref("#0b0f15"), Some(0x0015_0F0B));
        assert_eq!(parse_hex_colorref("  #EDF3FB "), Some(0x00FB_F3ED));
        assert_eq!(parse_hex_colorref("#123456"), Some(0x0056_3412));
        assert_eq!(parse_hex_colorref("123456"), None);
        assert_eq!(parse_hex_colorref("#fff"), None);
        assert_eq!(parse_hex_colorref("#zzzzzz"), None);
    }

    #[test]
    fn detects_dark_and_light_themes_accurately() {
        let dark = normalize_theme(Some("#0b0f15"), Some("#edf3fb"));
        assert!(dark.dark_mode);
        assert_eq!(dark.caption_colorref, 0x0015_0F0B);
        assert_eq!(dark.text_colorref, 0x00FB_F3ED);

        let light = normalize_theme(Some("#f6f8fb"), Some("#142033"));
        assert!(!light.dark_mode);
        assert_eq!(light.caption_colorref, 0x00FB_F8F6);
        assert_eq!(light.text_colorref, 0x0033_2014);

        let fallback = normalize_theme(Some("invalid"), None);
        assert_eq!(fallback, TitleBarTheme::default());
    }
}
