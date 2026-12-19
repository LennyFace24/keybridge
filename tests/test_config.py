import json
import os
import tempfile
import unittest

from keybridge import config as cfg
from keybridge import keymap
from keybridge.zones import Hotkey
from support import default_config, default_raw


class ConfigTest(unittest.TestCase):
    def test_default_preset_loads_and_is_disjoint(self):
        config = default_config()
        self.assertEqual(len(config["players"]), 4)
        used = {}
        for player in config["players"]:
            for target, kid in player["targets"].items():
                self.assertNotIn(kid, used, f"{player['name']} 的 {target} 与 {used.get(kid)} 重复")
                used[kid] = f"{player['name']} 的 {target}"
        self.assertIn("toggle", config["hotkeys"])
        self.assertIn("quit", config["hotkeys"])

    def test_hotkey_modifier_groups_accept_either_side(self):
        hotkey = config_hotkey(["Ctrl", "Alt", "F12"])
        self.assertEqual(hotkey.trigger, keymap.key_id("F12"))
        self.assertEqual(
            hotkey.mods,
            (frozenset({keymap.key_id("LCtrl"), keymap.key_id("RCtrl")}),
             frozenset({keymap.key_id("LAlt"), keymap.key_id("RAlt")})),
        )

    def test_custom_file_overrides_toplevel_fields(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "custom.json")
            with open(path, "w", encoding="utf-8") as f:
                json.dump({
                    "hotkeys": {"toggle": ["F10"], "quit": ["Ctrl", "F10"]},
                    "players": [{
                        "name": "Solo",
                        "left_stick": {"up": "T", "down": "G", "left": "F", "right": "H"},
                        "buttons": {"A": "Space"},
                    }],
                }, f)
            config = cfg.load(path)
        self.assertEqual(len(config["players"]), 1)
        self.assertEqual(config["players"][0]["targets"]["A"], keymap.key_id("Space"))
        self.assertEqual(config["hotkeys"]["toggle"].trigger, keymap.key_id("F10"))

    def _expect_error(self, raw, fragment):
        with self.assertRaises(cfg.ConfigError) as ctx:
            cfg.validate(raw)
        self.assertIn(fragment, str(ctx.exception))

    def test_duplicate_key_across_players_rejected(self):
        self._expect_error({
            "players": [
                {"left_stick": {"up": "W", "down": "S", "left": "A", "right": "D"}},
                {"left_stick": {"up": "W", "down": "K", "left": "J", "right": "L"}},
            ],
        }, "W")

    def test_duplicate_key_within_player_rejected(self):
        self._expect_error({
            "players": [{"left_stick": {"up": "W", "down": "S", "left": "A", "right": "D"},
                         "buttons": {"A": "W"}}],
        }, "W")

    def test_unknown_key_and_button_rejected(self):
        self._expect_error({"players": [{"buttons": {"A": "NoSuchKey"}}]}, "NoSuchKey")
        self._expect_error({"players": [{"buttons": {"ZAP": "W"}}]}, "ZAP")

    def test_incomplete_stick_rejected(self):
        self._expect_error({"players": [{"left_stick": {"up": "W"}}]}, "up/down/left/right")

    def test_too_many_players_rejected(self):
        players = [{"buttons": {"A": f"F{i}"}} for i in range(1, 6)]
        self._expect_error({"players": players}, "1 到 4")

    def test_save_user_merges_and_drops_fields(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "user.json")
            cfg.save_user({"active_players": 2}, path)
            cfg.save_user({"hotkeys": {"toggle": ["F10"]}}, path, drop=("players",))
            with open(path, encoding="utf-8") as f:
                self.assertEqual(json.load(f), {"active_players": 2, "hotkeys": {"toggle": ["F10"]}})
            cfg.save_user({}, path, drop=("hotkeys",))
            with open(path, encoding="utf-8") as f:
                self.assertEqual(json.load(f), {"active_players": 2})
            self.assertEqual(cfg.load(path)["hotkeys"]["toggle"].label, "Ctrl+Alt+F12")  # 热键回到默认

    def test_active_players_is_read_and_checked(self):
        raw = default_raw()
        self.assertEqual(cfg.validate(raw)["active_players"], 4)
        self.assertEqual(cfg.validate({**raw, "active_players": 2})["active_players"], 2)
        for bad in (0, 5, "2", True):
            with self.subTest(bad=bad), self.assertRaises(cfg.ConfigError):
                cfg.validate({**raw, "active_players": bad})

    def test_bad_hotkey_rejected(self):
        self._expect_error({"players": [{"buttons": {"A": "W"}}], "hotkeys": {"x": []}}, "非空")
        self._expect_error({"players": [{"buttons": {"A": "W"}}], "hotkeys": {"x": ["Nope"]}}, "Nope")


def config_hotkey(seq) -> Hotkey:
    return cfg._hotkey("test", seq)


if __name__ == "__main__":
    unittest.main()
