//! 低级键盘钩子（WH_KEYBOARD_LL）：拦下全部键盘输入，把每个按键事件交给处理函数，
//! 由处理函数决定要不要把这个按键屏蔽掉。
//!
//! 回调里只做三件事：算出键 ID、调处理函数、决定是否放行。处理函数必须立刻返回，
//! 不能做耗时操作，否则全系统的键盘输入都会跟着卡。
//! 钩子回调只在这个线程取消息的时候被系统调用，所以安装钩子的线程必须跑消息循环。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::marker::PhantomData;
use std::panic::{catch_unwind, AssertUnwindSafe};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MapVirtualKeyW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
};

use crate::keymap::{key_id_from_hook, LLKHF_EXTENDED};

const WH_KEYBOARD_LL: i32 = 13;
const HC_ACTION: i32 = 0;
const MAPVK_VK_TO_VSC_EX: u32 = 4;
/// 这个事件是软件（比如 SendInput）注入的，不是人按出来的
const LLKHF_INJECTED: u32 = 0x10;
/// 这是抬起事件
const LLKHF_UP: u32 = 0x80;
/// WM_KEYDOWN、WM_KEYUP、WM_SYSKEYDOWN、WM_SYSKEYUP
const KEY_MESSAGES: [u32; 4] = [0x0100, 0x0101, 0x0104, 0x0105];

/// 收到一个按键事件（键 ID、是否按下），返回 true 表示屏蔽它，不让它传给其它程序。
pub type KeyHandler = dyn FnMut(u32, bool) -> bool;

thread_local! {
    static HANDLER: RefCell<Option<Box<KeyHandler>>> = RefCell::new(None);
    static INCLUDE_INJECTED: Cell<bool> = const { Cell::new(false) };
    static HOOK_HANDLE: Cell<isize> = const { Cell::new(0) };
}

/// 已安装的低级键盘钩子，drop 时自动卸载。
pub struct KeyboardHook {
    /// 钩子属于安装它的线程。指针类型的标记让它不能被挪到别的线程上去卸载。
    _thread_bound: PhantomData<*mut c_void>,
}

impl KeyboardHook {
    /// 安装钩子。必须在之后跑消息循环的那个线程上调用。
    ///
    /// 默认忽略软件注入的按键：既不上报也不屏蔽。`include_injected` 只给测试和自检用。
    pub fn install(
        handler: Box<KeyHandler>,
        include_injected: bool,
    ) -> Result<KeyboardHook, String> {
        HANDLER.with(|slot| *slot.borrow_mut() = Some(handler));
        INCLUDE_INJECTED.with(|flag| flag.set(include_injected));
        // SAFETY: 回调函数一直有效；低级钩子不要求模块句柄，这里照常给出本程序的。
        let hook = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(low_level_proc),
                GetModuleHandleW(std::ptr::null()),
                0,
            )
        };
        if hook.is_null() {
            HANDLER.with(|slot| *slot.borrow_mut() = None);
            return Err(format!(
                "安装键盘钩子失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        HOOK_HANDLE.with(|cell| cell.set(hook as isize));
        Ok(KeyboardHook {
            _thread_bound: PhantomData,
        })
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        let hook = HOOK_HANDLE.with(|cell| cell.replace(0));
        if hook != 0 {
            // SAFETY: 这个句柄是上面 SetWindowsHookExW 返回的，而且只在这里卸载一次。
            unsafe { UnhookWindowsHookEx(hook as HHOOK) };
        }
        HANDLER.with(|slot| *slot.borrow_mut() = None);
    }
}

unsafe extern "system" fn low_level_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION || !KEY_MESSAGES.contains(&(wparam as u32)) {
        return call_next(code, wparam, lparam);
    }
    let Some((key, down, injected)) = read_event(lparam) else {
        return call_next(code, wparam, lparam);
    };
    if injected && !INCLUDE_INJECTED.with(|flag| flag.get()) {
        return call_next(code, wparam, lparam);
    }
    let blocked = catch_unwind(AssertUnwindSafe(|| {
        HANDLER.with(|slot| match slot.try_borrow_mut() {
            Ok(mut slot) => slot.as_mut().is_some_and(|handler| handler(key, down)),
            // 处理函数正在处理上一条消息：宁可漏屏蔽，也不能卡住
            Err(_) => false,
        })
    }))
    // 处理函数 panic 时放行：宁可漏屏蔽，也不能把键盘锁死
    .unwrap_or(false);
    if blocked {
        1
    } else {
        call_next(code, wparam, lparam)
    }
}

