"""Raw Input：枚举键盘，以及监听键盘的插入/拔出。

接管期间按键被钩子屏蔽，收不到 WM_INPUT，所以这里只用 Raw Input 做两件事：
  list_keyboards()   枚举当前连接的键盘（启动时给用户看）
  RawInputWatcher    收到键盘拔出通知时松开全部虚拟按键，防止卡键
"""
from __future__ import annotations

import ctypes
import re
from ctypes import POINTER, Structure, Union, byref, c_ushort, cast, create_string_buffer, create_unicode_buffer, sizeof, wintypes

from .keymap import key_id_from_raw

user32 = ctypes.WinDLL("user32", use_last_error=True)

WPARAM = ctypes.c_size_t
WM_INPUT = 0x00FF
WM_INPUT_DEVICE_CHANGE = 0x00FE
GIDC_ARRIVAL = 1
GIDC_REMOVAL = 2

RIM_TYPEKEYBOARD = 1
RID_INPUT = 0x10000003
RIDI_DEVICENAME = 0x20000007
RIDI_DEVICEINFO = 0x2000000B
RIDEV_INPUTSINK = 0x00000100
RIDEV_DEVNOTIFY = 0x00002000
RI_KEY_BREAK = 0x01


class RAWINPUTDEVICE(Structure):
    _fields_ = [
        ("usUsagePage", c_ushort),
        ("usUsage", c_ushort),
        ("dwFlags", wintypes.DWORD),
        ("hwndTarget", wintypes.HWND),
    ]


class RAWINPUTHEADER(Structure):
    _fields_ = [
        ("dwType", wintypes.DWORD),
        ("dwSize", wintypes.DWORD),
        ("hDevice", wintypes.HANDLE),
        ("wParam", WPARAM),
    ]


class RAWKEYBOARD(Structure):
    _fields_ = [
        ("MakeCode", c_ushort),
        ("Flags", c_ushort),
        ("Reserved", c_ushort),
        ("VKey", c_ushort),
        ("Message", wintypes.UINT),
        ("ExtraInformation", wintypes.ULONG),
    ]


class RAWINPUT_KEYBOARD(Structure):
    """RAWINPUT 的键盘形态：header 之后紧跟键盘数据。"""

    _fields_ = [("header", RAWINPUTHEADER), ("keyboard", RAWKEYBOARD)]


class RAWINPUTDEVICELIST(Structure):
    _fields_ = [("hDevice", wintypes.HANDLE), ("dwType", wintypes.DWORD)]


class _RID_MOUSE(Structure):
    _fields_ = [(name, wintypes.DWORD) for name in (
        "dwId", "dwNumberOfButtons", "dwSampleRate", "dwHasWheel", "dwF1", "dwF2")]


class _RID_KEYBOARD(Structure):
    _fields_ = [(name, wintypes.DWORD) for name in (
        "dwType", "dwSubType", "dwKeyboardMode", "dwNumberOfFunctionKeys",
        "dwNumberOfIndicators", "dwNumberOfKeysTotal")]


class _RID_HID(Structure):
    _fields_ = [
        ("dwVendorId", wintypes.DWORD),
        ("dwProductId", wintypes.DWORD),
        ("dwVersionNumber", wintypes.DWORD),
        ("usUsagePage", c_ushort),
        ("usUsage", c_ushort),
    ]


class _RID_UNION(Union):
    _fields_ = [("mouse", _RID_MOUSE), ("keyboard", _RID_KEYBOARD), ("hid", _RID_HID)]


class RID_DEVICE_INFO(Structure):
    _anonymous_ = ("data",)
    _fields_ = [("cbSize", wintypes.DWORD), ("dwType", wintypes.DWORD), ("data", _RID_UNION)]


user32.GetRawInputDeviceList.argtypes = [POINTER(RAWINPUTDEVICELIST), POINTER(wintypes.UINT), wintypes.UINT]
user32.GetRawInputDeviceList.restype = wintypes.UINT
user32.GetRawInputDeviceInfoW.argtypes = [wintypes.HANDLE, wintypes.UINT, wintypes.LPVOID, POINTER(wintypes.UINT)]
user32.GetRawInputDeviceInfoW.restype = wintypes.UINT
user32.RegisterRawInputDevices.argtypes = [POINTER(RAWINPUTDEVICE), wintypes.UINT, wintypes.UINT]
user32.RegisterRawInputDevices.restype = wintypes.BOOL
user32.GetRawInputData.argtypes = [wintypes.HANDLE, wintypes.UINT, wintypes.LPVOID, POINTER(wintypes.UINT), wintypes.UINT]
user32.GetRawInputData.restype = wintypes.UINT

_VID_PID = re.compile(r"VID_([0-9A-F]{4})&PID_([0-9A-F]{4})")


