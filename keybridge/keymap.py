"""键名与扫描码的对应表。

按键用「扫描码 + 扩展位」识别，不用虚拟键码，这样不受键盘布局和输入法影响。
键 ID 规则（见 key_id_from_hook）：
  普通键         扫描码                0x01 - 0x5D
  扩展键         扫描码 | EXT          0x101 - 0x15D
  Pause / NumLock VK_BASE | vk        两者扫描码都是 0x45，只能靠虚拟键码区分
  无扫描码的键   VK_BASE | vk          个别设备上报 scanCode=0 时兜底
"""
from __future__ import annotations

EXT = 0x100
VK_BASE = 0x200

LLKHF_EXTENDED = 0x01
RI_KEY_E0 = 0x02

VK_PAUSE = 0x13
VK_NUMLOCK = 0x90

_TABLE = [
    ("Esc", 0x01, 0),
    ("1", 0x02, 0), ("2", 0x03, 0), ("3", 0x04, 0), ("4", 0x05, 0), ("5", 0x06, 0),
    ("6", 0x07, 0), ("7", 0x08, 0), ("8", 0x09, 0), ("9", 0x0A, 0), ("0", 0x0B, 0),
    ("Minus", 0x0C, 0), ("Equal", 0x0D, 0), ("Backspace", 0x0E, 0), ("Tab", 0x0F, 0),
    ("Q", 0x10, 0), ("W", 0x11, 0), ("E", 0x12, 0), ("R", 0x13, 0), ("T", 0x14, 0),
    ("Y", 0x15, 0), ("U", 0x16, 0), ("I", 0x17, 0), ("O", 0x18, 0), ("P", 0x19, 0),
    ("LBracket", 0x1A, 0), ("RBracket", 0x1B, 0), ("Enter", 0x1C, 0), ("LCtrl", 0x1D, 0),
    ("A", 0x1E, 0), ("S", 0x1F, 0), ("D", 0x20, 0), ("F", 0x21, 0), ("G", 0x22, 0),
    ("H", 0x23, 0), ("J", 0x24, 0), ("K", 0x25, 0), ("L", 0x26, 0),
    ("Semicolon", 0x27, 0), ("Quote", 0x28, 0), ("Backtick", 0x29, 0),
    ("LShift", 0x2A, 0), ("Backslash", 0x2B, 0),
    ("Z", 0x2C, 0), ("X", 0x2D, 0), ("C", 0x2E, 0), ("V", 0x2F, 0), ("B", 0x30, 0),
    ("N", 0x31, 0), ("M", 0x32, 0), ("Comma", 0x33, 0), ("Period", 0x34, 0),
    ("Slash", 0x35, 0), ("RShift", 0x36, 0),
    ("NumpadMultiply", 0x37, 0), ("LAlt", 0x38, 0), ("Space", 0x39, 0), ("CapsLock", 0x3A, 0),
    ("F1", 0x3B, 0), ("F2", 0x3C, 0), ("F3", 0x3D, 0), ("F4", 0x3E, 0), ("F5", 0x3F, 0),
    ("F6", 0x40, 0), ("F7", 0x41, 0), ("F8", 0x42, 0), ("F9", 0x43, 0), ("F10", 0x44, 0),
    ("ScrollLock", 0x46, 0),
    ("Numpad7", 0x47, 0), ("Numpad8", 0x48, 0), ("Numpad9", 0x49, 0), ("NumpadMinus", 0x4A, 0),
    ("Numpad4", 0x4B, 0), ("Numpad5", 0x4C, 0), ("Numpad6", 0x4D, 0), ("NumpadPlus", 0x4E, 0),
    ("Numpad1", 0x4F, 0), ("Numpad2", 0x50, 0), ("Numpad3", 0x51, 0),
    ("Numpad0", 0x52, 0), ("NumpadDecimal", 0x53, 0),
    ("F11", 0x57, 0), ("F12", 0x58, 0),
    # 扩展键（扫描码前带 E0 前缀）
    ("NumpadEnter", 0x1C, 1), ("RCtrl", 0x1D, 1), ("NumpadDivide", 0x35, 1), ("RAlt", 0x38, 1),
    ("Home", 0x47, 1), ("Up", 0x48, 1), ("PageUp", 0x49, 1), ("Left", 0x4B, 1),
    ("Right", 0x4D, 1), ("End", 0x4F, 1), ("Down", 0x50, 1), ("PageDown", 0x51, 1),
    ("Insert", 0x52, 1), ("Delete", 0x53, 1), ("PrintScreen", 0x37, 1),
    ("LWin", 0x5B, 1), ("RWin", 0x5C, 1), ("Apps", 0x5D, 1),
]

