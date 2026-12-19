"""消息专用窗口与消息循环。

Raw Input 和低级键盘钩子都要求安装它们的线程里跑着一个消息循环。
窗口用系统自带的 STATIC 类，不需要自己的窗口过程。
"""
from __future__ import annotations

import ctypes
from ctypes import POINTER, byref, wintypes

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

WPARAM = ctypes.c_size_t
LPARAM = ctypes.c_ssize_t
LRESULT = ctypes.c_ssize_t
HWND_MESSAGE = -3
WM_APP = 0x8000


class MSG(ctypes.Structure):
    _fields_ = [
        ("hwnd", wintypes.HWND),
        ("message", wintypes.UINT),
        ("wParam", WPARAM),
        ("lParam", LPARAM),
        ("time", wintypes.DWORD),
        ("pt", wintypes.POINT),
    ]


kernel32.GetModuleHandleW.argtypes = [wintypes.LPCWSTR]
kernel32.GetModuleHandleW.restype = wintypes.HMODULE
user32.CreateWindowExW.argtypes = [
    wintypes.DWORD, wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.DWORD,
    ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    wintypes.HWND, wintypes.HMENU, wintypes.HINSTANCE, wintypes.LPVOID,
]
user32.CreateWindowExW.restype = wintypes.HWND
user32.GetMessageW.argtypes = [POINTER(MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT]
user32.GetMessageW.restype = ctypes.c_int
user32.TranslateMessage.argtypes = [POINTER(MSG)]
user32.TranslateMessage.restype = wintypes.BOOL
user32.DispatchMessageW.argtypes = [POINTER(MSG)]
user32.DispatchMessageW.restype = LRESULT
user32.DefWindowProcW.argtypes = [wintypes.HWND, wintypes.UINT, WPARAM, LPARAM]
user32.DefWindowProcW.restype = LRESULT
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, WPARAM, LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.DestroyWindow.argtypes = [wintypes.HWND]
user32.DestroyWindow.restype = wintypes.BOOL
user32.PeekMessageW.argtypes = [POINTER(MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT, wintypes.UINT]
user32.PeekMessageW.restype = wintypes.BOOL
user32.MsgWaitForMultipleObjects.argtypes = [wintypes.DWORD, POINTER(wintypes.HANDLE), wintypes.DWORD, wintypes.DWORD, wintypes.DWORD]
user32.MsgWaitForMultipleObjects.restype = wintypes.DWORD

PM_REMOVE = 0x0001
WM_CLOSE = 0x0010
WM_QUIT = 0x0012
QS_ALLINPUT = 0x04FF
MWMO_INPUTAVAILABLE = 0x0004


class MessageWindow:
    """不可见的消息窗口。on_message(消息号, wParam, lParam) 在消息循环里被调用。"""

    WM_WAKE = WM_APP + 1  # 钩子回调用它唤醒消息循环

    def __init__(self):
        self.hwnd = None
        self.on_message = None
        hwnd = user32.CreateWindowExW(
            0, "STATIC", "KeyBridge", 0, 0, 0, 0, 0,
            wintypes.HWND(HWND_MESSAGE), None, kernel32.GetModuleHandleW(None), None,
        )
        if not hwnd:
            raise ctypes.WinError(ctypes.get_last_error(), "创建消息窗口失败")
        self.hwnd = hwnd

    def wake(self) -> None:
        """从回调里安全地叫醒消息循环。"""
        if self.hwnd:
            user32.PostMessageW(self.hwnd, self.WM_WAKE, 0, 0)

    def close(self) -> None:
        if self.hwnd:
            user32.PostMessageW(self.hwnd, WM_CLOSE, 0, 0)

    def run(self) -> None:
        """阻塞直到窗口被关闭。"""
        msg = MSG()
        while True:
            result = user32.GetMessageW(byref(msg), None, 0, 0)
            if result == 0 or result == -1:
                return
            if msg.hwnd == self.hwnd:
                self._dispatch(msg)
                if self.hwnd is None:  # DefWindowProc 不会投递 WM_QUIT，窗口没了就得自己退
                    return
            else:
                user32.TranslateMessage(byref(msg))
                user32.DispatchMessageW(byref(msg))

    def pump(self, timeout_ms: int) -> bool:
        """处理已到达的消息，没有消息时最多等 timeout_ms 毫秒。窗口关闭或收到退出消息时返回 False。"""
        msg = MSG()
        seen = False
        while user32.PeekMessageW(byref(msg), None, 0, 0, PM_REMOVE):
            seen = True
            if msg.message == WM_QUIT:
                return False
            if msg.hwnd == self.hwnd:
                self._dispatch(msg)
                if self.hwnd is None:
                    return False
            else:
                user32.TranslateMessage(byref(msg))
                user32.DispatchMessageW(byref(msg))
        if not seen and timeout_ms > 0:
            user32.MsgWaitForMultipleObjects(0, None, timeout_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        return True

    def _dispatch(self, msg: MSG) -> None:
        if self.on_message is not None:
            self.on_message(msg.message, msg.wParam, msg.lParam)
        # WM_INPUT 等消息要求最后交给 DefWindowProc 收尾
        user32.DefWindowProcW(msg.hwnd, msg.message, msg.wParam, msg.lParam)
        if msg.message == WM_CLOSE:
            self.hwnd = None  # DefWindowProc 已经把窗口销毁了

    def destroy(self) -> None:
        if self.hwnd:
            user32.DestroyWindow(self.hwnd)
            self.hwnd = None
