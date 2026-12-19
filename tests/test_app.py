import threading
import time
import unittest

from keybridge.app import App
from support import default_config
from test_pads import FLAGS, FakePad


def wait_for(condition, timeout: float = 10.0) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if condition():
            return True
        time.sleep(0.02)
    return False


class AppCommandsTest(unittest.TestCase):
    def test_commands_are_applied_in_the_message_loop(self):
        """真的起一个桥接（不接管键盘，手柄是假的），从别的线程发命令。"""
        made = []

        def create():
            pad = FakePad()
            made.append(pad)
            return pad, FLAGS

        started = threading.Event()
        config = default_config()
        app = App(config, num_players=2, pad_create=create, on_start=lambda _app: started.set(), takeover=False)
        thread = threading.Thread(target=app.run, daemon=True)
        thread.start()
        try:
            self.assertTrue(started.wait(10), "桥接没有启动")
            self.assertFalse(app.takeover)
            self.assertEqual(len(app.snapshot()["players"]), 2)
            self.assertEqual(len(made), 2)

            self.assertTrue(app.post("takeover", False))
            self.assertTrue(app.post("settings", {"verbose": True}))
            self.assertTrue(wait_for(lambda: app.snapshot()["verbose"]))

            self.assertTrue(app.post("config", (config, 3)))
            self.assertTrue(wait_for(lambda: len(app.snapshot()["players"]) == 3))
            self.assertEqual(len(made), 3)

            self.assertTrue(app.post("config", (config, 1)))
            self.assertTrue(wait_for(lambda: len(app.snapshot()["players"]) == 1))
        finally:
            self.assertTrue(app.request_quit())
            thread.join(10)
        self.assertFalse(thread.is_alive())
        self.assertFalse(app.post("takeover", True))  # 退出后不再接收命令

    def test_snapshot_before_start(self):
        app = App(default_config(), num_players=2)
        self.assertEqual(app.snapshot()["players"], [])
        self.assertFalse(app.post("quit"))


if __name__ == "__main__":
    unittest.main()
