"""配置加载、校验与保存。"""
from __future__ import annotations

import json
import os
from pathlib import Path

from . import keymap
from .zones import BUTTONS, STICKS, Hotkey

DEFAULT_PATH = Path(__file__).resolve().parent.parent / "config" / "default.json"
USER_PATH = DEFAULT_PATH.with_name("user.json")  # 网页界面保存的键位写在这里
MAX_PLAYERS = 4  # XInput 最多 4 个手柄


class ConfigError(ValueError):
    pass


def load_raw(path: str | os.PathLike | None = None) -> dict:
    """默认配置叠加用户配置（或指定文件）后的原始字典，键名还是字符串。"""
    raw = _read(DEFAULT_PATH)
    user_path = Path(path) if path is not None else USER_PATH
    if user_path.exists():
        raw.update(_read(user_path))
    return raw


def load(path: str | os.PathLike | None = None) -> dict:
    """读取并校验配置。

    返回 {"players": [{"name", "targets": {功能名: 键ID}}], "hotkeys": {名字: Hotkey}, "active_players": n}。
    """
    return validate(load_raw(path))


def validate(raw: dict) -> dict:
    players_raw = raw.get("players")
    if not isinstance(players_raw, list) or not 1 <= len(players_raw) <= MAX_PLAYERS:
        raise ConfigError(f"players 必须是 1 到 {MAX_PLAYERS} 个玩家的列表")

    players = []
    used: dict[int, str] = {}  # 键 ID -> 已被谁用在哪个功能上
    for index, entry in enumerate(players_raw):
        name = entry.get("name") or f"P{index + 1}"
        targets: dict[str, int] = {}
        for field, prefix in STICKS:
            block = entry.get(field) or {}
            if block and set(block) != {"up", "down", "left", "right"}:
                raise ConfigError(f"{name} 的 {field} 需要同时给出 up/down/left/right")
            for direction, key_name in block.items():
                targets[f"{prefix}_{direction.upper()}"] = _key(name, key_name)
        for button, key_name in (entry.get("buttons") or {}).items():
            button = button.upper()
            if button not in BUTTONS:
                raise ConfigError(f"{name}: 未知按钮 {button}")
            targets[button] = _key(name, key_name)
        for target, kid in targets.items():
            if kid in used:
                raise ConfigError(
                    f"{name} 的 {target} 与 {used[kid]} 都用了键 {keymap.key_name(kid)}，"
                    "分区模式下每个键只能属于一个功能"
                )
            used[kid] = f"{name} 的 {target}"
        players.append({"name": name, "targets": targets})

    hotkeys_raw = raw.get("hotkeys") or {}
    hotkeys = {name: _hotkey(name, seq) for name, seq in hotkeys_raw.items()}

    active = raw.get("active_players", MAX_PLAYERS)
    if isinstance(active, bool) or not isinstance(active, int) or not 1 <= active <= MAX_PLAYERS:
        raise ConfigError(f"active_players 必须是 1 到 {MAX_PLAYERS} 的整数")
    return {"players": players, "hotkeys": hotkeys, "active_players": active}


def save_user(data: dict, path: str | os.PathLike | None = None, drop=()) -> None:
    """把 data 的顶层字段合并写入用户配置文件，drop 里列的顶层字段会被删掉。"""
    user_path = Path(path) if path is not None else USER_PATH
    existing = _read(user_path) if user_path.exists() else {}
    for key in drop:
        existing.pop(key, None)
    existing.update(data)
    tmp = user_path.with_name(user_path.name + ".tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(existing, f, ensure_ascii=False, indent=2)
    os.replace(tmp, user_path)


def describe(config: dict) -> str:
    """把配置渲染成给人看的键位表。"""
    lines = []
    for player in config["players"]:
        targets = player["targets"]
        lines.append(f"{player['name']}:")
        for prefix, title in (("LS", "左摇杆"), ("RS", "右摇杆")):
            parts = []
            for direction, name in zip(("UP", "DOWN", "LEFT", "RIGHT"), ("上", "下", "左", "右")):
                kid = targets.get(f"{prefix}_{direction}")
                if kid is not None:
                    parts.append(f"{name}={keymap.key_name(kid)}")
            lines.append(f"  {title}  " + ("  ".join(parts) if parts else "未绑定"))
        rest = [f"{b}={keymap.key_name(k)}" for b, k in targets.items() if b not in _STICK_TARGETS]
        if rest:
            lines.append("  按钮  " + "  ".join(rest))
    for name, hotkey in config["hotkeys"].items():
        lines.append(f"热键 {name}: {hotkey.label}")
    return "\n".join(lines)


_STICK_TARGETS = frozenset(
    f"{prefix}_{d}" for prefix in ("LS", "RS") for d in ("UP", "DOWN", "LEFT", "RIGHT")
)


def _read(path: Path) -> dict:
    try:
        with open(path, encoding="utf-8") as f:
            raw = json.load(f)
    except FileNotFoundError:
        raise ConfigError(f"找不到配置文件: {path}") from None
    except json.JSONDecodeError as e:
        raise ConfigError(f"配置文件 {path} 不是合法的 JSON: {e}") from None
    if not isinstance(raw, dict):
        raise ConfigError(f"配置文件 {path} 的顶层必须是对象")
    return raw


def _key(player: str, name: str) -> int:
    if not isinstance(name, str):
        raise ConfigError(f"{player}: 键名必须是字符串，收到 {name!r}")
    try:
        return keymap.key_id(name)
    except KeyError:
        raise ConfigError(f"{player}: 不认识的键名 {name}") from None


def _hotkey(name: str, seq) -> Hotkey:
    if not isinstance(seq, list) or not seq:
        raise ConfigError(f"热键 {name} 必须是非空的键名列表")
    ids: list[frozenset[int]] = []
    for item in seq:
        if not isinstance(item, str):
            raise ConfigError(f"热键 {name}: 键名必须是字符串，收到 {item!r}")
        if item in keymap.MODIFIER_GROUPS:
            ids.append(frozenset(keymap.key_id(k) for k in keymap.MODIFIER_GROUPS[item]))
            continue
        try:
            ids.append(frozenset({keymap.key_id(item)}))
        except KeyError:
            raise ConfigError(f"热键 {name}: 不认识的键名 {item}") from None
    trigger = next(iter(ids[-1]))
    return Hotkey(name=name, label="+".join(seq), trigger=trigger, mods=tuple(ids[:-1]))
