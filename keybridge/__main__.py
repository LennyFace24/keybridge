"""命令行入口。推荐用项目根目录的 run.py 启动：py run.py --players 2"""
from __future__ import annotations

import argparse
import os
import sys

from . import __version__
from .app import App
from .config import MAX_PLAYERS, ConfigError, describe, load
from .elevate import is_admin, relaunch_as_admin
from .pads import PadError

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LAUNCHER = os.path.join(ROOT, "run.py")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="keybridge",
        description="把多个键盘变成虚拟 Xbox 360 手柄的桥接工具（分区模式：每位玩家用自己键盘上的不同键区）。",
    )
    parser.add_argument("--players", type=int, choices=range(1, MAX_PLAYERS + 1),
                        help="启用的玩家数量（默认沿用上次在网页界面里设的值，初始为 4）")
    parser.add_argument("--config", help="自定义键位配置文件（JSON），在默认配置基础上覆盖")
    parser.add_argument("--list", action="store_true", help="打印键位预设后退出")
    parser.add_argument("--no-elevate", action="store_true", help="不请求管理员权限")
    parser.add_argument("--verbose", action="store_true", help="打印每个按键事件")
    parser.add_argument("--hold", action="store_true", help=argparse.SUPPRESS)  # 提权后的新窗口用它避免一闪而过
    parser.add_argument("--version", action="version", version=f"KeyBridge {__version__}")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        return _run(args)
    finally:
        if args.hold:
            try:
                input("\n按回车关闭窗口...")
            except EOFError:
                pass


def _run(args) -> int:
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(errors="replace")
        except (AttributeError, ValueError):
            pass

    try:
        config = load(args.config)
    except ConfigError as e:
        print(f"配置错误: {e}", file=sys.stderr)
        return 2

    if args.list:
        print(describe(config))
        return 0

    if not args.no_elevate and not is_admin():
        forwarded = [sys.executable, LAUNCHER, "--no-elevate", "--hold"]
        if args.players is not None and args.players != config["active_players"]:
            forwarded += ["--players", str(args.players)]
        if args.config:
            forwarded += ["--config", os.path.abspath(args.config)]
        if args.verbose:
            forwarded.append("--verbose")
        if relaunch_as_admin(forwarded, os.getcwd()):
            return 0
        print("提示: 未获得管理员权限，以普通权限继续；游戏若以管理员运行会收不到按键。")

    try:
        return App(config, num_players=args.players, verbose=args.verbose).run()
    except PadError as e:
        print(e, file=sys.stderr)
        return 1
    except OSError as e:
        print(f"启动失败: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
