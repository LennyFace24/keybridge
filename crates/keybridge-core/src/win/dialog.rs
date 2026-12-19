//! 弹一个系统自带的提示框。桌面程序没有控制台，启动失败时只能这样告诉用户。

use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_SETFOREGROUND};

/// 弹一个错误提示框，等用户点「确定」。
pub fn error(text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let caption: Vec<u16> = "KeyBridge\0".encode_utf16().collect();
    // SAFETY: 两个字符串都以 0 结尾；没有父窗口时提示框单独弹出来。
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_ICONERROR | MB_SETFOREGROUND,
        )
    };
}
