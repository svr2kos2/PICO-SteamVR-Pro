pub fn tray_labels(language: &str) -> [&'static str; 3] {
    match language {
        "zh" => ["打开控制面板", "仅退出控制面板", "退出 PSVRP"],
        "ja" => ["操作パネルを開く", "パネルのみ終了", "PSVRP を終了"],
        "ko" => ["제어판 열기", "제어판만 종료", "PSVRP 종료"],
        _ => ["Open control panel", "Exit panel only", "Quit PSVRP"],
    }
}

#[cfg(windows)]
pub fn system_language() -> &'static str {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // The low ten bits of LANGID identify the primary language.
    match unsafe { GetUserDefaultUILanguage() } & 0x3ff {
        4 => "zh",
        17 => "ja",
        18 => "ko",
        _ => "en",
    }
}

#[cfg(not(windows))]
pub fn system_language() -> &'static str {
    "en"
}

#[cfg(any(windows, test))]
pub fn picker_labels(language: &str) -> (&'static str, &'static str) {
    match language {
        "zh" => ("WebAssembly 手势模块", "导入手势模块"),
        "ja" => ("WebAssembly ジェスチャー", "モジュールを追加"),
        "ko" => ("WebAssembly 제스처", "모듈 가져오기"),
        _ => ("WebAssembly gestures", "Import gesture module"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_language_uses_english() {
        assert_eq!(tray_labels("xx"), tray_labels("en"));
        assert_eq!(picker_labels("xx"), picker_labels("en"));
        assert!(!system_language().is_empty());
    }

    #[test]
    fn native_menus_and_picker_have_four_distinct_translations() {
        for code in ["zh", "ja", "ko", "en"] {
            let [open, detach, quit] = tray_labels(code);
            let (filter, title) = picker_labels(code);
            for label in [open, detach, quit, filter, title] {
                assert!(!label.is_empty() && !label.contains('\0'));
            }
            for other in ["zh", "ja", "ko", "en"] {
                if code != other {
                    assert_ne!(tray_labels(code), tray_labels(other));
                    assert_ne!(picker_labels(code), picker_labels(other));
                }
            }
        }
    }
}
