//! Lightweight search ranking and GB2312 level-1 Chinese pinyin initials.
//!
//! The embedded ASCII map is indexed by U+4E00..U+9FFF. It contains initials
//! for GB2312 level-1 common characters plus 浏; `.` marks unsupported slots.

const PINYIN_INITIAL_MAP: &[u8] = include_str!("pinyin_initial_map.txt").as_bytes();

/// Returns a compact initial string for CJK names, retaining ASCII letters/digits.
pub fn pinyin_initials(text: &str) -> String {
    text.chars()
        .filter_map(|character| {
            if character.is_ascii_alphanumeric() {
                return Some(character.to_ascii_lowercase());
            }
            let codepoint = character as usize;
            if !(0x4e00..=0x9fff).contains(&codepoint) {
                return None;
            }
            match PINYIN_INITIAL_MAP[codepoint - 0x4e00] {
                b'.' => None,
                initial => Some(initial as char),
            }
        })
        .collect()
}

/// Match order: name/path prefix, name/path substring, then pinyin initials.
pub fn match_rank(name: &str, path: &str, query: &str, use_pinyin: bool) -> Option<u8> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    let name = name.to_lowercase();
    let path = path.to_lowercase();
    if name.starts_with(&query) || path.starts_with(&query) {
        return Some(0);
    }
    if name.contains(&query) || path.contains(&query) {
        return Some(1);
    }
    if use_pinyin
        && query
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
        && pinyin_initials(&name).contains(&query)
    {
        return Some(2);
    }
    None
}

/// Parses the user-facing global-hotkey format into Win32 modifier/VK values.
pub fn parse_hotkey(value: &str) -> Result<(u32, u32), String> {
    let mut modifiers = 0u32;
    let mut key = None;
    for token in value
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= 0x0002,
            "alt" => modifiers |= 0x0001,
            "shift" => modifiers |= 0x0004,
            "win" | "windows" => modifiers |= 0x0008,
            name => {
                if key.is_some() {
                    return Err("热键只能包含一个主按键".into());
                }
                let code = match name {
                    "space" => 0x20,
                    "enter" | "return" => 0x0d,
                    "tab" => 0x09,
                    "esc" | "escape" => 0x1b,
                    "left" => 0x25,
                    "up" => 0x26,
                    "right" => 0x27,
                    "down" => 0x28,
                    _ if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() => {
                        name.as_bytes()[0].to_ascii_uppercase() as u32
                    }
                    _ if name.starts_with('f') => name[1..]
                        .parse::<u32>()
                        .ok()
                        .filter(|number| (1..=24).contains(number))
                        .map(|number| 0x70 + number - 1)
                        .ok_or_else(|| format!("不支持的热键按键：{token}"))?,
                    _ => return Err(format!("不支持的热键按键：{token}")),
                };
                key = Some(code);
            }
        }
    }
    let key = key.ok_or_else(|| "请包含一个主按键".to_owned())?;
    if modifiers == 0 {
        return Err("全局热键至少需要 Ctrl、Alt、Shift 或 Win 修饰键".into());
    }
    Ok((modifiers, key))
}

#[cfg(test)]
mod tests {
    use super::{match_rank, parse_hotkey, pinyin_initials};

    #[test]
    fn common_chinese_names_have_expected_initials() {
        assert_eq!(pinyin_initials("微信"), "wx");
        assert_eq!(pinyin_initials("腾讯QQ"), "txqq");
        assert_eq!(pinyin_initials("百度浏览器"), "bdllq");
        assert_eq!(pinyin_initials("来桌面啦"), "lzml");
    }

    #[test]
    fn search_ranking_is_prefix_then_contains_then_pinyin() {
        assert_eq!(match_rank("微信", "C:/apps/微信", "微", true), Some(0));
        assert_eq!(match_rank("工具微信", "C:/apps", "微信", true), Some(1));
        assert_eq!(match_rank("微信", "C:/apps/微信", "wx", true), Some(2));
        assert_eq!(match_rank("微信", "C:/apps/微信", "wx", false), None);
        assert_eq!(match_rank("腾讯QQ", "C:/apps", "qq", true), Some(1));
        assert_eq!(match_rank("微信", "C:/apps", "", true), None);
    }

    #[test]
    fn hotkey_parser_accepts_modifiers_and_rejects_ambiguous_keys() {
        assert_eq!(parse_hotkey("Ctrl+Alt+Space"), Ok((0x0003, 0x20)));
        assert_eq!(parse_hotkey("Win+Shift+F12"), Ok((0x000c, 0x7b)));
        assert!(parse_hotkey("Space").is_err());
        assert!(parse_hotkey("Ctrl+A+B").is_err());
        assert!(parse_hotkey("Ctrl+F25").is_err());
    }
}
