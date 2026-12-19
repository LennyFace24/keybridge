"""技术验证：实测低级键盘钩子与 Raw Input 的关系。

  py tools/spike_hook.py            手动：按提示在键盘上按键（结论以此为准）
  py tools/spike_hook.py --auto     自动：用软件注入按键代替手按，不需要人在场

验证四件事：
  A0 偷看自检  在钩子回调里能否看到消息队列中已有的 WM_INPUT（A1 的前提）
  A1 顺序      钩子回调执行时，这次按键自己的 WM_INPUT 是否已经在消息队列里
  A2 设备区分  Raw Input 能否分辨不同的物理键盘（只对手动模式有意义）
  B  屏蔽      钩子屏蔽按键后，Raw Input 是否还收得到
"""
from __future__ import annotations

import argparse
import ctypes
import os
import sys
import time
from ctypes import POINTER, Structure, Union, byref, wintypes

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)

from keybridge.device_watch import WM_INPUT, RawInputWatcher, list_keyboards, read_raw_input  # noqa: E402
from keybridge.hook import KeyboardHook  # noqa: E402
from keybridge.keymap import key_name  # noqa: E402
from keybridge.msgwindow import MSG, MessageWindow, user32  # noqa: E402

PM_NOREMOVE = 0x0000
PM_NOYIELD = 0x0002
INPUT_KEYBOARD = 1
KEYEVENTF_KEYUP = 0x0002
INJECT_VK = 0xE8  # 系统未分配的虚拟键：注入后不会在任何窗口里打出字符

# 钩子执行时消息队列的状态
QUEUE_EMPTY = 0  # 队列里没有 WM_INPUT
QUEUE_OTHER = 1  # 有 WM_INPUT，但是更早的按键留下的
QUEUE_OWN = 2  # 这次按键自己的 WM_INPUT 已经在队列里


# ---- 软件注入按键（自动模式用）----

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


def inject_press() -> None:
    for flags in (0, KEYEVENTF_KEYUP):
        item = INPUT(type=INPUT_KEYBOARD)
        item.ki = KEYBDINPUT(wVk=INJECT_VK, wScan=0, dwFlags=flags, time=0, dwExtraInfo=0)
        user32.SendInput(1, byref(item), ctypes.sizeof(INPUT))


# ---- 记录器----

class Recorder:
    """同时记录钩子回调和 Raw Input 收到的按键。"""

    def __init__(self, window: MessageWindow):
        self._window = window
        self.hook_events: list[tuple[int, bool, int]] = []  # (键ID, 按下, 钩子执行时的队列状态)
        self.raw_events: list[tuple[int, bool, int]] = []  # (键ID, 按下, 设备句柄)

    def on_key(self, key: int, down: bool) -> None:
        self.hook_events.append((key, down, self._queue_state(key, down)))

    def on_raw(self, key: int, down: bool, handle: int) -> None:
        self.raw_events.append((key, down, handle or 0))

    def reset(self) -> None:
        self.hook_events.clear()
        self.raw_events.clear()

    def _queue_state(self, key: int, down: bool) -> int:
        """在钩子回调里偷看消息队列（不取出、不派发），看 WM_INPUT 来没来。"""
        msg = MSG()
        if not user32.PeekMessageW(byref(msg), self._window.hwnd, WM_INPUT, WM_INPUT, PM_NOREMOVE | PM_NOYIELD):
            return QUEUE_EMPTY
        event = read_raw_input(msg.lParam)
        return QUEUE_OWN if event is not None and event[0] == key and event[1] == down else QUEUE_OTHER


def pump_for(window: MessageWindow, seconds: float) -> None:
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if not window.pump(20):
            return


def run_phase(window: MessageWindow, recorder: Recorder, blocking: bool, auto: bool,
              presses: int, first_wait: float, extra_wait: float) -> bool:
    """跑一个阶段，返回是否收到了按键。"""
    recorder.reset()
    hook = KeyboardHook(recorder.on_key, lambda: blocking, include_injected=True)
    hook.install()
    try:
        if auto:
            for _ in range(presses):
                inject_press()
                pump_for(window, 0.12)  # 每次按完都把消息队列清空
            pump_for(window, 0.3)
        else:
            deadline = time.monotonic() + first_wait
            while not recorder.hook_events and time.monotonic() < deadline:
                window.pump(50)
            if recorder.hook_events:
                deadline = time.monotonic() + extra_wait
                while time.monotonic() < deadline and sum(1 for e in recorder.hook_events if e[1]) < presses:
                    window.pump(50)
    finally:
        hook.uninstall()
    return any(e[1] for e in recorder.hook_events)


def peek_self_check(window: MessageWindow) -> bool:
    """A0：连着注入按下和抬起、中间不处理消息。抬起事件的钩子执行时，按下事件的 WM_INPUT 应该还在队列里。"""
    recorder = Recorder(window)
    hook = KeyboardHook(recorder.on_key, lambda: False, include_injected=True)
    hook.install()
    try:
        inject_press()  # 按下、抬起之间不 pump
        pump_for(window, 0.3)
    finally:
        hook.uninstall()
    print(f"  钩子看到的消息队列状态: {[e[2] for e in recorder.hook_events]}")
    return any(e[2] != QUEUE_EMPTY for e in recorder.hook_events)


