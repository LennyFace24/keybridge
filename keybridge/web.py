"""本地网页界面：运行后在浏览器里打开 http://127.0.0.1:8765 。

只监听本机回环地址；所有会改状态的请求都要带本次运行的令牌，并校验 Host / Origin，
防止别的网页跨站调用（否则恶意网页可以替你开关键盘接管）。

实时状态走 /live 长连接：桥接每有变化就推一段样式规则，没有变化时什么都不发，不轮询。
"""
from __future__ import annotations

import argparse
import os
import secrets
import sys
import threading
import time
import webbrowser
from collections import deque
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qsl, quote, urlsplit

from . import __version__
from . import config as config_mod
from . import pages
from .app import App, add_change_listener, add_log_listener, log, remove_change_listener, remove_log_listener
from .device_watch import list_keyboards
from .elevate import is_admin, relaunch_as_admin

HOST = "127.0.0.1"
DEFAULT_PORT = 8765
PORT_ATTEMPTS = 20  # 端口被占时依次往后试
MAX_LOG_LINES = 200
LIVE_BYTE_CAP = 2_000_000  # 长连接积累到这个大小就让页面重连一次，清掉浏览器里的旧规则和日志
ERROR_WORDS = ("失败", "错误", "出错")
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LAUNCHER = os.path.join(ROOT, "web.py")
WINDOWLESS_LAUNCHER = os.path.join(ROOT, "KeyBridge.pyw")  # 双击启动用，没有命令行窗口


class BridgeManager:
    """管理桥接线程：启动、停止、查询是否存活。"""

    def __init__(self, config: dict, active_players: int, verbose: bool = False):
        self.config = config
        self.active_players = active_players
        self.verbose = verbose
        self.app: App | None = None
        self.thread: threading.Thread | None = None
        self._started = threading.Event()

    @property
    def alive(self) -> bool:
        return self.thread is not None and self.thread.is_alive()

    @property
    def takeover(self) -> bool:
        return self.app is not None and self.app.takeover

    def start(self, timeout: float = 15.0) -> bool:
        if self.alive:
            return True
        self._started.clear()
        self.app = App(self.config, num_players=self.active_players, verbose=self.verbose,
                       on_start=lambda _app: self._started.set())
        self.thread = threading.Thread(target=self._run, name="bridge", daemon=True)
        self.thread.start()
        self._started.wait(timeout)
        return self.alive

    def stop(self, timeout: float = 3.0) -> None:
        if self.alive and self.app is not None:
            self.app.request_quit()
            self.thread.join(timeout)

    def _run(self) -> None:
        try:
            self.app.run()
        except Exception as e:  # 记进日志，网页上能看到原因
            log(f"桥接出错停止：{e!r}")


class KeyBridgeServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address, manager: BridgeManager, config_path=None, live_byte_cap: int = LIVE_BYTE_CAP):
        super().__init__(address, Handler)
        self.manager = manager
        self.config_path = config_path  # None 表示用 config/user.json
        self.token = secrets.token_hex(16)
        self.live_byte_cap = live_byte_cap
        self._log_seq = 0
        self.log_lines: deque[tuple[int, str, str]] = deque(maxlen=MAX_LOG_LINES)  # (序号, 时间, 内容)
        self.live_cond = threading.Condition()  # 有新日志或状态变化时叫醒所有长连接
        self.live_gen = 0  # 每变化一次加一；长连接记住自己画到第几代，画完到开始等待之间来的变化也不会漏
        add_log_listener(self._on_log)
        add_change_listener(self._notify_live)

    @property
    def origin(self) -> str:
        return f"http://{HOST}:{self.server_address[1]}"

    def close(self) -> None:
        remove_log_listener(self._on_log)
        remove_change_listener(self._notify_live)
        self.server_close()

    def _on_log(self, message: str) -> None:
        with self.live_cond:
            self._log_seq += 1
            self.log_lines.append((self._log_seq, time.strftime("%H:%M:%S"), message))
            self.live_gen += 1
            self.live_cond.notify_all()

    def log_after(self, last_seq: int) -> list[tuple[int, str, str]]:
        """序号大于 last_seq 的日志，按先后顺序。长连接靠序号接着上次的发，不重不漏。"""
        return [entry for entry in self.log_lines if entry[0] > last_seq]

    def _notify_live(self) -> None:
        with self.live_cond:
            self.live_gen += 1
            self.live_cond.notify_all()

    def live_view(self) -> dict:
        """实时状态的完整数据；桥接没在运行时只有 alive、error、keyboard_count。"""
        manager = self.manager
        if not manager.alive:
            return {"alive": False, "error": self.last_error(), "keyboard_count": len(list_keyboards())}
        return {
            "alive": True,
            "snapshot": manager.app.snapshot(),  # alive 为真时 app 一定已经建好
            "keyboard_count": len(list_keyboards()),
        }

    def last_error(self) -> str:
        for _seq, _stamp, text in reversed(self.log_lines):
            if any(word in text for word in ERROR_WORDS):
                return text
        return ""


