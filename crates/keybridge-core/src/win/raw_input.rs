//! Raw Input：枚举键盘，以及接收键盘插入、拔出的通知。
//!
//! 接管期间按键被钩子屏蔽，收不到 Raw Input 的按键消息，所以这里只用它做两件事：
//! 数键盘和监听插拔。

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HANDLE, HWND};
use windows_sys::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RegisterRawInputDevices, RAWINPUTDEVICE,
    RAWINPUTDEVICELIST,
};

/// 通用桌面的.usage page
const USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x01;
/// 键盘的 usage
const USAGE_KEYBOARD: u16 = 0x06;
/// 后台也收输入：窗口不在前台时通知照样来
const RIDEV_INPUTSINK: u32 = 0x0000_0100;
/// 设备插入、拔出时发 WM_INPUT_DEVICE_CHANGE
const RIDEV_DEVNOTIFY: u32 = 0x0000_2000;
const RIM_TYPEKEYBOARD: u32 = 1;
const RIDI_DEVICENAME: u32 = 0x2000_0007;

/// 一块键盘。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardInfo {
    /// 设备接口路径，比如 `\\?\HID#VID_0B05&PID_1866&MI_00#…`
    pub name: String,
    pub vendor_id: Option<u32>,
    pub product_id: Option<u32>,
}

/// 注册键盘插拔通知，发给 `hwnd` 这个窗口。失败时返回能直接给用户看的原因。
pub fn register(hwnd: HWND) -> Result<(), String> {
    let device = RAWINPUTDEVICE {
        usUsagePage: USAGE_PAGE_GENERIC_DESKTOP,
        usUsage: USAGE_KEYBOARD,
        dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
        hwndTarget: hwnd,
    };
    // SAFETY: 结构体按文档填好，数量和大小一致。
    let registered = unsafe {
        RegisterRawInputDevices(&device, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32)
    };
    if registered == 0 {
        return Err(format!(
            "注册 Raw Input 失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// 当前连着的全部键盘。
pub fn list_keyboards() -> Vec<KeyboardInfo> {
    let entry_size = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut count: u32 = 0;
    // SAFETY: 两次调用的固定用法：第一次只问数量。
    let needed = unsafe { GetRawInputDeviceList(std::ptr::null_mut(), &mut count, entry_size) };
    if needed == u32::MAX || count == 0 {
        return Vec::new();
    }
    let empty = RAWINPUTDEVICELIST {
        hDevice: std::ptr::null_mut(),
        dwType: 0,
    };
    let mut devices = vec![empty; count as usize];
    // SAFETY: 缓冲区按上一步问到的数量分配好了。
    let written = unsafe { GetRawInputDeviceList(devices.as_mut_ptr(), &mut count, entry_size) };
    if written == u32::MAX {
        return Vec::new();
    }
    // 两次调用之间设备可能有增减，以实际取回的数量为准
    devices.truncate((written as usize).min(devices.len()));
    devices
        .iter()
        .filter(|device| device.dwType == RIM_TYPEKEYBOARD)
        .filter_map(|device| keyboard_info(device.hDevice))
        .collect()
}

fn keyboard_info(device: HANDLE) -> Option<KeyboardInfo> {
    let name = device_name(device)?;
    let upper = name.to_ascii_uppercase();
    Some(KeyboardInfo {
        vendor_id: hex_after(&upper, "VID_"),
        product_id: hex_after(&upper, "PID_"),
        name,
    })
}

fn device_name(device: HANDLE) -> Option<String> {
    let mut size: u32 = 0;
    // SAFETY: 第一次只问长度（单位是字符，不含结尾的 0）。
    let length =
        unsafe { GetRawInputDeviceInfoW(device, RIDI_DEVICENAME, std::ptr::null_mut(), &mut size) };
    if length == u32::MAX || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize + 1];
    // SAFETY: 缓冲区按上一步问到的长度分配好了，还多留了一个结尾的 0。
    let copied = unsafe {
        GetRawInputDeviceInfoW(
            device,
            RIDI_DEVICENAME,
            buffer.as_mut_ptr().cast::<c_void>(),
            &mut size,
        )
    };
    if copied == u32::MAX {
        return None;
    }
    buffer.truncate(
        buffer
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(buffer.len()),
    );
    Some(String::from_utf16_lossy(&buffer))
}

/// 取 `tag` 后面紧跟的四位十六进制数，比如 `VID_0B05` 里的 `0x0B05`。
fn hex_after(text: &str, tag: &str) -> Option<u32> {
    let start = text.find(tag)? + tag.len();
    let digits = text.get(start..start + 4)?;
    u32::from_str_radix(digits, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::window::MessageWindow;

    #[test]
    fn vendor_and_product_ids_are_parsed_from_device_paths() {
        let info =
            keyboard_info_text(r"\\?\HID#VID_0b05&PID_1866&MI_00#7&23b7d2e&0&0000#{882b6455-…}");
        assert_eq!(info.vendor_id, Some(0x0B05));
        assert_eq!(info.product_id, Some(0x1866));
        assert_eq!(hex_after("HID#VID_ZZZZ&PID_1234", "VID_"), None);
        assert_eq!(hex_after("HID#VID_12", "VID_"), None);
        assert_eq!(hex_after("no ids here", "PID_"), None);
    }

    /// 只测解析这一步，不碰系统。
    fn keyboard_info_text(name: &str) -> KeyboardInfo {
        let upper = name.to_ascii_uppercase();
        KeyboardInfo {
            vendor_id: hex_after(&upper, "VID_"),
            product_id: hex_after(&upper, "PID_"),
            name: name.to_string(),
        }
    }

    #[test]
    fn registers_against_a_real_window_and_lists_keyboards() {
        let window = MessageWindow::create(Box::new(|_message| {})).unwrap();
        register(window.hwnd()).expect("注册 Raw Input 应该成功");
        // 这台机器上有没有键盘不做假设，只保证枚举本身不出错、每个名字都不是空的
        for keyboard in list_keyboards() {
            assert!(!keyboard.name.is_empty());
        }
    }
}
