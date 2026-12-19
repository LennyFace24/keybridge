import unittest

from keybridge import keymap


class KeymapTest(unittest.TestCase):
    def test_letters_use_plain_scan_codes(self):
        self.assertEqual(keymap.key_id("W"), 0x11)
        self.assertEqual(keymap.key_id("w"), 0x11)  # 不区分大小写

    def test_extended_key_differs_from_numpad_twin(self):
        self.assertEqual(keymap.key_id("Up"), 0x48 | keymap.EXT)
        self.assertEqual(keymap.key_id("Numpad8"), 0x48)
        self.assertEqual(keymap.key_id("NumpadEnter"), 0x1C | keymap.EXT)
        self.assertEqual(keymap.key_id("Enter"), 0x1C)

    def test_pause_and_numlock_distinguished_by_vk(self):
        pause = keymap.key_id_from_hook(0x45, 0, keymap.VK_PAUSE)
        numlock = keymap.key_id_from_hook(0x45, 0, keymap.VK_NUMLOCK)
        self.assertEqual(pause, keymap.key_id("Pause"))
        self.assertEqual(numlock, keymap.key_id("NumLock"))
        self.assertEqual(keymap.key_name(pause), "Pause")

    def test_zero_scan_code_falls_back_to_vk(self):
        kid = keymap.key_id_from_hook(0, 0, 0x41)
        self.assertTrue(kid & keymap.VK_BASE == keymap.VK_BASE)
        self.assertIn("VK(", keymap.key_name(kid))

    def test_raw_input_ids_match_hook_ids(self):
        for code in range(0x01, 0x5F):
            for extended in (0, 1):
                hook = keymap.key_id_from_hook(code, keymap.LLKHF_EXTENDED if extended else 0, 0)
                raw = keymap.key_id_from_raw(code, keymap.RI_KEY_E0 if extended else 0, 0)
                self.assertEqual(hook, raw, f"扫描码 {code:#x} 扩展位 {extended}")

    def test_aliases_and_names(self):
        self.assertEqual(keymap.key_id("Return"), keymap.key_id("Enter"))
        self.assertEqual(keymap.key_id("Spacebar"), keymap.key_id("Space"))
        self.assertEqual(keymap.key_name(keymap.key_id("LShift")), "LShift")
        with self.assertRaises(KeyError):
            keymap.key_id("NoSuchKey")


if __name__ == "__main__":
    unittest.main()
