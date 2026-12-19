"""用 XInput 读回虚拟手柄的状态，用来验证桥接的输出（不需要打开 joy.cpl）。

  py tools/xinput_probe.py            读一次并打印
  py tools/xinput_probe.py --watch    持续打印状态变化，Ctrl+C 结束
"""
from __future__ import annotations

import argparse
import ctypes
import sys
import time
from ctypes import POINTER, Structure, c_short, wintypes

XINPUT_ERROR_SUCCESS = 0
BUTTON_NAMES = [
    (0x0001, "DPAD_UP"), (0x0002, "DPAD_DOWN"), (0x0004, "DPAD_LEFT"), (0x0008, "DPAD_RIGHT"),
    (0x0010, "START"), (0x0020, "BACK"), (0x0040, "LS_CLICK"), (0x0080, "RS_CLICK"),
    (0x0100, "LB"), (0x0200, "RB"), (0x0400, "GUIDE"),
    (0x1000, "A"), (0x2000, "B"), (0x4000, "X"), (0x8000, "Y"),
]


class XINPUT_GAMEPAD(Structure):
    _fields_ = [
        ("wButtons", wintypes.WORD),
        ("bLeftTrigger", ctypes.c_ubyte),
        ("bRightTrigger", ctypes.c_ubyte),
        ("sThumbLX", c_short),
        ("sThumbLY", c_short),
        ("sThumbRX", c_short),
        ("sThumbRY", c_short),
    ]


class XINPUT_STATE(Structure):
    _fields_ = [("dwPacketNumber", wintypes.DWORD), ("Gamepad", XINPUT_GAMEPAD)]


_xinput = ctypes.WinDLL("xinput1_4")
_xinput.XInputGetState.argtypes = [wintypes.DWORD, POINTER(XINPUT_STATE)]
_xinput.XInputGetState.restype = wintypes.DWORD


def read_states() -> list[XINPUT_STATE | None]:
    """4 个 XInput 槽位的状态，没插手柄的槽位是 None。"""
    states = []
    for index in range(4):
        state = XINPUT_STATE()
        states.append(state if _xinput.XInputGetState(index, ctypes.byref(state)) == XINPUT_ERROR_SUCCESS else None)
    return states


def describe(state: XINPUT_STATE) -> str:
    pad = state.Gamepad
    buttons = [name for bit, name in BUTTON_NAMES if pad.wButtons & bit]
    return (
        f"按钮={','.join(buttons) or '无'}  LT={pad.bLeftTrigger:3d} RT={pad.bRightTrigger:3d}  "
        f"左摇杆=({pad.sThumbLX / 32767:+.2f},{pad.sThumbLY / 32767:+.2f})  "
        f"右摇杆=({pad.sThumbRX / 32767:+.2f},{pad.sThumbRY / 32767:+.2f})"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description="用 XInput 查看手柄状态")
    parser.add_argument("--watch", action="store_true", help="持续打印状态变化")
    args = parser.parse_args()
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError):
        pass

    if not args.watch:
        for index, state in enumerate(read_states()):
            print(f"槽位 {index}: {describe(state) if state else '未连接'}")
        return 0

    last = None
    try:
        while True:
            states = read_states()
            text = [describe(s) if s else "未连接" for s in states]
            if text != last:
                for index, line in enumerate(text):
                    print(f"槽位 {index}: {line}")
                print("-" * 60, flush=True)
                last = text
            time.sleep(0.01)
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    sys.exit(main())
