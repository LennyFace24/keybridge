"""把各模块装起来：钩子 -> 键区引擎 -> 虚拟手柄，外加热键、设备拔出保护和消息循环。

消息循环所在的线程独占引擎和手柄；别的线程（比如网页界面）通过 post() 投递命令、
通过 snapshot() 读取状态，两边都不直接碰对方的内部结构。
"""
from __future__ import annotations

import time
from collections import deque

from . import __version__
from . import config as config_mod
from .device_watch import GIDC_ARRIVAL, GIDC_REMOVAL, RawInputWatcher, list_keyboards
from .hook import KeyboardHook
from .keymap import key_name
from .msgwindow import MessageWindow
from .pads import PadBank, PadError
from .zones import Engine, HotkeyTracker, PadState

HOTKEY_TOGGLE = "toggle"
HOTKEY_QUIT = "quit"
RECENT_SECONDS = 1.5  # 按键松开后还在界面上高亮多久，免得轻按一下刷新间隔里看不到

# ---- 事件出口：日志监听者和状态变化监听者（网页界面靠它们做推送，不需要轮询）----

_listeners: list = []
_change_listeners: list = []


def log(message: str) -> None:
    print(message, flush=True)
    for listener in tuple(_listeners):
        try:
            listener(message)
        except Exception:
            pass  # 监听者出错不能影响桥接本身


def add_log_listener(listener) -> None:
    _listeners.append(listener)


def remove_log_listener(listener) -> None:
    if listener in _listeners:
        _listeners.remove(listener)


def add_change_listener(listener) -> None:
    """状态（手柄、接管开关、设置、设备）一变就调用 listener()，没有参数。"""
    _change_listeners.append(listener)


def remove_change_listener(listener) -> None:
    if listener in _change_listeners:
        _change_listeners.remove(listener)


def notify_changed() -> None:
    """状态变了，通知所有变化监听者。桥接内部会调用；自己嵌入选配时改完状态也可以调用。"""
    for listener in tuple(_change_listeners):
        try:
            listener()
        except Exception:
            pass