_ALIASES = {
    "Escape": "Esc", "Return": "Enter", "Spacebar": "Space", "Control": "LCtrl",
    "LeftShift": "LShift", "RightShift": "RShift", "LeftCtrl": "LCtrl", "RightCtrl": "RCtrl",
    "LeftAlt": "LAlt", "RightAlt": "RAlt", "LeftWin": "LWin", "RightWin": "RWin",
    "Menu": "Apps", "BackQuote": "Backtick", "Apostrophe": "Quote",
}

# 热键里可以写组的名字，任一键按下都算
MODIFIER_GROUPS = {
    "Ctrl": ("LCtrl", "RCtrl"),
    "Alt": ("LAlt", "RAlt"),
    "Shift": ("LShift", "RShift"),
    "Win": ("LWin", "RWin"),
}


def _build() -> tuple[dict[str, int], dict[int, str]]:
    keys: dict[str, int] = {}
    names: dict[int, str] = {}
    for name, code, ext in _TABLE:
        kid = code | (EXT if ext else 0)
        if kid in names or name.upper() in keys:
            raise RuntimeError(f"键表冲突: {name}")
        keys[name.upper()] = kid
        names[kid] = name
    keys["PAUSE"] = VK_BASE | VK_PAUSE
    names[VK_BASE | VK_PAUSE] = "Pause"
    keys["NUMLOCK"] = VK_BASE | VK_NUMLOCK
    names[VK_BASE | VK_NUMLOCK] = "NumLock"
    for alias, target in _ALIASES.items():
        if alias.upper() in keys:
            raise RuntimeError(f"别名冲突: {alias}")
        keys[alias.upper()] = keys[target.upper()]
    return keys, names


KEYS: dict[str, int]  # 键名（不区分大小写）-> 键 ID
NAMES: dict[int, str]  # 键 ID -> 规范键名
KEYS, NAMES = _build()


def key_id(name: str) -> int:
    """把配置里的键名转成键 ID，找不到时抛 KeyError。"""
    try:
        return KEYS[name.strip().upper()]
    except KeyError:
        raise KeyError(name) from None


def key_name(kid: int) -> str:
    """键 ID 的可读名字，未知键给出可辨认的占位名。"""
    if kid in NAMES:
        return NAMES[kid]
    if kid & VK_BASE == VK_BASE:
        return f"VK(0x{kid & 0xFF:02X})"
    return f"0x{kid:03X}"


def key_id_from_hook(scan_code: int, flags: int, vk_code: int) -> int:
    """按低级键盘钩子（KBDLLHOOKSTRUCT）的字段算出键 ID。"""
    if scan_code == 0x45 and not flags & LLKHF_EXTENDED and vk_code in (VK_PAUSE, VK_NUMLOCK):
        return VK_BASE | vk_code
    if scan_code == 0:
        return VK_BASE | (vk_code & 0xFF)
    return scan_code | (EXT if flags & LLKHF_EXTENDED else 0)


def key_id_from_raw(make_code: int, flags: int, vk_code: int) -> int:
    """按 Raw Input（RAWKEYBOARD）的字段算出键 ID。"""
    if make_code == 0x45 and not flags & RI_KEY_E0 and vk_code in (VK_PAUSE, VK_NUMLOCK):
        return VK_BASE | vk_code
    if make_code == 0:
        return VK_BASE | (vk_code & 0xFF)
    return make_code | (EXT if flags & RI_KEY_E0 else 0)
