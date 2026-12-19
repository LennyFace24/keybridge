import http.client
import json
import os
import re
import shutil
import socket
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from urllib.parse import urlencode

from keybridge import config as cfg
from keybridge import keymap
from keybridge import pages
from keybridge import web
from keybridge.app import log, notify_changed
from keybridge.web import KeyBridgeServer
from keybridge.zones import PadState
from support import default_raw


def editor_form(raw: dict) -> dict:
    """模拟键位编辑表单提交上来的字段。"""
    form = {}
    players = raw.get("players") or []
    for index in range(4):
        entry = players[index] if index < len(players) else {}
        for field, prefix in (("left_stick", "LS"), ("right_stick", "RS")):
            for direction in ("up", "down", "left", "right"):
                form[f"p{index}-{prefix}_{direction.upper()}"] = entry.get(field, {}).get(direction, "")
        for button, value in (entry.get("buttons") or {}).items():
            form[f"p{index}-{button}"] = value
    for name, seq in (raw.get("hotkeys") or {}).items():
        form[f"hotkey-{name}"] = "+".join(seq)
    return form


def make_snapshot(takeover=True, players=2, recent=None, recent_until=None) -> dict:
    return {
        "takeover": takeover,
        "verbose": False,
        "players": [
            {"name": f"P{i + 1}", "state": PadState(), "held": [], "recent_targets": set(recent or ()) if i == 0 else set()}
            for i in range(players)
        ],
        "recent_until": recent_until,
        "hotkeys": {"toggle": "Ctrl+Alt+F12", "quit": "Ctrl+Alt+F11"},
    }


class FakeApp:
    """和 App 的控制接口一致，但不碰键盘和手柄。"""

    def __init__(self):
        self.takeover = True
        self.commands = []
        self.snap = make_snapshot()

    def post(self, command, payload=None):
        self.commands.append((command, payload))
        if command == "takeover":
            self.takeover = payload
            notify_changed()
        return True

    def snapshot(self):
        snapshot = {**self.snap, "takeover": self.takeover}
        expired = snapshot["recent_until"] is not None and time.monotonic() >= snapshot["recent_until"]
        snapshot["players"] = [
            {**player, "recent_targets": set() if expired else player["recent_targets"]} for player in snapshot["players"]
        ]
        if expired:
            snapshot["recent_until"] = None
        return snapshot


class FakeManager:
    """和 web.BridgeManager 接口一致，但不真的启动桥接。"""

    def __init__(self, config, active_players):
        self.config = config
        self.active_players = active_players
        self.verbose = False
        self.app = FakeApp()
        self.alive = True

    @property
    def takeover(self):
        return self.app.takeover

    def start(self):
        self.alive = True
        return True

    def stop(self):
        self.alive = False


class LiveStream:
    """用原始套接字读 /live 长连接。"""

    def __init__(self, port, extra_headers=()):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        lines = [f"GET /live HTTP/1.0", f"Host: 127.0.0.1:{port}", *extra_headers]
        self.sock.sendall(("\r\n".join(lines) + "\r\n\r\n").encode())
        self.buffer = b""
        self.headers = self._read_until(b"\r\n\r\n").decode("iso-8859-1")

    def _recv(self, timeout: float) -> bytes:
        self.sock.settimeout(timeout)
        return self.sock.recv(65536)

    def _read_until(self, marker: bytes, timeout: float = 5.0) -> bytes:
        deadline = time.monotonic() + timeout
        while marker not in self.buffer:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise AssertionError(f"没有等到 {marker!r}，已收到 {self.buffer[-300:]!r}")
            try:
                data = self._recv(remaining)
            except TimeoutError:
                raise AssertionError(f"没有等到 {marker!r}，已收到 {self.buffer[-300:]!r}") from None
            if not data:
                raise AssertionError(f"连接在 {marker!r} 之前就被关闭了，已收到 {self.buffer[-300:]!r}")
            self.buffer += data
        end = self.buffer.index(marker) + len(marker)
        chunk, self.buffer = self.buffer[:end], self.buffer[end:]
        return chunk

    def read_until(self, marker: bytes, timeout: float = 5.0) -> bytes:
        return self._read_until(marker, timeout)

    def expect_quiet(self, seconds: float) -> None:
        """这段时间里不应该收到任何数据。"""
        try:
            data = self._recv(seconds)
        except TimeoutError:
            return
        raise AssertionError(f"空闲时收到了数据，说明在轮询：{data[:200]!r}")

    def read_to_end(self, timeout: float = 5.0) -> bytes:
        try:
            while True:
                data = self._recv(timeout)
                if not data:
                    break
                self.buffer += data
        except TimeoutError:
            raise AssertionError("连接没有按预期结束") from None
        chunk, self.buffer = self.buffer, b""
        return chunk

    def close(self) -> None:
        self.sock.close()


