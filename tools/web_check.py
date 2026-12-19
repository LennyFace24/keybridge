"""网页界面自检：真的起一个网页服务，逐项检查页面、操作和实时推送，最后退出。

  py tools/web_check.py

键位写到临时文件里，不会动 config/user.json。
连上实时画面后立即暂停接管，所以你的键盘只会被挡住不到一秒（中途恢复一次再暂停，又是不到一秒）。
如果装了 Edge，还会把页面截图保存下来，方便不开浏览器也能看渲染效果。
"""
from __future__ import annotations

import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from urllib.parse import urlencode

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
sys.path.insert(0, os.path.join(ROOT, "tools"))

from keybridge import config as cfg  # noqa: E402
from keybridge import pages  # noqa: E402
from keybridge.zones import PadState  # noqa: E402
from xinput_probe import read_states  # noqa: E402

PORT = 8799
BASE = f"http://127.0.0.1:{PORT}"
EDGE_CANDIDATES = (
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
)
RUNNING = '#pill::after{content:"接管中：键盘已变成手柄"}'
PAUSED = '#pill::after{content:"已暂停：键盘恢复正常打字"}'
CLOSING = "</div></div></body></html>"  # 实时画面的文档不结束，存成静态文件时要补上结尾


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        return None


def fetch(opener, method, path, data=None):
    request = urllib.request.Request(BASE + path, data=data, method=method)
    try:
        with opener.open(request, timeout=10) as response:
            return response.status, response.read().decode("utf-8"), dict(response.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8"), dict(e.headers)


class LiveReader:
    """用原始套接字读 /live 长连接，收到的每个字节都留在 raw 里。"""

    def __init__(self, port: int):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        self.sock.sendall(f"GET /live HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n".encode())
        self.raw = self.buffer = b""
        while b"\r\n\r\n" not in self.raw:
            self._recv(10)
        _headers, _, rest = self.raw.partition(b"\r\n\r\n")
        self.buffer = self.raw = rest

    def _recv(self, timeout: float) -> bytes:
        self.sock.settimeout(timeout)
        data = self.sock.recv(65536)
        if not data:
            raise ConnectionError("长连接被关闭")
        self.buffer += data
        self.raw += data
        return data

    def read_until(self, marker: bytes, timeout: float = 5.0) -> bytes:
        deadline = time.monotonic() + timeout
        while marker not in self.buffer:
            remaining = deadline - time.monotonic()
            try:
                if remaining <= 0:
                    raise TimeoutError
                self._recv(remaining)
            except TimeoutError:
                raise TimeoutError(f"没有等到 {marker!r}，已收到 {self.buffer[-200:]!r}") from None
        end = self.buffer.index(marker) + len(marker)
        chunk, self.buffer = self.buffer[:end], self.buffer[end:]
        return chunk

    def expect_quiet(self, seconds: float) -> None:
        """这段时间里不应该收到任何数据。"""
        try:
            data = self._recv(seconds)
        except TimeoutError:
            return
        raise AssertionError(f"空闲时收到了数据，说明在轮询：{data[:200]!r}")

    def close(self) -> None:
        self.sock.close()


def connected() -> set[int]:
    return {index for index, state in enumerate(read_states()) if state is not None}


def find_edge() -> str:
    for path in EDGE_CANDIDATES:
        if os.path.exists(path):
            return path
    return ""


def screenshot(edge: str, url: str, png: str, profile: str, height: int = 1400) -> bool:
    """用无头 Edge 截一张图。不能加 --virtual-time-budget：实时画面一直不结束，虚拟时钟永远走不完。"""
    args = [
        edge, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
        f"--user-data-dir={profile}", f"--window-size=1180,{height}", "--timeout=8000",
        f"--screenshot={png}", url,
    ]
    try:
        # 输出不能接管成管道：Edge 的子进程会一直握着管道，导致这里等不到结束
        result = subprocess.run(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=40)
        return result.returncode == 0 and os.path.exists(png)
    except subprocess.TimeoutExpired:
        return False


def playing_sample(token: str) -> str:
    """一份「有人正在玩」的静态样张：骨架 + 开头的画面 + 之后推送的一段规则和一批日志。"""
    hotkeys = {"toggle": "Ctrl+Alt+F12", "quit": "Ctrl+Alt+F11"}

    def view(changes: dict) -> dict:
        players = [{"name": f"P{i + 1}", "state": PadState(), "held": [], "recent_targets": set()} for i in range(3)]
        for index, (state, held, recent) in changes.items():
            players[index].update(state=state, held=held, recent_targets=recent)
        return {"alive": True, "keyboard_count": 3,
                "snapshot": {"takeover": True, "verbose": False, "players": players, "recent_until": None,
                             "hotkeys": hotkeys}}

    before = view({})
    after = view({
        0: (PadState(buttons=frozenset({"A", "LB"}), lx=0.7071, ly=0.7071, lt=1.0),
            ["W", "D", "Space", "F", "Z"], {"Y"}),
        1: (PadState(buttons=frozenset({"B"}), ly=-1.0, ry=0.7071), ["K", "N", "Right"], {"START"}),
    })
    pushed = pages.changed_rules(pages.rules_for(before), pages.rules_for(after))
    logs = "".join(
        pages.log_line(f"21:00:{n:02d}", f"第 {n} 行：按键按下、抬起之类的日志，日志框只显示最后几行")
        for n in range(1, 13)
    )
    return pages.live_open(token) + pages.style_block(pages.rules_for(before)) + pages.style_block(pushed) + logs + CLOSING


def main() -> int:
    try:
        sys.stdout.reconfigure(errors="replace")
    except (AttributeError, ValueError):
        pass

    tmp = tempfile.mkdtemp(prefix="keybridge-web-")
    config_path = os.path.join(tmp, "user.json")
    before = connected()
    failures = []

    process = subprocess.Popen(
        [sys.executable, os.path.join(ROOT, "web.py"), "--no-browser", "--no-elevate",
         "--port", str(PORT), "--config", config_path],
        cwd=ROOT,
    )

    # 硬看门狗：服务卡住时桥接会一直接管键盘，到点先结束服务再退出
    def watchdog() -> None:
        time.sleep(120)
        print("看门狗：自检超时，强制结束", flush=True)
        process.kill()
        os._exit(3)

    threading.Thread(target=watchdog, daemon=True).start()

    def check(label: str, ok: bool, detail: str = "") -> None:
        print(("通过  " if ok else "失败  ") + label + (f"  ({detail})" if detail else ""), flush=True)
        if not ok:
            failures.append(label)

    opener = urllib.request.build_opener(NoRedirect)
    reader = None
    try:
        status, body, _headers = 0, "", {}
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            try:
                status, body, _headers = fetch(opener, "GET", "/")
                break
            except (urllib.error.URLError, ConnectionError, OSError):
                time.sleep(0.1)
        check("网页服务启动并可访问", status == 200, f"状态码 {status}")
        if status != 200:
            return 1

        token = re.search(r'name="token" value="([0-9a-f]+)"', body).group(1)

        def post(path, fields):
            return fetch(opener, "POST", path, data=urlencode(dict(fields, token=token)).encode("utf-8"))

        check("主页不含脚本，实时画面嵌在主页里", "<script" not in body and "http-equiv" not in body
              and '<iframe src="/live"' in body)
        reader = LiveReader(PORT)
        first = reader.read_until(pages.LIVE_READY.encode()).decode("utf-8")
        check("实时画面开头：骨架、4 个玩家、接管中、没有脚本",
              "<script" not in first and "http-equiv" not in first and RUNNING in first
              and all(f"#pad{i}{{display:block}}" in first for i in range(4))
              and all(f'id="{name}"' in first for name in ("pill", "kb", "tips", "toggle", "pad3", "dot0", "held3", "log")))
        check("启动时默认 4 个虚拟手柄", len(connected() - before) == 4, f"槽位 {sorted(connected())}")

        started = time.monotonic()
        post("/takeover", {"state": "off", "back": "/"})  # 立刻暂停接管，别挡住键盘
        pushed = reader.read_until(b"</style>").decode("utf-8")
        latency = (time.monotonic() - started) * 1000
        check("暂停接管后立刻推送新状态", PAUSED in pushed and '#toggle::after{content:"开启接管"}' in pushed,
              f"{latency:.0f} 毫秒")
        check("没变的规则不重发", "#p0-A" not in pushed)
        check("暂停时产生的日志被推送过来", "接管已暂停" in reader.read_until("接管已暂停".encode()).decode("utf-8"))
        try:
            reader.expect_quiet(1.5)
            check("没有变化时一个字节都不发", True, "空闲 1.5 秒")
        except AssertionError as e:
            check("没有变化时一个字节都不发", False, str(e)[:120])

        status, _, headers = post("/settings", {"players": "2", "verbose": "1", "back": "/"})
        pushed = reader.read_until(b"#pad3{display:none}").decode("utf-8")
        check("玩家数改成 2：推送变化，手柄数跟着变", headers.get("Location", "").startswith("/?ok=")
              and "#pad2{display:none}" in pushed and len(connected() - before) == 2, f"槽位 {sorted(connected())}")

        post("/takeover", {"state": "on", "back": "/"})
        resumed = reader.read_until('#toggle::after{content:"暂停接管"}'.encode()).decode("utf-8")
        post("/takeover", {"state": "off", "back": "/"})
        reader.read_until(PAUSED.encode())
        check("恢复接管时同样立刻推送", RUNNING in resumed)

        form = {"back": "/", "hotkey-toggle": "Ctrl+Alt+F12", "hotkey-quit": "Ctrl+Alt+F11"}
        players = cfg._read(cfg.DEFAULT_PATH)["players"]
        for index, entry in enumerate(players):
            for field, prefix in (("left_stick", "LS"), ("right_stick", "RS")):
                for direction, value in (entry.get(field) or {}).items():
                    form[f"p{index}-{prefix}_{direction.upper()}"] = value
            for button, value in (entry.get("buttons") or {}).items():
                form[f"p{index}-{button}"] = value
        form["p0-A"] = "B"
        status, _, headers = post("/bindings", form)
        home = fetch(opener, "GET", "/?ok=x#bindings")[1]
        check("保存键位后页面显示新键位", headers.get("Location", "").startswith("/?ok=")
              and 'name="p0-A" value="B"' in home)
        form["p1-A"] = "B"
        status, invalid, _ = post("/bindings", form)
        check("撞键时拒绝保存并说明原因", status == 200 and "只能属于一个功能" in invalid)
        status, _, headers = post("/reset-bindings", {"back": "/"})
        home = fetch(opener, "GET", "/")[1]
        check("恢复默认键位", headers.get("Location", "").startswith("/?ok=") and 'name="p0-A" value="Space"' in home)
        with open(config_path, encoding="utf-8") as f:
            check("键位写在指定的配置文件里", '"active_players": 2' in f.read())

        edge = find_edge()
        if edge:
            profile = os.path.join(tmp, "edge-profile")

            def write(name: str, text: str) -> str:
                path = os.path.join(tmp, name)
                with open(path, "w", encoding="utf-8") as f:
                    f.write(text)
                return path

            # 把长连接实际收到的内容存成两份静态文件：只收到开头时、收到推送之后
            head = reader.raw[:reader.raw.index(pages.LIVE_READY.encode()) + len(pages.LIVE_READY)]
            start_png = os.path.join(tmp, "live-start.png")
            after_png = os.path.join(tmp, "live-after.png")
            ok_start = screenshot(edge, "file:///" + write("live-start.html", head.decode("utf-8") + CLOSING).replace("\\", "/"),
                                  start_png, profile, height=460)
            ok_after = screenshot(edge, "file:///" + write("live-after.html", reader.raw.decode("utf-8") + CLOSING).replace("\\", "/"),
                                  after_png, profile, height=460)
            sample_png = os.path.join(tmp, "live-playing.png")
            ok_sample = screenshot(edge, "file:///" + write("live-playing.html", playing_sample(token)).replace("\\", "/"),
                                   sample_png, profile, height=460)
            check("Edge 截图：实时画面开头、推送之后、游玩样张", ok_start and ok_after and ok_sample)

            # 真实主页：先截一张 4 个玩家的，再在截图期间把玩家数改成 2，第二张图上应该只剩 2 个玩家
            post("/settings", {"players": "4", "verbose": "", "back": "/"})
            reader.read_until(b"#pad3{display:block}")
            first_png = os.path.join(tmp, "index-4-players.png")
            ok_first = screenshot(edge, BASE + "/", first_png, profile, height=1500)
            timer = threading.Timer(3.0, post, args=("/settings", {"players": "2", "back": "/"}))
            timer.start()
            second_png = os.path.join(tmp, "index-after-change.png")
            ok_second = screenshot(edge, BASE + "/", second_png, profile, height=1500)
            timer.join()
            check("Edge 截图：真实主页（4 个玩家）、截图途中改成 2 个玩家之后再截一张", ok_first and ok_second)
            print(f"截图: {start_png}\n      {after_png}\n      {sample_png}\n      {first_png}\n      {second_png}")
        else:
            print("没有找到 Edge，跳过截图")

        reader.close()
        reader = None
        status, body, _ = post("/quit", {})
        process.wait(timeout=10)
        check("网页上退出后服务结束、手柄消失", status == 200 and process.poll() is not None and connected() == before)
    finally:
        if reader is not None:
            reader.close()
        if process.poll() is None:
            process.kill()
            process.wait(10)
        profile = os.path.join(tmp, "edge-profile")
        if os.path.isdir(profile):
            shutil.rmtree(profile, ignore_errors=True)  # 临时浏览器配置很大，用完就删，只留截图
        print(f"临时文件在 {tmp}")

    print("\n全部通过" if not failures else f"\n失败 {len(failures)} 项: {failures}")
    return 0 if not failures else 1


if __name__ == "__main__":
    sys.exit(main())
