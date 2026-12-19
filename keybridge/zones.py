"""键区映射引擎：按键事件 -> 各玩家的虚拟手柄状态。

这一层是纯逻辑，不碰 Windows API，方便单元测试。
分区模式下没有「哪个键盘」的信息，玩家完全由按键所在的键区决定。
"""
from __future__ import annotations

import math
from dataclasses import dataclass

STICKS = (("left_stick", "LS"), ("right_stick", "RS"))
STICK_TARGETS = {
    prefix: (f"{prefix}_UP", f"{prefix}_DOWN", f"{prefix}_LEFT", f"{prefix}_RIGHT")
    for prefix in ("LS", "RS")
}
ANALOG_BUTTONS = frozenset({"LT", "RT"})
BUTTONS = frozenset({
    "A", "B", "X", "Y", "LB", "RB", "LT", "RT", "BACK", "START",
    "LS_CLICK", "RS_CLICK", "GUIDE",
    "DPAD_UP", "DPAD_DOWN", "DPAD_LEFT", "DPAD_RIGHT",
})


@dataclass(frozen=True)
class PadState:
    """一个虚拟手柄的完整状态。摇杆取值 -1.0 到 1.0，扳机 0.0 到 1.0。"""

    lx: float = 0.0
    ly: float = 0.0
    rx: float = 0.0
    ry: float = 0.0
    lt: float = 0.0
    rt: float = 0.0
    buttons: frozenset[str] = frozenset()


@dataclass(frozen=True)
class Hotkey:
    """组合键：trigger 是最后按下的那个键，mods 是其余必须按住的键。

    mods 里每一项是一组可互相替代的键（比如左/右 Ctrl 任选一个），任一按下即算满足。
    """

    name: str
    label: str  # 给人看的写法，比如 Ctrl+Alt+F12
    trigger: int
    mods: tuple[frozenset[int], ...]

    def satisfied_by(self, down: set[int]) -> bool:
        return all(bool(alt & down) for alt in self.mods)


def _normalize(x: float, y: float) -> tuple[float, float]:
    """斜向时把 (1, 1) 归一化成 (0.707, 0.707)，和真实摇杆的量程一致。"""
    if x and y:
        scale = 1.0 / math.sqrt(2.0)
        return x * scale, y * scale
    return x, y


class Engine:
    """把按键事件翻译成每个玩家的 PadState。

    players: [{"name": "P1", "targets": {"LS_UP": 键ID, "A": 键ID, ...}}, ...]
    on_pad_change: 某个玩家的状态变化时被调用，签名为 (玩家序号, PadState)。
    """

    def __init__(self, players: list[dict]):
        self.players = players
        self._targets: list[dict[str, int]] = [dict(p["targets"]) for p in players]
        self._by_key: dict[int, list[int]] = {}
        self._target_of: list[dict[int, str]] = []  # 每个玩家的 键ID -> 功能名
        for index, targets in enumerate(self._targets):
            self._target_of.append({kid: target for target, kid in targets.items()})
            for kid in targets.values():
                self._by_key.setdefault(kid, []).append(index)
        self._pressed: list[set[int]] = [set() for _ in players]
        self._down: set[int] = set()
        self._last: list[PadState | None] = [None] * len(players)
        self.on_pad_change = None

    def feed(self, key: int, down: bool) -> None:
        if down:
            if key in self._down:
                return  # 系统自动重复触发的按下，忽略
            self._down.add(key)
        else:
            if key not in self._down:
                return  # 没有对应的按下（比如接管开始前就按住的键），忽略
            self._down.discard(key)
        for index in self._by_key.get(key, ()):
            if down:
                self._pressed[index].add(key)
            else:
                self._pressed[index].discard(key)
            self._emit(index)

    def release_all(self) -> None:
        """松开所有按键（暂停接管、设备拔出、防止卡键时用）。"""
        self._down.clear()
        for index in range(len(self.players)):
            self._pressed[index].clear()
            self._emit(index)

    def pressed_keys(self, index: int) -> set[int]:
        return set(self._pressed[index])

    def target_of(self, index: int, key: int) -> str | None:
        """这个键在该玩家手里对应哪个功能，没绑定返回 None。"""
        return self._target_of[index].get(key)

    def state(self, index: int) -> PadState:
        targets = self._targets[index]
        pressed = self._pressed[index]

        def held(target: str) -> bool:
            return target in targets and targets[target] in pressed

        def stick(prefix: str) -> tuple[float, float]:
            up, down, left, right = STICK_TARGETS[prefix]
            x = float(held(right)) - float(held(left))
            y = float(held(up)) - float(held(down))
            return _normalize(x, y)

        lx, ly = stick("LS")
        rx, ry = stick("RS")
        return PadState(
            lx=lx,
            ly=ly,
            rx=rx,
            ry=ry,
            lt=float(held("LT")),
            rt=float(held("RT")),
            buttons=frozenset(b for b in targets if b in BUTTONS and b not in ANALOG_BUTTONS and held(b)),
        )

    def _emit(self, index: int) -> None:
        state = self.state(index)
        if state != self._last[index]:
            self._last[index] = state
            if self.on_pad_change is not None:
                self.on_pad_change(index, state)


class HotkeyTracker:
    """热键检测：组合键里最后一个键按下、且其余键都已按住时触发。

    feed() 返回触发的热键名，没触发时返回 None。
    """

    def __init__(self, hotkeys: dict[str, Hotkey]):
        self._hotkeys = list(hotkeys.values())
        self._down: set[int] = set()

    def feed(self, key: int, down: bool) -> str | None:
        if not down:
            self._down.discard(key)
            return None
        if key in self._down:
            return None  # 自动重复
        self._down.add(key)
        for hotkey in self._hotkeys:
            if key == hotkey.trigger and hotkey.satisfied_by(self._down):
                return hotkey.name
        return None

    def reset(self) -> None:
        self._down.clear()