class App:
    def __init__(self, config: dict, num_players: int | None = None, verbose: bool = False,
                 pad_create=None, on_start=None, include_injected: bool = False, takeover: bool = True):
        """include_injected=True 让钩子也处理软件注入的按键，只给自动化测试用；
        takeover=False 表示启动时不接管（测试用，免得跑测试时把键盘锁住）。"""
        self._config = config
        self._num_players = config["active_players"] if num_players is None else num_players
        self._verbose = verbose
        self._pad_create = pad_create
        self._on_start = on_start
        self._include_injected = include_injected
        self._takeover = takeover
        self._queue: deque[tuple[str, object]] = deque()
        self._recent: dict[int, float] = {}  # 键ID -> 最近一次按下的时刻
        self._window = None
        self._engine = Engine([])

    @property
    def takeover(self) -> bool:
        return self._takeover

    def post(self, command: str, payload=None) -> bool:
        """从任意线程投递控制命令，由消息循环执行。桥接没在运行时返回 False。

        命令：("takeover", 是否接管) ("settings", {"verbose": bool})
              ("config", (配置, 玩家数)) ("quit", None)
        """
        window = self._window
        if window is None or window.hwnd is None:
            return False
        self._queue.append((command, payload))
        window.wake()
        return True

    def request_quit(self) -> bool:
        """请求退出，可以从别的线程调用。先停止屏蔽，再通知消息循环。"""
        self._takeover = False
        return self.post("quit")

    def snapshot(self) -> dict:
        """当前状态，供界面读取。玩家列表取自引擎本身，保证和引擎是同一份。

        recent_targets 是刚按过的功能；recent_until 是这些高亮该消失的时刻（time.monotonic 的读数），
        没有高亮时为 None。推送方等到这个时刻再推一次，就能让高亮按时褪掉。
        """
        engine = self._engine
        now = time.monotonic()
        recent_keys = {key for key, seen in self._recent.items() if now - seen < RECENT_SECONDS}
        recent_until = max((self._recent[key] for key in recent_keys), default=None)
        if recent_until is not None:
            recent_until += RECENT_SECONDS
        result = []
        for index, player in enumerate(engine.players):
            held = engine.pressed_keys(index)
            result.append({
                "name": player["name"],
                "state": engine.state(index),
                "held": [key_name(key) for key in sorted(held)],
                "recent_targets": {
                    target for target in (engine.target_of(index, key) for key in recent_keys - held) if target
                },
            })
        return {
            "takeover": self._takeover,
            "verbose": self._verbose,
            "players": result,
            "recent_until": recent_until,
            "hotkeys": {name: hotkey.label for name, hotkey in self._config["hotkeys"].items()},
        }

    def run(self) -> int:
        """启动桥接并阻塞到退出。钩子和消息循环都属于调用本方法的线程。"""
        players = self._config["players"][: self._num_players]
        try:
            pads = PadBank(len(players), create=self._pad_create)
        except PadError as e:
            log(str(e))
            return 1

        engine = Engine(players)
        engine.on_pad_change = self._on_pad_change
        hotkeys = HotkeyTracker(self._config["hotkeys"])
        window = MessageWindow()
        watcher = RawInputWatcher(window.hwnd, on_change=self._on_device_change)
        hook = KeyboardHook(on_key=self._on_key, blocking=lambda: self._takeover,
                            include_injected=self._include_injected)
        self._pads = pads
        self._engine = engine
        self._hotkeys = hotkeys
        self._window = window
        self._watcher = watcher
        window.on_message = self._on_message

        self._print_banner(players)
        try:
            watcher.register()
            hook.install()
            if self._on_start is not None:
                self._on_start(self)
            window.run()
        except KeyboardInterrupt:
            pass
        finally:
            self._takeover = False
            hook.uninstall()
            pads.close()
            window.destroy()
        log("桥接已停止，键盘恢复正常。")
        return 0

    # ---- 钩子回调 ----

    def _on_key(self, key: int, down: bool) -> None:
        """热键在这里直接生效，不经过消息循环：即使循环出了问题，Ctrl+Alt+F12 也能恢复键盘。"""
        fired = self._hotkeys.feed(key, down)
        if fired == HOTKEY_TOGGLE:
            self._takeover = not self._takeover
            self._queue.append(("sync", None))
        elif fired == HOTKEY_QUIT:
            self._takeover = False
            self._queue.append(("quit", None))
        if self._takeover:
            self._queue.append(("key", (key, down)))
        self._window.wake()

    # ---- 消息循环 ----

    def _on_message(self, message: int, w_param: int, l_param: int) -> None:
        if message != MessageWindow.WM_WAKE:
            self._watcher.handle(message, w_param, l_param)
            notify_changed()
            return
        while self._queue:
            kind, payload = self._queue.popleft()
            if kind == "key":
                key, down = payload
                if self._verbose:
                    log(f"  {key_name(key)} {'按下' if down else '抬起'}")
                if down:
                    self._recent[key] = time.monotonic()
                self._engine.feed(key, down)
            elif kind in ("sync", "takeover"):
                if kind == "takeover":
                    self._takeover = bool(payload)
                self._engine.release_all()
                self._recent.clear()
                self._log_takeover()
            elif kind == "settings":
                self._verbose = bool(payload.get("verbose"))
                log("详细日志已" + ("开启" if self._verbose else "关闭"))
            elif kind == "config":
                self._apply_config(*payload)
            elif kind == "quit":
                self._queue.clear()
                log("收到退出请求。")
                self._window.close()
                notify_changed()
                return
        notify_changed()

    def _log_takeover(self) -> None:
        if self._takeover:
            log("接管已开启：所有键盘按键被屏蔽，只有热键有效。")
        else:
            log("接管已暂停：键盘恢复正常打字。")

    def _apply_config(self, config: dict, num_players: int) -> None:
        players = config["players"][:num_players]
        # 先让旧引擎把复位信号发给还存在的手柄，再增减手柄，否则减少玩家时会发给已删掉的手柄
        self._engine.release_all()
        try:
            self._pads.resize(len(players))
        except PadError as e:
            log(str(e))
            return
        self._config = config
        self._engine = Engine(players)
        self._engine.on_pad_change = self._on_pad_change
        self._hotkeys = HotkeyTracker(config["hotkeys"])
        self._recent.clear()
        log(f"设置已生效：玩家 {len(players)} 个。正在运行的游戏可能需要重进才会认出手柄。")
        if self._verbose:
            log(config_mod.describe(config))

    def _on_pad_change(self, index: int, state: PadState) -> None:
        self._pads.apply(index, state)
        if self._verbose:
            buttons = ",".join(sorted(state.buttons)) or "无"
            log(f"  [P{index + 1}] 左摇杆=({state.lx:+.2f},{state.ly:+.2f}) 按钮={buttons}")

    def _on_device_change(self, event: int, _handle) -> None:
        if event == GIDC_REMOVAL:
            log("检测到设备拔出，已松开全部虚拟按键。")
            self._engine.release_all()
            self._recent.clear()
        elif event == GIDC_ARRIVAL:
            log(f"检测到设备接入，当前键盘 {len(list_keyboards())} 个。")

    def _print_banner(self, players: list[dict]) -> None:
        log(f"KeyBridge {__version__}  玩家 {len(players)} 个  已连接键盘 {len(list_keyboards())} 个")
        log(config_mod.describe({"players": players, "hotkeys": self._config["hotkeys"]}))
        self._log_takeover()
