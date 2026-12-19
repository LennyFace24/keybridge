//! 软件注入按键（SendInput）。只给测试和自检用：让键盘钩子收到一个按键事件。
//!
//! 默认情况下钩子会忽略注入的按键（`LLKHF_INJECTED`），要配合 `include_injected` 使用。

#[repr(C)]
#[derive(Clone, Copy)]
struct KeyboardInput {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}

/// INPUT 结构体里键盘、鼠标共用一个联合体。这里用「键盘输入 + 补齐」表示它，
/// 补齐的大小等于鼠标输入比键盘输入多出来的部分，保证总大小和系统的一致。
#[repr(C)]
#[derive(Clone, Copy)]
struct Payload {
    keyboard: KeyboardInput,
    padding: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Input {
    kind: u32,
    payload: Payload,
}

#[cfg(target_arch = "x86_64")]
const _: () = assert!(std::mem::size_of::<Input>() == 40);

#[link(name = "user32")]
extern "system" {
    fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
}

const INPUT_KEYBOARD: u32 = 1;
/// 抬起事件
const KEYEVENTF_KEYUP: u32 = 0x0002;
/// 按扫描码发，而不是按虚拟键码
const KEYEVENTF_SCANCODE: u32 = 0x0008;

/// 注入一个按键事件。`scan_code` 不为 0 时按扫描码发，否则按虚拟键码发。
///
/// 返回系统有没有收下；没有交互式桌面（比如某些持续集成的环境）时会收不下。
pub fn key(vk: u16, scan_code: u16, down: bool) -> bool {
    let mut flags = 0;
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    if scan_code != 0 {
        flags |= KEYEVENTF_SCANCODE;
    }
    let input = Input {
        kind: INPUT_KEYBOARD,
        payload: Payload {
            keyboard: KeyboardInput {
                vk,
                scan: scan_code,
                flags,
                time: 0,
                extra: 0,
            },
            padding: [0; 2],
        },
    };
    // SAFETY: Input 的布局和系统的 INPUT 一致，指针在调用期间有效。
    unsafe { SendInput(1, &input, std::mem::size_of::<Input>() as i32) == 1 }
}

/// 装了「处理注入按键」的钩子的测试一次只能跑一个：这种钩子会屏蔽注入的按键，
/// 排在它后面的钩子就收不到了。拿着这把锁直到测试结束。
#[cfg(test)]
pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
    use std::sync::Mutex;
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