def running_view(**overrides) -> dict:
    players = [
        {"name": "P1", "state": PadState(buttons=frozenset({"A", "LB"}), lx=0.7071, ly=0.7071, lt=1.0),
         "held": ["W", "D", "Space", "F", "Z"], "recent_targets": {"Y"}},
        {"name": "P2", "state": PadState(ly=-1.0), "held": ["K"], "recent_targets": {"B", "START"}},
    ]
    snapshot = {"takeover": True, "verbose": False, "players": players, "recent_until": None,
                "hotkeys": {"toggle": "Ctrl+Alt+F12", "quit": "Ctrl+Alt+F11"}}
    snapshot.update(overrides)
    return {"alive": True, "snapshot": snapshot, "keyboard_count": 3}


class PagesTest(unittest.TestCase):
    def test_editor_round_trip_matches_default_preset(self):
        raw = default_raw()
        rebuilt = pages.form_to_config(editor_form(raw))
        expected = cfg.validate(raw)
        actual = cfg.validate(rebuilt)
        self.assertEqual([p["targets"] for p in actual["players"]], [p["targets"] for p in expected["players"]])
        self.assertEqual(actual["hotkeys"]["toggle"].label, "Ctrl+Alt+F12")

    def test_partially_filled_stick_is_an_error(self):
        form = editor_form(default_raw())
        form.update({"p0-RS_UP": "T", "p0-RS_LEFT": "F"})
        with self.assertRaisesRegex(cfg.ConfigError, "up/down/left/right"):
            cfg.validate(pages.form_to_config(form))

    def test_key_names_are_escaped(self):
        raw = default_raw()
        raw["players"][0]["buttons"]["A"] = "<script>alert(1)</script>"
        html = pages.index(token="t", raw=raw, active_players=4, verbose=False)
        self.assertIn("&lt;script&gt;alert(1)&lt;/script&gt;", html)
        self.assertNotIn("<script>", html)

    def test_index_has_settings_and_the_live_frame(self):
        html = pages.index(token="tok", raw=default_raw(), active_players=2, verbose=True)
        self.assertIn('<option value="2" selected>', html)
        self.assertIn('name="verbose" value="1" checked', html)
        self.assertIn('<iframe src="/live"', html)
        self.assertNotIn("http-equiv", html)  # 主页面不自动刷新
        self.assertNotIn("接管中", html)  # 状态在长连接里，主页面不存一份会过期的副本

    def test_live_open_is_a_scriptless_skeleton(self):
        html = pages.live_open("tok")
        self.assertNotIn("<script", html)
        self.assertNotIn("http-equiv", html)
        for element in ("pill", "kb", "tips", "toggle", "startform", "log", "p0-A", "p3-START", "dot0", "held3"):
            self.assertIn(f'id="{element}"', html)
        self.assertIn('action="/takeover"', html)
        self.assertIn('value="tok"', html)

    def test_rules_describe_a_running_bridge(self):
        rules = pages.rules_for(running_view())
        self.assertEqual(rules["#pill::after"], 'content:"接管中：键盘已变成手柄"')
        self.assertEqual(rules["#toggle::after"], 'content:"暂停接管"')
        self.assertEqual(rules["#kb::after"], 'content:"3"')
        self.assertIn("Ctrl+Alt+F12 暂停/恢复", rules["#tips::after"])
        self.assertEqual(rules["#p0-A"], pages.GLOW_ON)  # 按住：实心
        self.assertEqual(rules["#p0-LT"], pages.GLOW_ON)  # 扳机踩满也算按住
        self.assertEqual(rules["#p0-Y"], pages.GLOW_RECENT)  # 刚按过：浅色
        self.assertEqual(rules["#p0-B"], pages.GLOW_OFF)
        self.assertEqual(rules["#dot0"], "left:77%;top:23%")  # 摇杆在右上
        self.assertEqual(rules["#st0"], "border-color:#2563eb")
        self.assertEqual(rules["#st1"], "border-color:#2563eb")
        self.assertEqual(rules["#held0::after"], 'content:"W + D + Space + F + Z"')
        self.assertEqual(rules["#held1::after"], 'content:"K"')
        self.assertEqual(rules["#pn0::after"], 'content:"P1"')
        self.assertEqual(rules["#pad1"], "display:block")
        self.assertEqual(rules["#pad2"], "display:none")  # 没启用的玩家不显示
        self.assertEqual(rules["#startform"], "display:none")

    def test_rules_describe_a_paused_bridge(self):
        rules = pages.rules_for(running_view(takeover=False))
        self.assertEqual(rules["#pill::after"], 'content:"已暂停：键盘恢复正常打字"')
        self.assertEqual(rules["#toggle::after"], 'content:"开启接管"')
        self.assertEqual(rules["#toggle"], "background:#2563eb;border-color:#2563eb;color:#fff")

    def test_rules_describe_a_stopped_bridge(self):
        rules = pages.rules_for({"alive": False, "error": "创建虚拟手柄失败", "keyboard_count": 1})
        self.assertEqual(rules["#pill::after"], 'content:"桥接没有在运行"')
        self.assertEqual(rules["#tips::after"], 'content:"创建虚拟手柄失败"')
        self.assertEqual(rules["#startform"], "display:inline")
        self.assertEqual(rules["#toggleform"], "display:none")
        self.assertEqual(rules["#pad0"], "display:none")

    def test_css_strings_are_escaped(self):
        view = running_view()
        view["snapshot"]["players"][0]["name"] = 'a"b\\c\nd'
        rules = pages.rules_for(view)
        self.assertEqual(rules["#pn0::after"], 'content:"a\\"b\\\\c\\a d"')

    def test_only_changed_rules_are_pushed(self):
        before = pages.rules_for(running_view())
        after = pages.rules_for(running_view(takeover=False))
        self.assertEqual(set(pages.changed_rules(before, after)), {"#pill", "#pill::after", "#toggle", "#toggle::after"})
        self.assertEqual(pages.changed_rules(after, after), {})
        self.assertEqual(pages.style_block({"#a": "x:1", "#b::after": 'content:"中"'}), '<style>#a{x:1}#b::after{content:"中"}</style>')

    def test_recent_timeout_waits_for_the_highlight_to_fade(self):
        soon = time.monotonic() + 2.0
        remaining = pages.recent_timeout(running_view(recent_until=soon))
        self.assertTrue(1.5 < remaining <= 2.0)
        self.assertIsNone(pages.recent_timeout(running_view(recent_until=None)))
        self.assertEqual(pages.recent_timeout(running_view(recent_until=time.monotonic() - 1)), 0.05)

    def test_log_line_and_reload_markup(self):
        self.assertEqual(pages.log_line("10:00:00", "<b>一</b>"), '<div><span class="time">10:00:00</span>&lt;b&gt;一&lt;/b&gt;</div>')
        self.assertEqual(pages.live_reload(), '<meta http-equiv="refresh" content="0;url=/live">')


