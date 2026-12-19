import unittest

from keybridge import keymap
from support import default_config
from keybridge.zones import Engine, Hotkey, HotkeyTracker, PadState


def kid(name: str) -> int:
    return keymap.key_id(name)


class EngineTest(unittest.TestCase):
    def setUp(self):
        self.config = default_config()
        self.changes = []
        self.engine = Engine(self.config["players"][:2])
        self.engine.on_pad_change = lambda index, state: self.changes.append((index, state))

    def test_stick_directions(self):
        self.engine.feed(kid("W"), True)
        self.assertEqual(self.engine.state(0), PadState(lx=0.0, ly=1.0))
        self.engine.feed(kid("W"), False)
        self.engine.feed(kid("S"), True)
        self.assertEqual(self.engine.state(0).ly, -1.0)
        self.engine.feed(kid("S"), False)
        self.engine.feed(kid("A"), True)
        self.assertEqual(self.engine.state(0).lx, -1.0)
        self.engine.feed(kid("A"), False)
        self.engine.feed(kid("D"), True)
        self.assertEqual(self.engine.state(0).lx, 1.0)

    def test_diagonal_is_normalized(self):
        self.engine.feed(kid("W"), True)
        self.engine.feed(kid("D"), True)
        state = self.engine.state(0)
        self.assertAlmostEqual(state.lx, 0.70710678, places=5)
        self.assertAlmostEqual(state.ly, 0.70710678, places=5)
        self.engine.feed(kid("W"), False)
        self.assertEqual(self.engine.state(0), PadState(lx=1.0, ly=0.0))

    def test_buttons_and_triggers(self):
        self.engine.feed(kid("Space"), True)
        self.assertEqual(self.engine.state(0).buttons, frozenset({"A"}))
        self.engine.feed(kid("Z"), True)
        self.assertEqual(self.engine.state(0).lt, 1.0)
        self.engine.feed(kid("Space"), False)
        self.assertEqual(self.engine.state(0).buttons, frozenset())
        self.assertEqual(self.engine.state(0).lt, 1.0)

    def test_players_are_independent(self):
        self.engine.feed(kid("W"), True)
        self.engine.feed(kid("I"), True)
        self.engine.feed(kid("H"), True)
        self.assertEqual(self.engine.state(0), PadState(ly=1.0))
        self.assertEqual(self.engine.state(1), PadState(ly=1.0, buttons=frozenset({"A"})))

    def test_only_changes_are_emitted(self):
        self.engine.feed(kid("W"), True)
        self.engine.feed(kid("W"), True)  # 自动重复
        self.engine.feed(kid("V"), True)  # 没绑定的键
        self.engine.feed(kid("W"), False)
        self.engine.feed(kid("W"), False)  # 多余的抬起
        self.assertEqual(len(self.changes), 2)
        self.assertEqual(self.changes[1][1], PadState())

    def test_release_all_resets_every_player(self):
        self.engine.feed(kid("W"), True)
        self.engine.feed(kid("K"), True)
        self.changes.clear()
        self.engine.release_all()
        self.assertEqual(sorted(i for i, _ in self.changes), [0, 1])
        self.assertEqual(self.engine.state(0), PadState())
        self.assertEqual(self.engine.state(1), PadState())
        # 复位后仍然按着的键再次上报（自动重复）会被当作新的按下
        self.engine.feed(kid("W"), True)
        self.assertEqual(self.engine.state(0).ly, 1.0)


class HotkeyTrackerTest(unittest.TestCase):
    def setUp(self):
        hotkey = Hotkey(
            name="toggle",
            label="Ctrl+Alt+F12",
            trigger=kid("F12"),
            mods=(frozenset({kid("LCtrl"), kid("RCtrl")}), frozenset({kid("LAlt"), kid("RAlt")})),
        )
        self.tracker = HotkeyTracker({"toggle": hotkey})

    def test_fires_when_trigger_completes_the_combo(self):
        self.assertIsNone(self.tracker.feed(kid("LCtrl"), True))
        self.assertIsNone(self.tracker.feed(kid("LAlt"), True))
        self.assertEqual(self.tracker.feed(kid("F12"), True), "toggle")

    def test_either_side_of_modifier_works(self):
        self.tracker.feed(kid("RCtrl"), True)
        self.tracker.feed(kid("RAlt"), True)
        self.assertEqual(self.tracker.feed(kid("F12"), True), "toggle")

    def test_missing_modifier_does_not_fire(self):
        self.tracker.feed(kid("LCtrl"), True)
        self.assertIsNone(self.tracker.feed(kid("F12"), True))
        self.tracker.feed(kid("LAlt"), True)  # 触发键已经按下了，补上修饰键不再触发
        self.assertIsNone(self.tracker.feed(kid("LAlt"), True))

    def test_repeat_does_not_refire(self):
        self.tracker.feed(kid("LCtrl"), True)
        self.tracker.feed(kid("LAlt"), True)
        self.assertEqual(self.tracker.feed(kid("F12"), True), "toggle")
        self.assertIsNone(self.tracker.feed(kid("F12"), True))
        self.tracker.feed(kid("F12"), False)
        self.assertEqual(self.tracker.feed(kid("F12"), True), "toggle")

    def test_reset(self):
        self.tracker.feed(kid("LCtrl"), True)
        self.tracker.feed(kid("LAlt"), True)
        self.tracker.reset()
        self.assertIsNone(self.tracker.feed(kid("F12"), True))


if __name__ == "__main__":
    unittest.main()