class Handler(BaseHTTPRequestHandler):
    server: KeyBridgeServer
    server_version = f"KeyBridge/{__version__}"

    # ---- 路由 ----

    def do_GET(self) -> None:
        parts = urlsplit(self.path)
        if not self._trusted():
            return self._deny()
        server = self.server
        path = parts.path
        if path == "/":
            query = dict(parse_qsl(parts.query, keep_blank_values=True))
            body = self._index(ok=query.get("ok", ""), error=query.get("err", ""))
        elif path == "/live":
            return self._live()
        elif path == "/favicon.ico":
            self.send_response(204)
            self.end_headers()
            return
        else:
            return self._send("没有这个页面", status=404)
        self._send(body)

    def do_POST(self) -> None:
        path = urlsplit(self.path).path
        form = self._form()  # 先把请求体读完再拒绝，否则对方还在发送时连接被中止会报错
        if not self._trusted():
            return self._deny()
        server = self.server
        if not secrets.compare_digest(form.get("token", ""), server.token):
            return self._deny()
        back = form.get("back") or "/"
        if back not in ("/", "/live"):
            back = "/"
        manager = server.manager

        if path == "/takeover":
            state = form.get("state", "toggle")
            if manager.app is not None:
                if state == "on":
                    manager.app.post("takeover", True)
                elif state == "off":
                    manager.app.post("takeover", False)
                else:
                    manager.app.post("takeover", not manager.takeover)
            return self._redirect(back)

        if path == "/settings":
            try:
                count = int(form.get("players", ""))
                if not 1 <= count <= config_mod.MAX_PLAYERS:
                    raise ValueError
            except ValueError:
                return self._redirect("/?err=" + quote("玩家数必须是 1 到 4"))
            manager.verbose = form.get("verbose") == "1"
            if manager.alive:
                manager.app.post("settings", {"verbose": manager.verbose})
                if count != manager.active_players:
                    manager.app.post("config", (manager.config, count))
            manager.active_players = count
            config_mod.save_user({"active_players": count}, server.config_path)
            return self._redirect("/?ok=" + quote("设置已生效"))

        if path == "/bindings":
            raw = pages.form_to_config(form)
            try:
                config = config_mod.validate(raw)
            except config_mod.ConfigError as e:
                return self._send(self._index(raw=raw, error=str(e), submitted=raw))
            config_mod.save_user({"players": raw["players"], "hotkeys": raw["hotkeys"]}, server.config_path)
            manager.config = config
            if manager.alive:
                manager.app.post("config", (config, manager.active_players))
            return self._redirect("/?ok=" + quote("键位已保存并生效") + "#bindings")

        if path == "/reset-bindings":
            config_mod.save_user({}, server.config_path, drop=("players", "hotkeys"))
            manager.config = config_mod.load(server.config_path)
            if manager.alive:
                manager.app.post("config", (manager.config, manager.active_players))
            return self._redirect("/?ok=" + quote("已恢复默认键位") + "#bindings")

        if path == "/start":
            manager.start()
            return self._redirect(back)

        if path == "/quit":
            manager.stop()
            self._send(pages.exited())
            threading.Thread(target=self.server.shutdown, daemon=True).start()
            return

        self._send("没有这个操作", status=404)

    # ---- 实时状态长连接 ----

    def _live(self) -> None:
        """先把骨架和初始画面发出去，之后每次被事件叫醒就比较一遍，只推有变化的规则和新日志。"""
        server = self.server
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Frame-Options", "SAMEORIGIN")
        self.send_header("Referrer-Policy", "same-origin")
        self.end_headers()

        def log_html(last_seq: int, limit: int | None = None) -> tuple[str, int]:
            """返回 (序号大于 last_seq 的日志的 HTML, 新的最后序号)。"""
            entries = server.log_after(last_seq)
            if limit is not None and len(entries) > limit:
                entries = entries[-limit:]
            if entries:
                last_seq = entries[-1][0]
            return "".join(pages.log_line(stamp, text) for _seq, stamp, text in entries), last_seq

        last_seq = 0
        size = 0
        try:
            size += self._write(pages.live_open(server.token))
            seen_gen = server.live_gen  # 先记下代数再取画面：这之后来的任何变化都会让下面的等待立刻返回
            view = server.live_view()
            sent = pages.rules_for(view)
            size += self._write(pages.style_block(sent))
            history, last_seq = log_html(last_seq, pages.LIVE_LOG_HISTORY)
            size += self._write(history + pages.LIVE_READY)
            while size < server.live_byte_cap:
                with server.live_cond:
                    # 没有事件就一直等；唯一会自己醒来的时刻是「刚按过」该褪色的那一秒
                    server.live_cond.wait_for(lambda: server.live_gen != seen_gen, pages.recent_timeout(view))
                    seen_gen = server.live_gen
                view = server.live_view()
                try:
                    changed = pages.changed_rules(sent, pages.rules_for(view))
                    logs, last_seq = log_html(last_seq)
                except Exception:  # 这一帧画不出来：让页面重连，别让画面悄悄停住
                    self._write(pages.live_reload())
                    return
                sent.update(changed)
                chunk = (pages.style_block(changed) if changed else "") + logs
                if chunk:
                    size += self._write(chunk)
            self._write(pages.live_reload())  # 积累太多：让页面重连，清掉旧规则和日志
        except OSError:
            return  # 浏览器关掉了页面或断开了连接

    # ---- 渲染与请求辅助 ----

    def _index(self, raw: dict | None = None, ok: str = "", error: str = "", submitted: dict | None = None) -> str:
        server = self.server
        manager = server.manager
        return pages.index(
            token=server.token,
            raw=raw if raw is not None else config_mod.load_raw(server.config_path),
            active_players=manager.active_players,
            verbose=manager.verbose,
            ok=ok,
            error=error,
            submitted=submitted,
        )

    def _trusted(self) -> bool:
        """只接受发给自己这个地址的请求，挡住 DNS 重绑定和跨站调用。"""
        port = self.server.server_address[1]
        if self.headers.get("Host", "") not in (f"{HOST}:{port}", f"localhost:{port}"):
            return False
        origin = self.headers.get("Origin")
        if origin and origin not in (f"http://{HOST}:{port}", f"http://localhost:{port}"):
            return False
        return True

    def _form(self) -> dict[str, str]:
        try:
            length = int(self.headers.get("Content-Length") or 0)
        except ValueError:
            return {}
        data = self.rfile.read(min(max(length, 0), 65536)).decode("utf-8", errors="replace")
        return dict(parse_qsl(data, keep_blank_values=True, errors="replace"))

    def _send(self, body: str, status: int = 200) -> None:
        payload = body.encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Frame-Options", "SAMEORIGIN")
        self.send_header("Referrer-Policy", "same-origin")
        self.end_headers()
        self.wfile.write(payload)

    def _write(self, text: str) -> int:
        data = text.encode("utf-8")
        self.wfile.write(data)
        return len(data)

    def _redirect(self, location: str, status: int = 303) -> None:
        self.send_response(status)
        self.send_header("Location", location)
        self.send_header("Content-Length", "0")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()

    def _deny(self) -> None:
        self._send("拒绝访问：请从 KeyBridge 自己的页面操作", status=403)

    def log_message(self, *_args) -> None:
        pass  # 不把每个请求都刷到控制台