def _device_name(handle) -> str:
    size = wintypes.UINT(0)
    if user32.GetRawInputDeviceInfoW(handle, RIDI_DEVICENAME, None, byref(size)) == 0xFFFFFFFF:
        return ""
    if not size.value:
        return ""
    buffer = create_unicode_buffer(size.value + 1)
    if user32.GetRawInputDeviceInfoW(handle, RIDI_DEVICENAME, buffer, byref(size)) == 0xFFFFFFFF:
        return ""
    return buffer.value


def _device_info(handle) -> RID_DEVICE_INFO | None:
    size = wintypes.UINT(sizeof(RID_DEVICE_INFO))
    info = RID_DEVICE_INFO()
    info.cbSize = sizeof(RID_DEVICE_INFO)
    if user32.GetRawInputDeviceInfoW(handle, RIDI_DEVICEINFO, byref(info), byref(size)) == 0xFFFFFFFF:
        return None
    return info


def list_keyboards() -> list[dict]:
    """当前连接的键盘，每项含 handle/name/vendor_id/product_id/key_count。"""
    count = wintypes.UINT(0)
    if user32.GetRawInputDeviceList(None, byref(count), sizeof(RAWINPUTDEVICELIST)) == 0xFFFFFFFF:
        return []
    if not count.value:
        return []
    devices = (RAWINPUTDEVICELIST * count.value)()
    # 两次调用之间可能有设备插拔，数量对不上时按实际返回的来
    got = user32.GetRawInputDeviceList(devices, byref(count), sizeof(RAWINPUTDEVICELIST))
    if got == 0xFFFFFFFF:
        return []
    result = []
    for index in range(min(got, count.value)):
        device = devices[index]
        if device.dwType != RIM_TYPEKEYBOARD:
            continue
        info = _device_info(device.hDevice)
        if info is None:
            continue
        name = _device_name(device.hDevice)
        match = _VID_PID.search(name.upper())
        result.append({
            "handle": device.hDevice,
            "name": name,
            "vendor_id": int(match.group(1), 16) if match else 0,
            "product_id": int(match.group(2), 16) if match else 0,
            "key_count": info.keyboard.dwNumberOfKeysTotal,
        })
    return result


class RawInputWatcher:
    """向一个消息窗口注册键盘的 Raw Input 通知。

    on_change(事件, 设备句柄) 在键盘插入（GIDC_ARRIVAL）或拔出（GIDC_REMOVAL）时被调用。
    on_key(键ID, 是否按下, 设备句柄) 可选：收到未被屏蔽的按键时被调用（只有不接管时才会有）。
    """

    def __init__(self, hwnd, on_change, on_key=None):
        self._hwnd = hwnd
        self._on_change = on_change
        self._on_key = on_key

    def register(self) -> None:
        device = RAWINPUTDEVICE(0x01, 0x06, RIDEV_INPUTSINK | RIDEV_DEVNOTIFY, self._hwnd)
        if not user32.RegisterRawInputDevices(byref(device), 1, sizeof(RAWINPUTDEVICE)):
            raise ctypes.WinError(ctypes.get_last_error(), "注册 Raw Input 失败")

    def handle(self, message: int, w_param: int, l_param: int) -> None:
        """在消息循环里调用，处理 WM_INPUT 和 WM_INPUT_DEVICE_CHANGE。"""
        if message == WM_INPUT_DEVICE_CHANGE:
            self._on_change(w_param, l_param)
        elif message == WM_INPUT and self._on_key is not None:
            event = read_raw_input(l_param)
            if event is not None:
                self._on_key(*event)


def read_raw_input(raw_handle) -> tuple[int, bool, int] | None:
    """解析一条 WM_INPUT 的数据，键盘事件返回 (键ID, 是否按下, 设备句柄)，其它返回 None。"""
    size = wintypes.UINT(0)
    # 第一次调用只查大小，成功时返回 0，失败返回 (UINT)-1
    if user32.GetRawInputData(raw_handle, RID_INPUT, None, byref(size), sizeof(RAWINPUTHEADER)) == 0xFFFFFFFF:
        return None
    if not size.value:
        return None
    buffer = create_string_buffer(size.value)
    if user32.GetRawInputData(raw_handle, RID_INPUT, buffer, byref(size), sizeof(RAWINPUTHEADER)) != size.value:
        return None
    raw = cast(buffer, POINTER(RAWINPUT_KEYBOARD)).contents
    if raw.header.dwType != RIM_TYPEKEYBOARD:
        return None
    keyboard = raw.keyboard
    key = key_id_from_raw(keyboard.MakeCode, keyboard.Flags, keyboard.VKey)
    return key, not keyboard.Flags & RI_KEY_BREAK, raw.header.hDevice
