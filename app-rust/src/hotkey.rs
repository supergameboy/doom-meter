//! 全局快捷键：解析 "Control+Alt+Shift+Z" 这类描述并注册到窗口。

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};

/// 快捷键在窗口消息里的编号
pub const HOTKEY_ID: i32 = 1;

/// 解析快捷键描述；不支持的形式返回 None。
pub fn parse(spec: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut modifiers = HOT_KEY_MODIFIERS(0);
    let mut virtual_key: Option<u32> = None;

    for part in spec.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return None;
        }
        match token.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => modifiers |= MOD_CONTROL,
            "alt" => modifiers |= MOD_ALT,
            "shift" => modifiers |= MOD_SHIFT,
            "win" | "super" | "meta" => modifiers |= MOD_WIN,
            other => {
                if virtual_key.is_some() {
                    return None;
                }
                let upper = other.to_ascii_uppercase();
                let mut chars = upper.chars();
                let first = chars.next()?;
                if chars.next().is_some() {
                    // F1–F24
                    if let Some(rest) = upper.strip_prefix('F') {
                        let number: u32 = rest.parse().ok()?;
                        if (1..=24).contains(&number) {
                            virtual_key = Some(0x70 + number - 1);
                            continue;
                        }
                    }
                    return None;
                }
                if first.is_ascii_alphanumeric() {
                    virtual_key = Some(first as u32);
                } else {
                    return None;
                }
            }
        }
    }

    virtual_key.map(|key| (modifiers, key))
}

/// 注册快捷键；失败返回错误码字符串（HOTKEY_CONFLICT / HOTKEY_INVALID / HOTKEY_UNAVAILABLE）。
pub fn register(hwnd: HWND, spec: &str) -> Result<(), String> {
    let Some((modifiers, key)) = parse(spec) else {
        return Err("HOTKEY_INVALID".to_string());
    };
    unsafe {
        RegisterHotKey(hwnd, HOTKEY_ID, modifiers, key).map_err(|error| {
            // 1409 = ERROR_HOTKEY_ALREADY_REGISTERED
            if error.code().0 as u32 == 0x8007_0581 {
                "HOTKEY_CONFLICT".to_string()
            } else {
                "HOTKEY_UNAVAILABLE".to_string()
            }
        })
    }
}

pub fn unregister(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_hotkey() {
        let parsed = parse("Control+Alt+Shift+Z").expect("should parse");
        assert_eq!(parsed.1, 'Z' as u32);
        assert!(parsed.0 .0 & MOD_CONTROL.0 != 0);
        assert!(parsed.0 .0 & MOD_ALT.0 != 0);
        assert!(parsed.0 .0 & MOD_SHIFT.0 != 0);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("").is_none());
        assert!(parse("Control+").is_none());
        assert!(parse("Control+Alt+Z+X").is_none());
        assert!(parse("Control+?").is_none());
    }

    #[test]
    fn parses_function_keys() {
        let parsed = parse("Ctrl+F9").expect("should parse");
        assert_eq!(parsed.1, 0x78);
    }
}
