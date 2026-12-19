import unittest

from keybridge.pads import PadBank, VirtualPad
from keybridge.zones import PadState

FLAGS = {"A": 0x1000, "B": 0x2000, "START": 0x0010}


class FakePad:
    """记录被调用的 vgamepad 接口。"""

    def __init__(self):
        self.calls = []

    def left_joystick_float(self, x, y):
        self.calls.append(("lj", x, y))

    def right_joystick_float(self, x, y):
        self.calls.append(("rj", x, y))

    def left_trigger_float(self, v):
        self.calls.append(("lt", v))

    def right_trigger_float(self, v):
        self.calls.append(("rt", v))

    def press_button(self, flag):
        self.calls.append(("press", flag))

    def release_button(self, flag):
        self.calls.append(("release", flag))

    def reset(self):
        self.calls.append(("reset",))

    def update(self):
        self.calls.append(("update",))


class VirtualPadTest(unittest.TestCase):
    def setUp(self):
        self.fake = FakePad()
        self.pad = VirtualPad(self.fake, FLAGS)

    def test_first_apply_writes_everything(self):
        self.pad.apply(PadState(lx=0.5, ly=-1.0, lt=1.0, buttons=frozenset({"A"})))
        self.assertEqual(self.fake.calls, [
            ("lj", 0.5, -1.0), ("rj", 0.0, 0.0), ("lt", 1.0), ("rt", 0.0),
            ("press", 0x1000), ("update",),
        ])

    def test_only_changed_buttons_are_sent(self):
        self.pad.apply(PadState(buttons=frozenset({"A", "B"})))
        self.fake.calls.clear()
        self.pad.apply(PadState(buttons=frozenset({"B", "START"})))
        self.assertEqual(
            [c for c in self.fake.calls if c[0] in ("press", "release")],
            [("release", 0x1000), ("press", 0x0010)],
        )
        self.assertEqual(self.fake.calls[-1], ("update",))

    def test_reset_pushes_neutral_state(self):
        self.pad.apply(PadState(buttons=frozenset({"A"})))
        self.pad.reset()
        self.assertEqual(self.fake.calls[-2:], [("reset",), ("update",)])
        self.fake.calls.clear()
        self.pad.apply(PadState(buttons=frozenset({"A"})))
        self.assertIn(("press", 0x1000), self.fake.calls)


class PadBankTest(unittest.TestCase):
    def test_creates_one_pad_per_player(self):
        fakes = [FakePad() for _ in range(3)]
        pending = list(fakes)
        bank = PadBank(3, create=lambda: (pending.pop(0), FLAGS))
        bank.apply(2, PadState(buttons=frozenset({"START"})))
        self.assertIn(("press", 0x0010), fakes[2].calls)
        bank.reset_all()
        for fake in fakes:
            self.assertEqual(fake.calls[-2:], [("reset",), ("update",)])
        bank.close()

    def test_resize_adds_and_removes_pads(self):
        made = []

        def create():
            made.append(FakePad())
            return made[-1], FLAGS

        bank = PadBank(2, create=create)
        bank.resize(3)
        self.assertEqual(len(made), 3)
        bank.resize(1)
        self.assertEqual(made[1].calls[-2:], [("reset",), ("update",)])  # 多出来的被复位后丢弃
        bank.resize(1)
        self.assertEqual(len(made), 3)
        bank.close()

    def test_resize_failure_keeps_existing_pads(self):
        made = []

        def create():
            if len(made) == 2:
                raise RuntimeError("driver missing")
            made.append(FakePad())
            return made[-1], FLAGS

        bank = PadBank(2, create=create)
        with self.assertRaises(RuntimeError):
            bank.resize(4)
        bank.apply(1, PadState(buttons=frozenset({"A"})))  # 原来的两个还能用
        self.assertIn(("press", 0x1000), made[1].calls)
        bank.close()

    def test_creation_failure_raises_pad_error(self):
        made = []

        def create():
            made.append(FakePad())
            if len(made) == 2:
                raise RuntimeError("driver missing")
            return made[-1], FLAGS

        with self.assertRaisesRegex(RuntimeError, "ViGEmBus"):
            PadBank(3, create=create)
        self.assertEqual(made[0].calls[-1], ("update",))  # 已建成的那个被复位


if __name__ == "__main__":
    unittest.main()
