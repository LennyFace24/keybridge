//! 按键识别：键名与扫描码的对应表。
//!
//! 按键用「扫描码 + 扩展位」识别，不用虚拟键码，这样不受键盘布局和输入法影响。
//! 键 ID 的规则见 [`key_id_from_hook`]：
//!
//! | 类别 | 规则 | 取值 |
//! |---|---|---|
//! | 普通键 | 扫描码 | 0x01 – 0x5D |
//! | 扩展键 | 扫描码加 [`EXT`] | 0x101 – 0x15D |
//! | Pause / NumLock | [`VK_BASE`] 加虚拟键码 | 两者扫描码都是 0x45，只能靠虚拟键码区分 |
//! | 没有扫描码的键 | [`VK_BASE`] 加虚拟键码 | 个别设备上报 scanCode = 0 时兜底 |

use std::collections::HashMap;
use std::sync::OnceLock;

/// 扩展键（扫描码前带 E0 前缀）的标志位
pub const EXT: u32 = 0x100;
/// 靠虚拟键码识别的键的标志位
pub const VK_BASE: u32 = 0x200;

/// 低级键盘钩子里扩展键的标志
pub const LLKHF_EXTENDED: u32 = 0x01;
/// Raw Input 里扩展键的标志
pub const RI_KEY_E0: u32 = 0x02;

const VK_PAUSE: u32 = 0x13;
const VK_NUMLOCK: u32 = 0x90;

/// (规范键名, 扫描码, 是否扩展键)
const TABLE: &[(&str, u32, bool)] = &[
    ("Esc", 0x01, false),
    ("1", 0x02, false),
    ("2", 0x03, false),
    ("3", 0x04, false),
    ("4", 0x05, false),
    ("5", 0x06, false),
    ("6", 0x07, false),
    ("7", 0x08, false),
    ("8", 0x09, false),
    ("9", 0x0A, false),
    ("0", 0x0B, false),
    ("Minus", 0x0C, false),
    ("Equal", 0x0D, false),
    ("Backspace", 0x0E, false),
    ("Tab", 0x0F, false),
    ("Q", 0x10, false),
    ("W", 0x11, false),
    ("E", 0x12, false),
    ("R", 0x13, false),
    ("T", 0x14, false),
    ("Y", 0x15, false),
    ("U", 0x16, false),
    ("I", 0x17, false),
    ("O", 0x18, false),
    ("P", 0x19, false),
    ("LBracket", 0x1A, false),
    ("RBracket", 0x1B, false),
    ("Enter", 0x1C, false),
    ("LCtrl", 0x1D, false),
    ("A", 0x1E, false),
    ("S", 0x1F, false),
    ("D", 0x20, false),
    ("F", 0x21, false),
    ("G", 0x22, false),
    ("H", 0x23, false),
    ("J", 0x24, false),
    ("K", 0x25, false),
    ("L", 0x26, false),
    ("Semicolon", 0x27, false),
    ("Quote", 0x28, false),
    ("Backtick", 0x29, false),
    ("LShift", 0x2A, false),
    ("Backslash", 0x2B, false),
    ("Z", 0x2C, false),
    ("X", 0x2D, false),
    ("C", 0x2E, false),
    ("V", 0x2F, false),
    ("B", 0x30, false),
    ("N", 0x31, false),
    ("M", 0x32, false),
    ("Comma", 0x33, false),
    ("Period", 0x34, false),
    ("Slash", 0x35, false),
    ("RShift", 0x36, false),
    ("NumpadMultiply", 0x37, false),
    ("LAlt", 0x38, false),
    ("Space", 0x39, false),
    ("CapsLock", 0x3A, false),
    ("F1", 0x3B, false),
    ("F2", 0x3C, false),
    ("F3", 0x3D, false),
    ("F4", 0x3E, false),
    ("F5", 0x3F, false),
    ("F6", 0x40, false),
    ("F7", 0x41, false),
    ("F8", 0x42, false),
    ("F9", 0x43, false),
    ("F10", 0x44, false),
    ("ScrollLock", 0x46, false),
    ("Numpad7", 0x47, false),
    ("Numpad8", 0x48, false),
    ("Numpad9", 0x49, false),
    ("NumpadMinus", 0x4A, false),
    ("Numpad4", 0x4B, false),
    ("Numpad5", 0x4C, false),
    ("Numpad6", 0x4D, false),
    ("NumpadPlus", 0x4E, false),
    ("Numpad1", 0x4F, false),
    ("Numpad2", 0x50, false),
    ("Numpad3", 0x51, false),
    ("Numpad0", 0x52, false),
    ("NumpadDecimal", 0x53, false),
    ("F11", 0x57, false),
    ("F12", 0x58, false),
    // 扩展键（扫描码前带 E0 前缀）
    ("NumpadEnter", 0x1C, true),
    ("RCtrl", 0x1D, true),
    ("NumpadDivide", 0x35, true),
    ("RAlt", 0x38, true),
    ("Home", 0x47, true),
    ("Up", 0x48, true),
    ("PageUp", 0x49, true),
    ("Left", 0x4B, true),
    ("Right", 0x4D, true),
    ("End", 0x4F, true),
    ("Down", 0x50, true),
    ("PageDown", 0x51, true),
    ("Insert", 0x52, true),
    ("Delete", 0x53, true),
    ("PrintScreen", 0x37, true),
    ("LWin", 0x5B, true),
    ("RWin", 0x5C, true),
    ("Apps", 0x5D, true),
];

