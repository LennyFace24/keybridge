"""冒烟测试：真正启动桥接，用软件注入的按键走完整条链路，不需要人按键。

  py tools/smoke_run.py

覆盖：钩子回调 -> 热键 / 消息循环 -> 键区引擎 -> 虚拟手柄 -> XInput 读回。
没覆盖的只剩「物理键盘 -> 系统钩子」这一段，需要人手动验证。
运行期间键盘会被接管约 2 秒。
"""
from __future__ import annotations

import ctypes
import os
import sys
import threading
import time
from ctypes import POINTER, Structure, Union, byref, wintypes

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
sys.path.insert(0, os.path.join(ROOT, "tools"))

from keybridge.app import App  # noqa: E402
from keybridge.config import load  # noqa: E402
from keybridge.msgwindow import user32  # noqa: E402
from xinput_probe import read_states  # noqa: E402

INPUT_KEYBOARD = 1
KEYEVENTF_KEYUP = 0x0002
THRESHOLD = 20000
VK = {"W": 0x57, "LCtrl": 0xA2, "LAlt": 0xA4, "F12": 0x7B}


class KEYBDINPUT(Structure):
    _fields_ = [
        ("wVk", wintypes.WORD), ("wScan", wintypes.WORD), ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD), ("dwExtraInfo", ctypes.c_size_t),
    ]


class MOUSEINPUT(Structure):
    _fields_ = [
        ("dx", wintypes.LONG), ("dy", wintypes.LONG), ("mouseData", wintypes.DWORD),
        ("dwFlags", wintypes.DWORD), ("time", wintypes.DWORD), ("dwExtraInfo", ctypes.c_size_t),
    ]


class HARDWAREINPUT(Structure):
    _fields_ = [("uMsg", wintypes.DWORD), ("wParamL", wintypes.WORD), ("wParamH", wintypes.WORD)]


class _INPUT_UNION(Union):
    _fields_ = [("mi", MOUSEINPUT), ("ki", KEYBDINPUT), ("hi", HARDWAREINPUT)]


class INPUT(Structure):
    _anonymous_ = ("data",)
    _fields_ = [("type", wintypes.DWORD), ("data", _INPUT_UNION)]


user32.SendInput.argtypes = [wintypes.UINT, POINTER(INPUT), ctypes.c_int]
user32.SendInput.restype = wintypes.UINT


def send(vk: int, up: bool = False) -> None:
    item = INPUT(type=INPUT_KEYBOARD)
    item.ki = KEYBDINPUT(wVk=vk, wScan=0, dwFlags=KEYEVENTF_KEYUP if up else 0, time=0, dwExtraInfo=0)
    user32.SendInput(1, byref(item), ctypes.sizeof(INPUT))


def connected() -> set[int]:
    return {index for index, state in enumerate(read_states()) if state is not None}


def drive(app: App, results: dict) -> None:
    """在桥接运行期间注入按键并检查结果，结束时请求退出。"""
    try:
        time.sleep(0.4)
        results["slots"] = connected()
        send(VK["W"])
        time.sleep(0.4)
        results["p1_up"] = any(s is not None and s.Gamepad.sThumbLY > THRESHOLD for s in read_states())
        send(VK["W"], up=True)
        time.sleep(0.3)
        results["p1_neutral"] = all(s is None or abs(s.Gamepad.sThumbLY) < 2000 for s in read_states())
        for name in ("LCtrl", "LAlt", "F12"):
            send(VK[name])
        time.sleep(0.4)
        results["paused"] = app.takeover is False
    finally:
        for name in ("W", "F12", "LAlt", "LCtrl"):  # 不管成败都把键全部抬起
            send(VK[name], up=True)
        time.sleep(0.3)
        app.request_quit()


def main() -> int:
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError):
        pass

    # 硬看门狗：桥接卡住时键盘会一直被屏蔽，到点直接结束进程（钩子随进程一起消失）
    threading.Thread(
        target=lambda: (time.sleep(20), print("看门狗：桥接没有按时退出，强制结束", flush=True), os._exit(3)),
        daemon=True,
    ).start()

    before = connected()
    print(f"启动前已连接的 XInput 槽位: {sorted(before) or '无'}")
    results: dict = {}

    def on_start(app: App) -> None:
        threading.Thread(target=drive, args=(app, results), daemon=True).start()

    code = App(load(), num_players=2, verbose=True, on_start=on_start, include_injected=True).run()
    time.sleep(0.5)
    after = connected()

    failures = []

    def check(label: str, ok: bool, detail: str = "") -> None:
        print(("通过  " if ok else "失败  ") + label + (f"  ({detail})" if detail else ""))
        if not ok:
            failures.append(label)

    check("启动成功并正常退出", code == 0, f"返回码 {code}")
    check("运行期间出现 2 个虚拟手柄", len(results.get("slots", set()) - before) == 2, f"看到的槽位 {sorted(results.get('slots', set()))}")
    check("注入 W：P1 左摇杆朝上", bool(results.get("p1_up")))
    check("抬起 W：左摇杆回中", bool(results.get("p1_neutral")))
    check("注入 Ctrl+Alt+F12：接管在钩子里立即暂停", bool(results.get("paused")))
    check("退出后虚拟手柄消失", after == before, f"槽位 {sorted(after)}")
    print("\n全部通过" if not failures else f"\n失败 {len(failures)} 项: {failures}")
    return 0 if not failures else 1


if __name__ == "__main__":
    sys.exit(main())