class WebServerBase(unittest.TestCase):
    """每个子类各起一个服务，互相不干扰。"""

    live_byte_cap = 2_000_000

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp()
        cls.user_path = os.path.join(cls.tmp, "user.json")
        cls.manager = FakeManager(cfg.validate(default_raw()), 4)
        cls.server = KeyBridgeServer(("127.0.0.1", 0), cls.manager, config_path=cls.user_path,
                                     live_byte_cap=cls.live_byte_cap)
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()
        cls.base = f"http://127.0.0.1:{cls.server.server_address[1]}"
        cls.opener = urllib.request.build_opener(NoRedirect)
        _status, body, _headers = cls.fetch("GET", "/")
        cls.token = re.search(r'name="token" value="([0-9a-f]+)"', body).group(1)

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.close()
        log("测试结束")  # 叫醒还挂着的长连接，让它们发现连接已断并退出
        shutil.rmtree(cls.tmp)

    @classmethod
    def fetch(cls, method, path, data=None, headers=None):
        """发请求但不跟随重定向，返回 (状态码, 正文, 响应头)。"""
        request = urllib.request.Request(cls.base + path, data=data, method=method, headers=headers or {})
        try:
            with cls.opener.open(request, timeout=10) as response:
                return response.status, response.read().decode("utf-8"), dict(response.headers)
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode("utf-8"), dict(e.headers)

    @classmethod
    def post(cls, path, fields, headers=None):
        fields = dict(fields, token=cls.token)
        return cls.fetch("POST", path, data=urlencode(fields).encode("utf-8"), headers=headers)

    def live(self, extra_headers=()) -> LiveStream:
        stream = LiveStream(self.server.server_address[1], extra_headers)
        self.addCleanup(stream.close)
        return stream

    def read_user(self) -> dict:
        with open(self.user_path, encoding="utf-8") as f:
            return json.load(f)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        return None  # 把 3xx 原样交给调用方