def main() -> int:
    parser = argparse.ArgumentParser(description="实测键盘钩子与 Raw Input 的关系")
    parser.add_argument("--auto", action="store_true", help="用软件注入按键代替手按")
    args = parser.parse_args()
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError):
        pass

    keyboards = list_keyboards()
    print(f"当前连接的键盘: {len(keyboards)} 个")
    for keyboard in keyboards:
        print(f"  VID_{keyboard['vendor_id']:04X}&PID_{keyboard['product_id']:04X}  按键数 {keyboard['key_count']}")

    window = MessageWindow()
    recorder = Recorder(window)
    watcher = RawInputWatcher(window.hwnd, on_change=lambda *_: None, on_key=recorder.on_raw)
    window.on_message = watcher.handle
    valid = True
    peek_ok = True
    try:
        watcher.register()

        if args.auto:
            print("\n== A0 偷看自检 ==")
            peek_ok = peek_self_check(window)
            print("  " + ("钩子里能看到队列里已有的 WM_INPUT，偷看机制有效" if peek_ok else "钩子里看不到 WM_INPUT，A1 的结论不可靠"))

        presses = 5
        print("\n== 阶段 A：不屏蔽 ==")
        if args.auto:
            print(f"注入 {presses} 次按键 ...")
        else:
            print(f"请先点一下这个命令行窗口，然后在 60 秒内随便按几个字母键，至少按 {presses} 次。")
            print("注意：这一阶段按键不会被屏蔽，会打到当前窗口里。")
        if not run_phase(window, recorder, blocking=False, auto=args.auto, presses=presses, first_wait=60, extra_wait=15):
            print("没有收到按键，这一阶段无效。")
            valid = False
        analyse(recorder, "A")
        hooks_a, raws_a = list(recorder.hook_events), list(recorder.raw_events)

        print("\n== 阶段 B：屏蔽 ==")
        if args.auto:
            print(f"注入 {presses} 次按键 ...")
        else:
            print(f"现在开始屏蔽。请在 60 秒内再按几个键，至少按 {presses} 次。按键不会打到任何窗口。")
        if not run_phase(window, recorder, blocking=True, auto=args.auto, presses=presses, first_wait=60, extra_wait=15):
            print("没有收到按键，这一阶段无效。")
            valid = False
        analyse(recorder, "B")
        raws_b = list(recorder.raw_events)
    finally:
        window.destroy()

    print("\n== 结论 ==")
    if not valid:
        print("按键不足，结论无效。请重新运行并多按几个键。")
        return 1

    own = sum(1 for e in hooks_a if e[2] == QUEUE_OWN)
    total = len(hooks_a)
    if not peek_ok:
        print(f"A1 顺序     本次按键的 WM_INPUT 已入队: {own}/{total}（偷看机制无效，无法下结论）")
    else:
        print(f"A1 顺序     本次按键的 WM_INPUT 已入队: {own}/{total}  ->  "
              + ("钩子先于 Raw Input，钩子里无法知道是哪个键盘" if own == 0
                 else "Raw Input 先于钩子，钩子里可以查到设备（与调研结论不符）"))

    devices = {handle for _, _, handle in raws_a if handle}
    if args.auto:
        print("A2 设备区分 自动模式注入的按键没有设备信息，此项需手动模式验证")
    elif not raws_a:
        print("A2 设备区分 未屏蔽阶段 Raw Input 没收到按键，无法判断")
    else:
        print(f"A2 设备区分 Raw Input 看到 {len(devices)} 个不同键盘  ->  "
              + ("能分辨多个键盘" if len(devices) >= 2 else "只看到 1 个键盘，想验证多键盘区分需要至少插 2 个"))

    print(f"B  屏蔽     钩子收到 {len(recorder.hook_events) and sum(1 for e in recorder.hook_events if e[1])} 次按键，"
          f"Raw Input 收到 {len(raws_b)} 个事件  ->  "
          + ("屏蔽对 Raw Input 也生效，游戏读不到被屏蔽的键" if not raws_b and raws_a
             else "屏蔽后 Raw Input 仍能收到（与调研结论不符）" if raws_b
             else "未屏蔽阶段也没收到 Raw Input，无法判断"))
    if args.auto:
        print("\n注意：自动模式用的是软件注入的按键，物理键盘的结论请再跑一次不带 --auto 的手动模式。")
    print("虚拟手柄自检请运行: py tools/e2e_check.py")
    return 0


def analyse(recorder: Recorder, label: str) -> None:
    hooks, raws = recorder.hook_events, recorder.raw_events
    downs = sum(1 for e in hooks if e[1])
    states = {QUEUE_EMPTY: 0, QUEUE_OTHER: 0, QUEUE_OWN: 0}
    for e in hooks:
        states[e[2]] += 1
    print(f"阶段 {label}: 钩子收到 {len(hooks)} 个事件（按下 {downs} 次），Raw Input 收到 {len(raws)} 个事件；"
          f"钩子执行时队列状态 队列为空 {states[QUEUE_EMPTY]}、他人遗留 {states[QUEUE_OTHER]}、自己的已入队 {states[QUEUE_OWN]}")
    for key, down, _ in hooks[:4]:
        print(f"  钩子  {key_name(key)} {'按下' if down else '抬起'}")
    for key, down, handle in raws[:4]:
        print(f"  Raw   {key_name(key)} {'按下' if down else '抬起'}  设备句柄 {handle}")


if __name__ == "__main__":
    sys.exit(main())