/// 键名别名：(别名, 规范键名)
const ALIASES: &[(&str, &str)] = &[
    ("Escape", "Esc"),
    ("Return", "Enter"),
    ("Spacebar", "Space"),
    ("Control", "LCtrl"),
    ("LeftShift", "LShift"),
    ("RightShift", "RShift"),
    ("LeftCtrl", "LCtrl"),
    ("RightCtrl", "RCtrl"),
    ("LeftAlt", "LAlt"),
    ("RightAlt", "RAlt"),
    ("LeftWin", "LWin"),
    ("RightWin", "RWin"),
    ("Menu", "Apps"),
    ("BackQuote", "Backtick"),
    ("Apostrophe", "Quote"),
];

/// 热键里可以写组的名字，组里任一键按下都算：(组名, 组里的键)
pub const MODIFIER_GROUPS: &[(&str, &[&str])] = &[
    ("Ctrl", &["LCtrl", "RCtrl"]),
    ("Alt", &["LAlt", "RAlt"]),
    ("Shift", &["LShift", "RShift"]),
    ("Win", &["LWin", "RWin"]),
];

struct Keymap {
    /// 键名（大写）-> 键 ID
    ids: HashMap<String, u32>,
    /// 键 ID -> 规范键名
    names: HashMap<u32, &'static str>,
}

fn keymap() -> &'static Keymap {
    static KEYMAP: OnceLock<Keymap> = OnceLock::new();
    KEYMAP.get_or_init(build)
}

fn build() -> Keymap {
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut names: HashMap<u32, &'static str> = HashMap::new();

    let mut add = |name: &'static str, id: u32| {
        assert!(
            names.insert(id, name).is_none() && ids.insert(name.to_ascii_uppercase(), id).is_none(),
            "键表冲突: {name}"
        );
    };
    for (name, code, extended) in TABLE {
        add(*name, *code | if *extended { EXT } else { 0 });
    }
    add("Pause", VK_BASE | VK_PAUSE);
    add("NumLock", VK_BASE | VK_NUMLOCK);
    for (alias, canonical) in ALIASES {
        let id = ids[canonical.to_ascii_uppercase().as_str()];
        assert!(
            ids.insert(alias.to_ascii_uppercase(), id).is_none(),
            "别名冲突: {alias}"
        );
    }
    Keymap { ids, names }
}

/// 把配置里的键名转成键 ID。键名不分大小写，容忍首尾空白。
pub fn key_id(name: &str) -> Option<u32> {
    keymap().ids.get(&name.trim().to_ascii_uppercase()).copied()
}

