"""虚拟手柄输出：把 PadState 翻译成 vgamepad 调用（背后是 ViGEmBus 驱动）。"""
from __future__ import annotations

from .zones import PadState

# 按钮名 -> vgamepad.XUSB_BUTTON 里的常量名
_BUTTON_CONSTANTS = {
    "A": "XUSB_GAMEPAD_A",
    "B": "XUSB_GAMEPAD_B",
    "X": "XUSB_GAMEPAD_X",
    "Y": "XUSB_GAMEPAD_Y",
    "LB": "XUSB_GAMEPAD_LEFT_SHOULDER",
    "RB": "XUSB_GAMEPAD_RIGHT_SHOULDER",
    "BACK": "XUSB_GAMEPAD_BACK",
    "START": "XUSB_GAMEPAD_START",
    "LS_CLICK": "XUSB_GAMEPAD_LEFT_THUMB",
    "RS_CLICK": "XUSB_GAMEPAD_RIGHT_THUMB",
    "GUIDE": "XUSB_GAMEPAD_GUIDE",
    "DPAD_UP": "XUSB_GAMEPAD_DPAD_UP",
    "DPAD_DOWN": "XUSB_GAMEPAD_DPAD_DOWN",
    "DPAD_LEFT": "XUSB_GAMEPAD_DPAD_LEFT",
    "DPAD_RIGHT": "XUSB_GAMEPAD_DPAD_RIGHT",
}


class PadError(RuntimeError):
    pass


def create_vgamepad():
    """创建一个虚拟 Xbox 360 手柄，返回 (手柄对象, {按钮名: 按钮常量})。"""
    import vgamepad as vg  # 延迟导入：没装驱动时不影响其它模块

    flags = {name: getattr(vg.XUSB_BUTTON, const) for name, const in _BUTTON_CONSTANTS.items()}
    return vg.VX360Gamepad(), flags


class VirtualPad:
    """只上报有变化的按钮，摇杆和扳机每次整体写入。"""

    def __init__(self, pad, flags: dict[str, int]):
        self._pad = pad
        self._flags = flags
        self._buttons: set[str] = set()

    def apply(self, state: PadState) -> None:
        pad = self._pad
        pad.left_joystick_float(state.lx, state.ly)
        pad.right_joystick_float(state.rx, state.ry)
        pad.left_trigger_float(state.lt)
        pad.right_trigger_float(state.rt)
        for name in self._buttons - state.buttons:
            pad.release_button(self._flags[name])
        for name in state.buttons - self._buttons:
            pad.press_button(self._flags[name])
        self._buttons = set(state.buttons)
        pad.update()

    def reset(self) -> None:
        self._pad.reset()  # vgamepad 的 reset 只清空本地报告，还要 update 才会上报
        self._pad.update()
        self._buttons.clear()


class PadBank:
    """按玩家序号管理的一组虚拟手柄。"""

    def __init__(self, count: int, create=None):
        self._create = create
        self._pads: list[VirtualPad] = []
        self.resize(count)

    def apply(self, index: int, state: PadState) -> None:
        self._pads[index].apply(state)

    def resize(self, count: int) -> None:
        """增减手柄数量。新增失败时保持原样。"""
        added = []
        try:
            while len(self._pads) + len(added) < count:
                pad, flags = (self._create or create_vgamepad)()
                added.append(VirtualPad(pad, flags))
        except Exception as e:
            for pad in added:
                pad.reset()
            raise PadError(f"创建虚拟手柄失败：请确认已安装 ViGEmBus 驱动（运行 py tools/setup_env.py --install）。原因: {e}") from e
        self._pads.extend(added)
        while len(self._pads) > count:
            self._pads.pop().reset()  # 丢掉引用后 vgamepad 会断开这个手柄

    def reset_all(self) -> None:
        for pad in self._pads:
            pad.reset()

    def close(self) -> None:
        for pad in self._pads:
            try:
                pad.reset()
            except Exception:
                pass
        self._pads.clear()
