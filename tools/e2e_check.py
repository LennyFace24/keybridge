"""端到端自检：不经过物理键盘，直接把合成按键喂给键区引擎，再用 XInput 读回虚拟手柄状态。

  py tools/e2e_check.py
"""
from __future__ import annotations

import os
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
sys.path.insert(0, os.path.join(ROOT, "tools"))

from keybridge import keymap  # noqa: E402
from keybridge.config import load  # noqa: E402
from keybridge.pads import PadBank  # noqa: E402
from keybridge.zones import Engine  # noqa: E402
from xinput_probe import describe, read_states  # noqa: E402

THRESHOLD = 20000  # 摇杆判定阈值（满量程 32767）


def kid(name: str) -> int:
    return keymap.key_id(name)


def active_slots() -> dict[int, dict]:
    """各已连接槽位的简化状态。"""
    result = {}
    for index, state in enumerate(read_states()):
        if state is None:
            continue
        pad = state.Gamepad
        result[index] = {
            "lx": pad.sThumbLX, "ly": pad.sThumbLY,
            "buttons": [name for bit, name in _BUTTONS if pad.wButtons & bit],
            "lt": pad.bLeftTrigger,
        }
    return result


_BUTTONS = [
    (0x1000, "A"), (0x2000, "B"), (0x4000, "X"), (0x8000, "Y"), (0x0100, "LB"), (0x0200, "RB"),
    (0x0010, "START"), (0x0020, "BACK"),
]


def main() -> int:
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError):
        pass

    before = {index for index, state in enumerate(read_states()) if state is not None}
    print(f"开始前已连接的 XInput 手柄槽位: {sorted(before) or '无'}")

    players = load()["players"][:2]
    engine = Engine(players)
    pads = PadBank(len(players))
    engine.on_pad_change = pads.apply
    failures = []

    def settle():
        time.sleep(0.15)  # 给驱动一点时间上报
        return active_slots()

    def check(label: str, condition: bool, detail: str = "") -> None:
        print(("通过  " if condition else "失败  ") + label + (f"  ({detail})" if detail else ""))
        if not condition:
            failures.append(label)

    try:
        # 找出 P1 的槽位：只有 P1 有动作的那个槽位
        engine.feed(kid("W"), True)
        states = settle()
        moving = [s for s, st in states.items() if st["ly"] > THRESHOLD and abs(st["lx"]) < THRESHOLD]
        check("P1 按 W：有且只有一个手柄的左摇杆朝上", len(moving) == 1, f"槽位 {moving}")
        if len(moving) != 1:
            return 1
        p1 = moving[0]

        engine.feed(kid("D"), True)
        st = settle()[p1]
        check("P1 再按 D：左摇杆斜向右上", st["lx"] > THRESHOLD and st["ly"] > THRESHOLD, describe(read_states()[p1]))
        engine.feed(kid("W"), False)
        st = settle()[p1]
        check("P1 松开 W：左摇杆朝右", st["lx"] > THRESHOLD and abs(st["ly"]) < THRESHOLD)
        engine.feed(kid("D"), False)
        engine.feed(kid("Space"), True)
        engine.feed(kid("Z"), True)
        st = settle()[p1]
        check("P1 按 Space 和 Z：A 按下、左扳机踩满", st["buttons"] == ["A"] and st["lt"] == 255, f"{st['buttons']} LT={st['lt']}")
        engine.feed(kid("Space"), False)
        st = settle()[p1]
        check("P1 松开 Space：A 弹起", "A" not in st["buttons"])

        engine.feed(kid("I"), True)
        engine.feed(kid("H"), True)
        states = settle()
        others = [s for s, st in states.items() if s != p1 and st["ly"] > THRESHOLD]
        check("P2 按 I 和 H：另一个手柄朝上并按下 A", len(others) == 1 and states[others[0]]["buttons"] == ["A"], f"槽位 {others}")

        engine.release_all()
        states = settle()
        idle = all(abs(st["lx"]) < THRESHOLD and abs(st["ly"]) < THRESHOLD and not st["buttons"] for st in states.values())
        check("全部松开：所有手柄回到中位", idle)
    finally:
        pads.close()

    time.sleep(0.3)
    after = {index for index, state in enumerate(read_states()) if state is not None}
    check("关闭后虚拟手柄消失", after == before, f"槽位 {sorted(after)}")
    print("\n全部通过" if not failures else f"\n失败 {len(failures)} 项: {failures}")
    return 0 if not failures else 1


if __name__ == "__main__":
    sys.exit(main())
