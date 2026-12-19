//! 检查 ViGEmBus 驱动装没装。虚拟手柄全靠它；没装的话程序照样能启动，只是要在界面上提示。

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
};

/// 驱动注册的服务项；装过驱动，注册表里才有它
const SERVICE_KEY: &str = "SYSTEM\\CurrentControlSet\\Services\\ViGEmBus\0";

/// 驱动的官方下载页。ViGEmBus 已经停止维护，最后一个版本是 1.22.0。
pub const DOWNLOAD_URL: &str = "https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0";

/// 这台机器上装没装 ViGEmBus 驱动。
pub fn vigem_bus_installed() -> bool {
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: 只是打开一个注册表项看看在不在，不改任何东西。
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            SERVICE_KEY.as_ptr(),
            0,
            KEY_READ,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    // SAFETY: key 是刚才 RegOpenKeyExW 打开的，只在这里关一次。
    unsafe { RegCloseKey(key) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_check_does_not_crash() {
        // 装没装取决于这台机器，这里只保证这个查询本身能用
        let _ = vigem_bus_installed();
    }
}
