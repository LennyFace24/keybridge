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

/// 还能给虚拟手柄腾出几个位置。`ours` 是 XInput 此刻认出的手柄里由我们自己建的那几个：
/// 它们也占着位置，但随时收得回，所以不算数。
///
/// XInput 一共只认 4 个手柄，实体和虚拟加在一起算；多出来的那些系统不当手柄看，还可能把别的手柄挤掉。
/// 读不到 XInput 时按 4 个算（真建不出来时，后面照样会报错）。
pub fn free_slots(ours: usize) -> usize {
    let connected = XInput::load()
        .map(|xinput| xinput.connected().len())
        .unwrap_or(0);
    spare(connected, ours)
}

/// 4 个位置减去不是我们建的手柄。
fn spare(connected: usize, ours: usize) -> usize {
    (SLOTS as usize).saturating_sub(connected.saturating_sub(ours))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_slots_stay_within_the_xinput_limit() {
        // 已经连着几个手柄取决于这台机器，这里只保证数得出来、而且不超过上限
        assert!(free_slots(0) <= SLOTS as usize);
    }

    #[test]
    fn only_controllers_we_did_not_create_take_room() {
        assert_eq!(spare(0, 0), 4);
        assert_eq!(spare(1, 0), 3); // 只插着一个实体手柄
        assert_eq!(spare(4, 2), 2); // 桥接建了两个，另外两个是别人的
        assert_eq!(spare(1, 2), 4); // 自己建的手柄还没全被系统认出来
        assert_eq!(spare(4, 0), 0); // 实体手柄把位置占满了
        assert_eq!(spare(5, 0), 0); // 就算多出一个，也不会算成负数
    }
}