def create_server(port: int = DEFAULT_PORT, config_path=None) -> KeyBridgeServer:
    """按顺序尝试端口，建好服务（桥接由调用方启动）。"""
    config = config_mod.load(config_path)
    last_error: OSError | None = None
    for candidate in range(port, port + PORT_ATTEMPTS):
        try:
            return KeyBridgeServer((HOST, candidate), BridgeManager(config, config["active_players"]), config_path)
        except OSError as e:
            last_error = e
    raise OSError(f"{HOST} 上从 {port} 起的 {PORT_ATTEMPTS} 个端口都被占用了") from last_error


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="web.py",
        description="KeyBridge 网页界面：启动后在浏览器里打开显示的地址。",
    )
    parser.add_argument("--port", type=int, default=DEFAULT_PORT, help=f"起始端口，默认 {DEFAULT_PORT}（被占用时自动往后找）")
    parser.add_argument("--config", help="自定义键位配置文件（JSON）")
    parser.add_argument("--no-browser", action="store_true", help="不自动打开浏览器")
    parser.add_argument("--no-elevate", action="store_true", help="不请求管理员权限")
    parser.add_argument("--hold", action="store_true", help=argparse.SUPPRESS)  # 提权后的新窗口用它避免一闪而过
    args = parser.parse_args(argv)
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
        config_mod.load(args.config)
    except config_mod.ConfigError as e:
        print(f"配置错误: {e}", file=sys.stderr)
        return 2

    if not args.no_elevate and not is_admin():
        # 用 pythonw 启动的没有命令行窗口（sys.stdout 为 None），提权后也要保持没有窗口
        windowless = sys.stdout is None
        forwarded = [sys.executable, WINDOWLESS_LAUNCHER if windowless else LAUNCHER, "--no-elevate"]
        if not windowless:
            forwarded.append("--hold")  # 有窗口时出错别一闪而过
        forwarded += ["--port", str(args.port)]
        if args.config:
            forwarded += ["--config", os.path.abspath(args.config)]
        if args.no_browser:
            forwarded.append("--no-browser")
        if relaunch_as_admin(forwarded, os.getcwd()):
            return 0
        print("提示: 未获得管理员权限，以普通权限继续；游戏若以管理员运行会收不到按键。")

    try:
        server = create_server(args.port, args.config)
    except OSError as e:
        print(f"启动失败: {e}", file=sys.stderr)
        return 1

    url = f"{server.origin}/"
    log(f"KeyBridge {__version__} 网页界面: {url}")
    if not server.manager.start():
        log("桥接没有启动成功，可以在网页里点「启动桥接」重试。")
    log("关闭这个窗口即可完全退出。")
    if not args.no_browser:
        webbrowser.open(url, new=2)

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.manager.stop()
        server.close()
    log("KeyBridge 已退出。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
