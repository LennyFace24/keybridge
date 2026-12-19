"""管理员权限：钩子只对同权限或更低权限的窗口生效，游戏若以管理员运行，我们也得是。"""
from __future__ import annotations

import ctypes
import subprocess
from ctypes import wintypes

_shell32 = ctypes.WinDLL("shell32", use_last_error=True)
_shell32.IsUserAnAdmin.restype = wintypes.BOOL
_shell32.ShellExecuteW.argtypes = [
    wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.LPCWSTR, ctypes.c_int,
]
_shell32.ShellExecuteW.restype = wintypes.HINSTANCE


def is_admin() -> bool:
    return bool(_shell32.IsUserAnAdmin())


def relaunch_as_admin(args: list[str], cwd: str) -> bool:
    """用管理员身份重新启动 args（用户拒绝了 UAC 时返回 False）。"""
    result = _shell32.ShellExecuteW(None, "runas", args[0], subprocess.list2cmdline(args[1:]), cwd, 1)
    return result is not None and int(result) > 32
