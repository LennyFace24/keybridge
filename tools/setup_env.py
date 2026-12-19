"""环境检查与依赖安装。

  py tools/setup_env.py --check     只读检查，不改任何东西
  py tools/setup_env.py --install   安装 vgamepad；缺 ViGEmBus 驱动时用 winget 安装
"""
from __future__ import annotations

import argparse
import ctypes
import importlib.metadata
import os
import struct
import subprocess
import sys
import winreg
from ctypes import POINTER, Structure, byref, wintypes
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

VIGEMBUS_SYS = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "drivers" / "ViGEmBus.sys"
VIGEMBUS_MIN = (1, 17)  # vgamepad 声明只在这版及以后测试过
VIGEMBUS_WINGET_ID = "ViGEm.ViGEmBus"
HVCI_KEY = r"SYSTEM\CurrentControlSet\Control\Device\Scenarios\HypervisorEnforcedCodeIntegrity"
MIN_PYTHON = (3, 10)

_version = ctypes.WinDLL("version")


class _FIXEDFILEINFO(Structure):
    _fields_ = [(name, wintypes.DWORD) for name in (
        "dwSignature", "dwStrucVersion", "dwFileVersionMS", "dwFileVersionLS", "dwProductVersionMS",
        "dwProductVersionLS", "dwFileFlagsMask", "dwFileFlags", "dwFileOS", "dwFileType",
        "dwFileSubtype", "dwFileDateMS", "dwFileDateLS")]


_version.GetFileVersionInfoSizeW.argtypes = [wintypes.LPCWSTR, POINTER(wintypes.DWORD)]
_version.GetFileVersionInfoSizeW.restype = wintypes.DWORD
_version.GetFileVersionInfoW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID]
_version.GetFileVersionInfoW.restype = wintypes.BOOL
_version.VerQueryValueW.argtypes = [wintypes.LPCVOID, wintypes.LPCWSTR, POINTER(wintypes.LPVOID), POINTER(wintypes.UINT)]
_version.VerQueryValueW.restype = wintypes.BOOL


def file_version(path: Path) -> tuple[int, int, int, int] | None:
    if not path.exists():
        return None
    size = _version.GetFileVersionInfoSizeW(str(path), None)
    if not size:
        return None
    data = ctypes.create_string_buffer(size)
    if not _version.GetFileVersionInfoW(str(path), 0, size, data):
        return None
    pointer = wintypes.LPVOID()
    length = wintypes.UINT()
    if not _version.VerQueryValueW(data, "\\", byref(pointer), byref(length)):
        return None
    info = ctypes.cast(pointer, POINTER(_FIXEDFILEINFO)).contents
    return (info.dwFileVersionMS >> 16, info.dwFileVersionMS & 0xFFFF,
            info.dwFileVersionLS >> 16, info.dwFileVersionLS & 0xFFFF)


def hvci_state() -> str:
    try:
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, HVCI_KEY) as key:
            return "开启" if winreg.QueryValueEx(key, "Enabled")[0] else "关闭"
    except OSError:
        return "未启用（系统没有这项配置）"


def is_admin() -> bool:
    return bool(ctypes.windll.shell32.IsUserAnAdmin())


def vgamepad_version() -> str | None:
    try:
        return importlib.metadata.version("vgamepad")
    except importlib.metadata.PackageNotFoundError:
        return None


def report() -> bool:
    """打印环境信息，返回是否有阻断性问题。"""
    ok = True
    print(f"Python      {sys.version.split()[0]}  {struct.calcsize('P') * 8} 位  {sys.executable}")
    if sys.version_info < MIN_PYTHON or struct.calcsize("P") != 8:
        print("            需要 64 位的 Python 3.10 或更新版本")
        ok = False

    windows = sys.getwindowsversion()
    print(f"Windows     {windows.major}.{windows.minor}  内部版本 {windows.build}")
    print(f"管理员权限  {'是' if is_admin() else '否'}")

    version = file_version(VIGEMBUS_SYS)
    if version is None:
        print(f"ViGEmBus    未安装（找不到 {VIGEMBUS_SYS}）")
    else:
        print(f"ViGEmBus    {'.'.join(map(str, version))}")
        if version[:2] < VIGEMBUS_MIN:
            print(f"            版本过旧，建议升级到 {VIGEMBUS_MIN[0]}.{VIGEMBUS_MIN[1]} 或更新版本")

    installed = vgamepad_version()
    print(f"vgamepad    {installed or '未安装'}")
    print(f"内存完整性  {hvci_state()}")
    print(f"XInput      {'可用' if os.path.exists(os.path.join(os.environ.get('SystemRoot', r'C:\Windows'), 'System32', 'xinput1_4.dll')) else '找不到 xinput1_4.dll'}")

    from keybridge.device_watch import list_keyboards

    keyboards = list_keyboards()
    print(f"键盘        已连接 {len(keyboards)} 个")
    for keyboard in keyboards:
        print(f"            VID_{keyboard['vendor_id']:04X}&PID_{keyboard['product_id']:04X}  按键数 {keyboard['key_count']}")

    if version is None or installed is None:
        print("\n缺少依赖：运行  py tools/setup_env.py --install")
        ok = False
    return ok


def install() -> int:
    if vgamepad_version() is None:
        # 不让 pip 顺带安装 vgamepad 自带的旧驱动，驱动统一用官方安装包
        env = dict(os.environ, VGAMEPAD_SKIP_VIGEMBUS_INSTALL="true")
        print("安装 vgamepad ...")
        subprocess.check_call([sys.executable, "-m", "pip", "install", "vgamepad"], env=env)

    version = file_version(VIGEMBUS_SYS)
    if version is None or version[:2] < VIGEMBUS_MIN:
        print(f"安装 ViGEmBus（winget 包 {VIGEMBUS_WINGET_ID}），会弹出权限确认，可能需要重启 ...")
        result = subprocess.call([
            "winget", "install", "--id", VIGEMBUS_WINGET_ID, "-e",
            "--accept-source-agreements", "--accept-package-agreements",
        ])
        if result != 0:
            print("winget 安装失败：请手动从 https://github.com/nefarius/ViGEmBus/releases 下载安装。")
            return 1
    else:
        print(f"ViGEmBus {'.'.join(map(str, version))} 已安装，跳过。")

    print("\n安装完成，重新检查：")
    return 0 if report() else 1


def main() -> int:
    parser = argparse.ArgumentParser(description="KeyBridge 环境检查与依赖安装")
    parser.add_argument("--check", action="store_true", help="只检查，不安装")
    parser.add_argument("--install", action="store_true", help="安装缺少的依赖")
    args = parser.parse_args()
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError):
        pass
    if args.install:
        return install()
    return 0 if report() else 1


if __name__ == "__main__":
    sys.exit(main())