class WebServerTest(WebServerBase):
    def test_pages_render_without_scripts(self):
        status, body, headers = self.fetch("GET", "/")
        self.assertEqual(status, 200)
        self.assertIn("KeyBridge", body)
        self.assertNotIn("<script", body)
        self.assertEqual(headers["X-Frame-Options"], "SAMEORIGIN")
        self.assertEqual(self.fetch("GET", "/nope")[0], 404)

    def test_live_sends_the_first_frame_and_nothing_else_while_idle(self):
        stream = self.live()
        first = stream.read_until(pages.LIVE_READY.encode()).decode("utf-8")
        self.assertIn('id="pill"', first)
        self.assertIn("#pill::after{content:\"接管中：键盘已变成手柄\"}", first)
        self.assertNotIn("<script", first)
        self.assertNotIn("http-equiv", first)
        self.assertIn("X-Frame-Options: SAMEORIGIN", stream.headers)
        self.assertNotIn("Content-Length", stream.headers)  # 长连接不声明长度
        stream.expect_quiet(1.0)  # 没有事件就没有任何数据：不是轮询

    def test_change_is_pushed_immediately_with_only_what_changed(self):
        stream = self.live()
        stream.read_until(pages.LIVE_READY.encode())
        _status, _, _headers = self.post("/takeover", {"state": "off", "back": "/live"})
        pushed = stream.read_until(b"</style>").decode("utf-8")
        self.assertIn("#pill::after{content:\"已暂停：键盘恢复正常打字\"}", pushed)
        self.assertIn("#toggle::after{content:\"开启接管\"}", pushed)
        self.assertNotIn("#p0-A", pushed)  # 没变的规则不重发
        stream.expect_quiet(0.5)
        self.post("/takeover", {"state": "on", "back": "/live"})  # 顺手改回来，不影响后面的测试
        pushed = stream.read_until(b"</style>").decode("utf-8")
        self.assertIn("#pill::after{content:\"接管中：键盘已变成手柄\"}", pushed)

    def test_log_lines_are_pushed_once(self):
        stream = self.live()
        stream.read_until(pages.LIVE_READY.encode())
        log("自检日志行")
        pushed = stream.read_until(b"</div>").decode("utf-8")
        self.assertIn("自检日志行", pushed)
        self.assertIn('<span class="time">', pushed)
        stream.expect_quiet(0.5)

    def test_a_change_arriving_after_a_frame_is_drawn_is_not_lost(self):
        """事件恰好落在「一帧发完」和「开始等待」之间也必须推出去，这是最容易漏掉的时机。"""
        stream = self.live(extra_headers=("X-Test: race",))
        stream.read_until(pages.LIVE_READY.encode())
        original = web.Handler._write
        injected = []

        def racing_write(handler, text: str) -> int:
            size = original(handler, text)
            if handler.headers.get("X-Test") == "race" and "</style>" in text and not injected:
                injected.append(1)  # 只插一次，否则这条日志自己又会触发一次写入
                log("画完之后才来的日志")
            return size

        web.Handler._write = racing_write
        try:
            self.post("/takeover", {"state": "off", "back": "/live"})
            stream.read_until(b"</style>")
            pushed = stream.read_until("画完之后才来的日志".encode(), timeout=2.0).decode("utf-8")
            self.assertIn('<span class="time">', pushed)
            stream.expect_quiet(0.5)
        finally:
            web.Handler._write = original
        self.post("/takeover", {"state": "on", "back": "/"})  # 改回来，不影响后面的测试

    def test_highlight_fades_on_time_without_any_new_event(self):
        self.manager.app.snap = make_snapshot(recent={"A"}, recent_until=time.monotonic() + 0.4)
        try:
            stream = self.live()
            first = stream.read_until(pages.LIVE_READY.encode()).decode("utf-8")
            self.assertIn(f"#p0-A{{{pages.GLOW_RECENT}}}", first)
            started = time.monotonic()
            pushed = stream.read_until(b"</style>").decode("utf-8")
            self.assertEqual(pushed, f"<style>#p0-A{{{pages.GLOW_OFF}}}</style>")
            self.assertLess(time.monotonic() - started, 2.0)
        finally:
            self.manager.app.snap = make_snapshot()

    def test_foreign_host_header_is_rejected(self):
        connection = http.client.HTTPConnection("127.0.0.1", self.server.server_address[1], timeout=10)
        connection.putrequest("GET", "/", skip_host=True)
        connection.putheader("Host", "evil.example")
        connection.endheaders()
        self.assertEqual(connection.getresponse().status, 403)
        connection.close()

    def test_post_without_token_or_with_foreign_origin_is_rejected(self):
        before = len(self.manager.app.commands)
        self.assertEqual(self.fetch("POST", "/takeover", data=b"state=off")[0], 403)
        self.assertEqual(self.post("/takeover", {"state": "off"}, headers={"Origin": "http://evil.example"})[0], 403)
        self.assertEqual(len(self.manager.app.commands), before)

    def test_settings_are_saved_and_forwarded(self):
        status, _, headers = self.post("/settings", {"players": "3", "verbose": "1"})
        self.assertEqual(status, 303)
        self.assertEqual(self.manager.active_players, 3)
        self.assertIn(("settings", {"verbose": True}), self.manager.app.commands)
        self.assertIn(("config", (self.manager.config, 3)), self.manager.app.commands)
        self.assertEqual(self.read_user()["active_players"], 3)
        status, _, headers = self.post("/settings", {"players": "9", "verbose": ""})
        self.assertEqual(status, 303)
        self.assertTrue(headers["Location"].startswith("/?err="))

    def test_bindings_save_validate_and_reset(self):
        form = editor_form(default_raw())
        form["p0-A"] = "B"
        form["p0-Y"] = "V"
        status, _, headers = self.post("/bindings", form)
        self.assertEqual(status, 303)
        self.assertIn("ok=", headers["Location"])
        self.assertEqual(self.manager.config["players"][0]["targets"]["A"], keymap.key_id("B"))
        self.assertEqual(self.read_user()["players"][0]["buttons"]["A"], "B")

        form["p1-A"] = "B"  # 和 P1 撞键
        status, body, _ = self.post("/bindings", form)
        self.assertEqual(status, 200)
        self.assertIn("键位没有保存", body)
        self.assertIn("只能属于一个功能", body)
        self.assertIn('name="p1-A" value="B"', body)  # 用户填的内容还在，方便改

        status, _, headers = self.post("/reset-bindings", {})
        self.assertEqual(status, 303)
        saved = self.read_user()
        self.assertNotIn("players", saved)
        self.assertEqual([p["targets"] for p in cfg.load(self.user_path)["players"]],
                         [p["targets"] for p in cfg.validate(default_raw())["players"]])