/// 键 ID 的可读名字，未知键给出可辨认的占位名。
pub fn key_name(id: u32) -> String {
    if let Some(name) = keymap().names.get(&id) {
        return (*name).to_string();
    }
    if id & VK_BASE == VK_BASE {
        return format!("VK(0x{:02X})", id & 0xFF);
    }
    format!("0x{id:03X}")
}

/// 修饰键组里包含的键，比如 `Ctrl` 对应 `LCtrl` 和 `RCtrl`。不是组名时返回 None。
pub fn modifier_group(name: &str) -> Option<&'static [&'static str]> {
    MODIFIER_GROUPS
        .iter()
        .find(|(group, _keys)| *group == name)
        .map(|(_group, keys)| *keys)
}

/// 按低级键盘钩子（KBDLLHOOKSTRUCT）的字段算出键 ID。
pub fn key_id_from_hook(scan_code: u32, flags: u32, vk_code: u32) -> u32 {
    identify(scan_code, flags, LLKHF_EXTENDED, vk_code)
}

/// 按 Raw Input（RAWKEYBOARD）的字段算出键 ID。
pub fn key_id_from_raw(make_code: u32, flags: u32, vk_code: u32) -> u32 {
    identify(make_code, flags, RI_KEY_E0, vk_code)
}

fn identify(code: u32, flags: u32, extended_flag: u32, vk_code: u32) -> u32 {
    if code == 0x45 && flags & extended_flag == 0 && (vk_code == VK_PAUSE || vk_code == VK_NUMLOCK)
    {
        return VK_BASE | vk_code;
    }
    if code == 0 {
        return VK_BASE | (vk_code & 0xFF);
    }
    code | if flags & extended_flag != 0 { EXT } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_use_plain_scan_codes() {
        assert_eq!(key_id("W"), Some(0x11));
        assert_eq!(key_id("w"), Some(0x11)); // 不区分大小写
    }

    #[test]
    fn extended_key_differs_from_numpad_twin() {
        assert_eq!(key_id("Up"), Some(0x48 | EXT));
        assert_eq!(key_id("Numpad8"), Some(0x48));
        assert_eq!(key_id("NumpadEnter"), Some(0x1C | EXT));
        assert_eq!(key_id("Enter"), Some(0x1C));
    }

    #[test]
    fn pause_and_numlock_distinguished_by_vk() {
        let pause = key_id_from_hook(0x45, 0, VK_PAUSE);
        let numlock = key_id_from_hook(0x45, 0, VK_NUMLOCK);
        assert_eq!(Some(pause), key_id("Pause"));
        assert_eq!(Some(numlock), key_id("NumLock"));
        assert_eq!(key_name(pause), "Pause");
    }

    #[test]
    fn zero_scan_code_falls_back_to_vk() {
        let id = key_id_from_hook(0, 0, 0x41);
        assert_eq!(id & VK_BASE, VK_BASE);
        assert!(key_name(id).contains("VK("));
    }

    #[test]
    fn raw_input_ids_match_hook_ids() {
        for code in 0x01..0x5F {
            for extended in 0..2u32 {
                let hook = key_id_from_hook(code, LLKHF_EXTENDED * extended, 0);
                let raw = key_id_from_raw(code, RI_KEY_E0 * extended, 0);
                assert_eq!(hook, raw, "扫描码 {code:#x} 扩展位 {extended}");
            }
        }
    }

    #[test]
    fn aliases_and_names() {
        assert_eq!(key_id("Return"), key_id("Enter"));
        assert_eq!(key_id("Spacebar"), key_id("Space"));
        assert_eq!(key_name(key_id("LShift").unwrap()), "LShift");
        assert_eq!(key_id("NoSuchKey"), None);
        assert_eq!(modifier_group("Ctrl"), Some(&["LCtrl", "RCtrl"][..]));
        assert_eq!(modifier_group("Nope"), None);
    }

    #[test]
    fn unknown_ids_get_placeholder_names() {
        assert_eq!(key_name(0x056), "0x056");
        assert_eq!(key_name(key_id_from_hook(0, 0, 0xE8)), "VK(0xE8)");
    }
}