/// 从钩子回调的 lParam 里读出（键 ID、是否按下、是否软件注入）。
///
/// # Safety
///
/// `lparam` 必须是低级键盘钩子回调收到的那个指针，它指向系统填好的 KBDLLHOOKSTRUCT。
unsafe fn read_event(lparam: LPARAM) -> Option<(u32, bool, bool)> {
    if lparam == 0 {
        return None;
    }
    // SAFETY: 调用方保证了指针有效，而且只在回调期间（系统保证有效）读取。
    let info = &*(lparam as *const KBDLLHOOKSTRUCT);
    let (scan, flags) = scan_and_flags(info.vkCode, info.scanCode, info.flags);
    Some((
        key_id_from_hook(scan, flags, info.vkCode),
        flags & LLKHF_UP == 0,
        info.flags & LLKHF_INJECTED != 0,
    ))
}

/// 把事件交给钩子链的下一环。
///
/// # Safety
///
/// 只能在钩子回调里用回调收到的参数调用。
unsafe fn call_next(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: 参数原样转给下一环；低级钩子会忽略句柄参数。
    CallNextHookEx(
        HOOK_HANDLE.with(|cell| cell.get()) as HHOOK,
        code,
        wparam,
        lparam,
    )
}

/// 屏幕键盘、远程桌面这类来源不带扫描码（为 0），按虚拟键码补一个回来。
fn scan_and_flags(vk_code: u32, scan_code: u32, flags: u32) -> (u32, u32) {
    if scan_code != 0 || vk_code == 0 {
        return (scan_code, flags);
    }
    // SAFETY: 纯查询函数，任何线程任何时候都能调。
    let mapped = unsafe { MapVirtualKeyW(vk_code, MAPVK_VK_TO_VSC_EX) };
    if mapped == 0 {
        return (scan_code, flags);
    }
    (mapped & 0xFF, flags | extended_bit(mapped))
}

/// `mapped` 是 MapVirtualKey(VK_TO_VSC_EX) 查出来的值：低 8 位是扫描码，高位是 0xE0 说明是扩展键。
fn extended_bit(mapped: u32) -> u32 {
    if mapped & 0xFF00 == 0xE000 {
        LLKHF_EXTENDED
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::inject;
    use crate::win::window::MessageWindow;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn scan_codes_are_restored_from_virtual_keys() {
        assert_eq!(scan_and_flags(0x57, 0x11, 0), (0x11, 0));
        // 虚拟键码为 0 时无从补起
        assert_eq!(scan_and_flags(0, 0, 0), (0, 0));
        // 扩展键（比如方向键上，查出来是 0xE048）会被补上扩展位
        assert_eq!(extended_bit(0xE048), LLKHF_EXTENDED);
        assert_eq!(extended_bit(0x001E), 0);
        // 方向键上补回来的扫描码。带不带扩展位取决于这台机器（没接键盘的虚拟机就不带），所以不断言
        let (scan, _) = scan_and_flags(0x26, 0, 0);
        assert_eq!(scan, 0x48);
    }

    #[test]
    fn reports_injected_keys_and_blocks_when_asked() {
        // 这个钩子会屏蔽注入的按键，同一时刻只能有一个这样的测试
        let _serial = inject::serial();
        let (sender, receiver) = mpsc::channel();
        let window = MessageWindow::create(Box::new(|_message| {})).unwrap();
        let hook = KeyboardHook::install(
            Box::new(move |key, down| {
                let _ = sender.send((key, down));
                true // 屏蔽：测试注入的按键不能漏到桌面上别的窗口里
            }),
            true,
        )
        .unwrap();
        // 按扫描码注入 W（0x11），按下再抬起
        if !inject::key(0x57, 0x11, true) || !inject::key(0x57, 0x11, false) {
            drop(hook);
            eprintln!("跳过：这个环境不让注入输入（比如没有交互式桌面）");
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        while seen.len() < 2 && Instant::now() < deadline {
            window.pump(20);
            seen.extend(receiver.try_iter());
        }
        drop(hook);
        assert_eq!(seen, vec![(0x11, true), (0x11, false)]);
    }

    #[test]
    fn injected_keys_are_ignored_by_default() {
        // 这个测试不屏蔽注入的按键，它会漏给桌面上当前的前台窗口，所以挑一个谁都用不到的键（F24）
        const F24: u16 = 0x87;
        const F24_SCAN: u16 = 0x76;
        let (sender, receiver) = mpsc::channel();
        let window = MessageWindow::create(Box::new(|_message| {})).unwrap();
        let hook = KeyboardHook::install(
            Box::new(move |key, down| {
                let _ = sender.send((key, down));
                true
            }),
            false,
        )
        .unwrap();
        if !inject::key(F24, F24_SCAN, true) || !inject::key(F24, F24_SCAN, false) {
            drop(hook);
            eprintln!("跳过：这个环境不让注入输入（比如没有交互式桌面）");
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(600);
        while Instant::now() < deadline {
            window.pump(50);
        }
        drop(hook);
        assert_eq!(receiver.try_iter().count(), 0);
    }
}