class WebStreamCapTest(WebServerBase):
    live_byte_cap = 1000  # 初始画面就超过这个数，所以发完开头就该让页面重连

    def test_stream_ends_with_a_reload_when_it_reaches_the_cap(self):
        stream = self.live()
        stream.read_until(pages.LIVE_READY.encode())
        self.assertEqual(stream.read_to_end().decode("utf-8"), pages.live_reload())


class WebLifecycleTest(WebServerBase):
    def test_stopped_state_restart_and_quit(self):
        self.manager.stop()
        stream = self.live()
        first = stream.read_until(pages.LIVE_READY.encode()).decode("utf-8")
        self.assertIn('#pill::after{content:"桥接没有在运行"}', first)
        self.assertIn("#startform{display:inline}", first)
        self.assertIn("#pad0{display:none}", first)
        status, body, _ = self.fetch("GET", "/")
        self.assertNotIn("启动桥接", body)  # 启动按钮在长连接里，主页面不放会过期的副本

        status, _, headers = self.post("/start", {"back": "/live"})
        self.assertEqual((status, headers["Location"]), (303, "/live"))
        self.assertTrue(self.manager.alive)
        stream = self.live()
        self.assertIn('#pill::after{content:"接管中：键盘已变成手柄"}',
                      stream.read_until(pages.LIVE_READY.encode()).decode("utf-8"))

        status, body, _ = self.post("/quit", {})
        self.assertEqual(status, 200)
        self.assertIn("已退出", body)
        self.assertFalse(self.manager.alive)
        self.thread.join(10)
        self.assertFalse(self.thread.is_alive())


if __name__ == "__main__":
    unittest.main()
