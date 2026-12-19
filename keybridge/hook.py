"""低级键盘钩子：接管期间屏蔽所有物理按键，并把按键事件交给回调。

钩子回调里不做任何重活，只做「算键 ID -> 回调 -> 决定是否屏蔽」，避免被系统因超时移除。
"""
from __future__ import annotations

import ctypes
from ctypes import WINFUNCTYPE, wintypes

from .keymap import key_id_from_hook

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

WPARAM = ctypes.c_size_t
LPARAM = ctypes.c_ssize_t
LRESULT = ctypes.c_ssize_t

WH_KEYBOARD_LL = 13
HC_ACTION = 0
WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP = 0x100, 0x101, 0x104, 0x105
_KEY_MESSAGES = frozenset((WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP))
LLKHF_EXTENDED = 0x01
LLKHF_INJECTED = 0x10
LLKHF_UP = 0x80
MAPVK_VK_TO_VSC_EX = 4  # 返回值的扫描码，扩展键的高字节是 0xE0


class KBDLLHOOKSTRUCT(ctypes.Structure):
    _fields_ = [
        ("vkCode", wintypes.DWORD),
        ("scanCode", wintypes.DWORD),
        ("flags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


HOOKPROC = WINFUNCTYPE(LRESULT, ctypes.c_int, WPARAM, LPARAM)

kernel32.GetModuleHandleW.argtypes = [wintypes.LPCWSTR]
kernel32.GetModuleHandleW.restype = wintypes.HMODULE
user32.SetWindowsHookExW.argtypes = [ctypes.c_int, HOOKPROC, wintypes.HINSTANCE, wintypes.DWORD]
user32.SetWindowsHookExW.restype = wintypes.HHOOK
user32.UnhookWindowsHookEx.argtypes = [wintypes.HHOOK]
user32.UnhookWindowsHookEx.restype = wintypes.BOOL
user32.CallNextHookEx.argtypes = [wintypes.HHOOK, ctypes.c_int, WPARAM, LPARAM]
user32.CallNextHookEx.restype = LRESULT
user32.MapVirtualKeyW.argtypes = [wintypes.UINT, wintypes.UINT]
user32.MapVirtualKeyW.restype = wintypes.UINT


def _scan_and_flags(info: KBDLLHOOKSTRUCT) -> tuple[int, int]:
    """返回 (扫描码, 标志)。屏幕键盘、远程桌面等来源不带扫描码，按虚拟键码补出来，否则键位对不上。"""
    scan, flags = info.scanCode, info.flags
    if scan == 0 and info.vkCode:
        mapped = user32.MapVirtualKeyW(info.vkCode, MAPVK_VK_TO_VSC_EX)
        if mapped:
            scan = mapped & 0xFF
            if mapped & 0xFF00 == 0xE000:
                flags |= LLKHF_EXTENDED
    return scan, flags


class KeyboardHook:
    """全局低级键盘钩子。

    on_key(键ID, 是否按下) 对每个物理按键事件被调用一次。
    blocking() 返回 True 时按键被吞掉，游戏和系统都收不到。
    include_injected=True 时软件注入的按键也会被上报和屏蔽（默认不碰，留给技术验证脚本用）。
    """

    def __init__(self, on_key, blocking, include_injected: bool = False):
        self._on_key = on_key
        self._blocking = blocking
        self._include_injected = include_injected
        self._proc = HOOKPROC(self._low_level_proc)  # 必须保持引用，否则会被回收
        self._hook = None

    def install(self) -> None:
        if self._hook:
            return
        hook = user32.SetWindowsHookExW(WH_KEYBOARD_LL, self._proc, kernel32.GetModuleHandleW(None), 0)
        if not hook:
            raise ctypes.WinError(ctypes.get_last_error(), "安装键盘钩子失败")
        self._hook = hook

    def uninstall(self) -> None:
        if self._hook:
            user32.UnhookWindowsHookEx(self._hook)
            self._hook = None

    def _low_level_proc(self, n_code, w_param, l_param):
        try:
            if n_code == HC_ACTION and w_param in _KEY_MESSAGES:
                info = KBDLLHOOKSTRUCT.from_address(l_param)
                if self._include_injected or not info.flags & LLKHF_INJECTED:
                    scan, flags = _scan_and_flags(info)
                    key = key_id_from_hook(scan, flags, info.vkCode)
                    self._on_key(key, not info.flags & LLKHF_UP)
                    if self._blocking():
                        return 1
        except Exception:
            pass  # 出错时放行：宁可漏屏蔽，也不能把键盘锁死
        return user32.CallNextHookEx(None, n_code, w_param, l_param)
