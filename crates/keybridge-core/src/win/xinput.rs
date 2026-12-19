//! 通过 XInput 读回手柄状态。只给测试和自检用：验证虚拟手柄真的在动。

use libloading::Library;

/// 和 XInput 的 XINPUT_GAMEPAD 布局一致。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct XInputGamepad {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

#[repr(C)]
struct XInputState {
    packet: u32,
    gamepad: XInputGamepad,
}

type GetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

const ERROR_SUCCESS: u32 = 0;
/// XInput 最多 4 个手柄
const SLOTS: u32 = 4;

pub struct XInput {
    _library: Library,
    get_state: GetState,
}

impl XInput {
    pub fn load() -> Result<XInput, String> {
        // SAFETY: xinput1_4.dll 是系统自带的。
        let library = unsafe { Library::new("xinput1_4.dll") }
            .map_err(|error| format!("加载 xinput1_4.dll 失败：{error}"))?;
        // SAFETY: XInputGetState 的签名照 XInput 的头文件。
        let get_state = unsafe {
            *library
                .get(b"XInputGetState\0")
                .map_err(|error| format!("找不到 XInputGetState：{error}"))?
        };
        Ok(XInput {
            _library: library,
            get_state,
        })
    }

    /// 第 `index` 号手柄（0 到 3）当前的状态；没插手柄时返回 None。
    pub fn state(&self, index: u32) -> Option<XInputGamepad> {
        let mut state = XInputState {
            packet: 0,
            gamepad: XInputGamepad::default(),
        };
        // SAFETY: state 指向一块按 XINPUT_STATE 布局分配的内存。
        let result = unsafe { (self.get_state)(index, &mut state) };
        (result == ERROR_SUCCESS).then_some(state.gamepad)
    }

    /// 当前连着的手柄编号（0 到 3）。
    pub fn connected(&self) -> Vec<u32> {
        (0..SLOTS)
            .filter(|index| self.state(*index).is_some())
            .collect()
    }
}
