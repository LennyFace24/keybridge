//! 虚拟手柄：通过 ViGEmClient.dll 让 ViGEmBus 驱动造出 Xbox 360 手柄，并把状态写给它。
//!
//! DLL 在运行时加载，所以没装驱动的机器上程序照样能启动，只是会在界面里提示。

use std::ffi::c_void;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use libloading::Library;

use crate::engine::PadState;

/// 随程序一起发布的客户端库名
pub const DLL_NAME: &str = "ViGEmClient.dll";
/// ViGEm 的「没有错误」返回值
const VIGEM_ERROR_NONE: u32 = 0x2000_0000;

type Client = *mut c_void;
type Target = *mut c_void;
type VigemError = u32;

/// 操作虚拟手柄失败，带着一句能直接给用户看的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PadError(pub String);

impl fmt::Display for PadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PadError {}

/// 一组虚拟手柄，每个玩家一个。
pub trait Pads {
    /// 手柄数
    fn len(&self) -> usize;
    /// 没有手柄时为真
    fn is_empty(&self) -> bool;
    /// 增减手柄。增加失败时，原有的手柄保持可用。
    fn resize(&mut self, count: usize) -> Result<(), PadError>;
    /// 把 `player` 号手柄写成这个状态。
    fn apply(&mut self, player: usize, state: &PadState);
    /// 全部手柄回到中位。
    fn reset_all(&mut self);
}

/// 发给驱动的手柄报告：布局和 XInput 的 XINPUT_GAMEPAD 一致。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct XusbReport {
    /// 按钮位，见 [`crate::engine::XUSB_BUTTONS`]
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

impl XusbReport {
    /// 把 -1.0 到 1.0 的摇杆、0.0 到 1.0 的扳机换成驱动要的整数。
    pub fn from_state(state: &PadState) -> XusbReport {
        XusbReport {
            buttons: state.button_mask(),
            left_trigger: axis(state.lt, 255.0, 0.0, 255.0) as u8,
            right_trigger: axis(state.rt, 255.0, 0.0, 255.0) as u8,
            thumb_lx: axis(state.lx, 32767.0, -32768.0, 32767.0) as i16,
            thumb_ly: axis(state.ly, 32767.0, -32768.0, 32767.0) as i16,
            thumb_rx: axis(state.rx, 32767.0, -32768.0, 32767.0) as i16,
            thumb_ry: axis(state.ry, 32767.0, -32768.0, 32767.0) as i16,
        }
    }
}

fn axis(value: f64, full: f64, min: f64, max: f64) -> f64 {
    (value * full).round().clamp(min, max)
}

/// 不碰驱动的手柄：只记录收到的状态，给测试用。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordPads {
    pub states: Vec<PadState>,
    /// 一共尝试创建过几个手柄
    pub created: Arc<AtomicUsize>,
    /// 尝试创建到第几个时失败（从 1 数）；None 表示从不失败
    pub fail_at: Option<usize>,
    /// 全部复位的次数
    pub resets: usize,
}

impl RecordPads {
    pub fn new() -> RecordPads {
        RecordPads::default()
    }

    /// 第 `count` 个手柄会创建失败，用来测试驱动出问题时的表现。
    pub fn failing_at(count: usize) -> RecordPads {
        RecordPads {
            fail_at: Some(count),
            ..RecordPads::default()
        }
    }
}

impl Pads for RecordPads {
    fn len(&self) -> usize {
        self.states.len()
    }

    fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    fn resize(&mut self, count: usize) -> Result<(), PadError> {
        while self.states.len() < count {
            let attempt = self.created.fetch_add(1, Ordering::SeqCst) + 1;
            if self.fail_at == Some(attempt) {
                return Err(PadError(format!(
                    "创建虚拟手柄失败：请确认已安装 ViGEmBus 驱动（第 {attempt} 个没建成）"
                )));
            }
            self.states.push(PadState::default());
        }
        if self.states.len() > count {
            // 多出来的手柄复位后丢弃
            self.states.truncate(count);
            self.resets += 1;
        }
        Ok(())
    }

    fn apply(&mut self, player: usize, state: &PadState) {
        if let Some(slot) = self.states.get_mut(player) {
            *slot = state.clone();
        }
    }

    fn reset_all(&mut self) {
        for state in &mut self.states {
            *state = PadState::default();
        }
        self.resets += 1;
    }
}

/// 连着 ViGEmBus 驱动的一组真实手柄。只能在创建它的线程上使用。
pub struct PadBank {
    /// 攥着库不让它卸载；函数指针指向的代码在它里面
    _library: Library,
    api: Api,
    client: Client,
    pads: Vec<Target>,
}

/// DLL 导出的函数，签名照 ViGEmClient 的头文件。
struct Api {
    alloc: unsafe extern "C" fn() -> Client,
    connect: unsafe extern "C" fn(Client) -> VigemError,
    disconnect: unsafe extern "C" fn(Client),
    free: unsafe extern "C" fn(Client),
    x360_alloc: unsafe extern "C" fn() -> Target,
    target_add: unsafe extern "C" fn(Client, Target) -> VigemError,
    target_remove: unsafe extern "C" fn(Client, Target) -> VigemError,
    target_free: unsafe extern "C" fn(Target),
    target_is_attached: unsafe extern "C" fn(Target) -> i32,
    x360_update: unsafe extern "C" fn(Client, Target, XusbReport) -> VigemError,
}

/// 从 DLL 里取出一个函数。
///
/// # Safety
///
/// `library` 必须是真正的 ViGEmClient.dll。
unsafe fn symbol<T: Copy>(library: &Library, name: &[u8]) -> Result<T, PadError> {
    let symbol = library.get(name).map_err(|error| {
        PadError(format!(
            "{DLL_NAME} 里找不到函数 {}：{error}",
            String::from_utf8_lossy(name).trim_end_matches('\0')
        ))
    })?;
    Ok(*symbol)
}

impl PadBank {
    /// 自动找到 DLL 并连接驱动。
    pub fn connect() -> Result<PadBank, PadError> {
        let path = find_dll()
            .ok_or_else(|| PadError(format!("找不到 {DLL_NAME}。它应该和程序放在一起。")))?;
        PadBank::load(&path)
    }

    /// 从指定位置加载 DLL 并连接驱动。DLL 之后可以在 [`find_dll`] 给出的位置里找到。
    pub fn load(path: &Path) -> Result<PadBank, PadError> {
        // SAFETY: 调用方保证这是 ViGEmClient.dll。
        let library = unsafe { Library::new(path) }
            .map_err(|error| PadError(format!("加载 {} 失败：{error}", path.display())))?;
        // SAFETY: 下面按名字取出的函数签名和 ViGEmClient 头文件一致。
        let api = unsafe {
            Api {
                alloc: symbol(&library, b"vigem_alloc")?,
                connect: symbol(&library, b"vigem_connect")?,
                disconnect: symbol(&library, b"vigem_disconnect")?,
                free: symbol(&library, b"vigem_free")?,
                x360_alloc: symbol(&library, b"vigem_target_x360_alloc")?,
                target_add: symbol(&library, b"vigem_target_add")?,
                target_remove: symbol(&library, b"vigem_target_remove")?,
                target_free: symbol(&library, b"vigem_target_free")?,
                target_is_attached: symbol(&library, b"vigem_target_is_attached")?,
                x360_update: symbol(&library, b"vigem_target_x360_update")?,
            }
        };
        // SAFETY: client 是驱动接口，只在 alloc 之后、free 之前使用。
        let client = unsafe { (api.alloc)() };
        if client.is_null() {
            return Err(PadError("创建虚拟手柄失败：驱动没有给出接口。".into()));
        }
        // SAFETY: 同上。
        let error = unsafe { (api.connect)(client) };
        if error != VIGEM_ERROR_NONE {
            // SAFETY: client 已经 alloc，这里把它还回去。
            unsafe { (api.free)(client) };
            return Err(PadError(format!(
                "连接不上 ViGEmBus 驱动（错误码 {error:#010X}）。请先安装 ViGEmBus 驱动。"
            )));
        }
        Ok(PadBank {
            _library: library,
            api,
            client,
            pads: Vec::new(),
        })
    }

    /// 造出一个 Xbox 360 手柄；没连上驱动就返回原因。
    fn create_pad(&self) -> Result<Target, PadError> {
        // SAFETY: api 的签名和驱动一致。
        let target = unsafe { (self.api.x360_alloc)() };
        if target.is_null() {
            return Err(PadError("创建虚拟手柄失败：驱动没有分配出设备。".into()));
        }
        // SAFETY: client 和 target 都是刚从驱动拿到的有效对象。
        let error = unsafe { (self.api.target_add)(self.client, target) };
        // SAFETY: 同上。
        let attached =
            error == VIGEM_ERROR_NONE && unsafe { (self.api.target_is_attached)(target) } != 0;
        if !attached {
            // SAFETY: 同上；add 失败时 remove 也没有影响。
            unsafe { (self.api.target_remove)(self.client, target) };
            // SAFETY: 同上。
            unsafe { (self.api.target_free)(target) };
            return Err(PadError(format!(
                "创建虚拟手柄失败：虚拟设备没能连上 ViGEmBus（错误码 {error:#010X}）。请确认已安装 ViGEmBus 驱动。"
            )));
        }
        // 一上来先交一份空报告，手柄从中位开始
        // SAFETY: 同上。
        unsafe { (self.api.x360_update)(self.client, target, XusbReport::default()) };
        Ok(target)
    }

    /// 让一个手柄回到中位，然后把它从驱动上摘掉。
    fn retire(&self, target: Target) {
        if target.is_null() {
            return;
        }
        // SAFETY: target 是 create_pad 造出来、还没摘掉的对象。
        unsafe {
            (self.api.x360_update)(self.client, target, XusbReport::default());
            (self.api.target_remove)(self.client, target);
            (self.api.target_free)(target);
        }
    }
}

impl Pads for PadBank {
    fn len(&self) -> usize {
        self.pads.len()
    }

    fn is_empty(&self) -> bool {
        self.pads.is_empty()
    }

    fn resize(&mut self, count: usize) -> Result<(), PadError> {
        while self.pads.len() > count {
            if let Some(target) = self.pads.pop() {
                self.retire(target);
            }
        }
        let mut added = Vec::new();
        while self.pads.len() + added.len() < count {
            match self.create_pad() {
                Ok(target) => added.push(target),
                Err(error) => {
                    // 新建的这批全部撤掉，原有的手柄不动
                    for target in added {
                        self.retire(target);
                    }
                    return Err(error);
                }
            }
        }
        self.pads.extend(added);
        Ok(())
    }

    fn apply(&mut self, player: usize, state: &PadState) {
        if let Some(target) = self.pads.get(player).copied() {
            // SAFETY: target 是这个玩家的手柄，还在列表里。
            unsafe { (self.api.x360_update)(self.client, target, XusbReport::from_state(state)) };
        }
    }

    fn reset_all(&mut self) {
        for &target in &self.pads {
            // SAFETY: target 是列表里还在用的手柄。
            unsafe { (self.api.x360_update)(self.client, target, XusbReport::default()) };
        }
    }
}

impl Drop for PadBank {
    fn drop(&mut self) {
        let pads = std::mem::take(&mut self.pads);
        for target in pads {
            self.retire(target);
        }
        // SAFETY: client 在 load 里 connect 过，只在这里断开并释放一次。
        unsafe {
            (self.api.disconnect)(self.client);
            (self.api.free)(self.client);
        }
    }
}

/// 找随程序发布的客户端库：先看程序所在目录，再看安装包放资源的目录。
pub fn find_dll() -> Option<PathBuf> {
    let directory = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [
        directory.join(DLL_NAME),
        directory.join("resources").join(DLL_NAME),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::PlayerBinding;

    fn state(lx: f64, ly: f64, lt: f64, rt: f64, buttons: &[&'static str]) -> PadState {
        PadState {
            lx,
            ly,
            lt,
            rt,
            buttons: buttons.to_vec(),
            ..PadState::default()
        }
    }

    #[test]
    fn report_scales_axes_like_xinput() {
        let report = XusbReport::from_state(&state(1.0, -1.0, 1.0, 0.5, &["A", "START"]));
        assert_eq!(report.thumb_lx, 32767);
        assert_eq!(report.thumb_ly, -32767);
        assert_eq!(report.left_trigger, 255);
        assert_eq!(report.right_trigger, 128);
        assert_eq!(report.buttons, 0x1000 | 0x0010);
        assert_eq!(
            XusbReport::from_state(&PadState::default()),
            XusbReport::default()
        );
    }

    #[test]
    fn diagonal_is_what_a_real_stick_would_report() {
        let report = XusbReport::from_state(&state(
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
            0.0,
            &[],
        ));
        assert_eq!(report.thumb_lx, 23170);
        assert_eq!(report.thumb_ly, 23170);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let report = XusbReport::from_state(&state(2.0, -5.0, 3.0, -1.0, &[]));
        assert_eq!(report.thumb_lx, 32767);
        assert_eq!(report.thumb_ly, -32768);
        assert_eq!(report.left_trigger, 255);
        assert_eq!(report.right_trigger, 0);
    }

    #[test]
    fn creates_one_pad_per_player() {
        let mut pads = RecordPads::new();
        pads.resize(3).unwrap();
        assert_eq!(pads.len(), 3);
        pads.apply(2, &state(0.0, 0.0, 0.0, 0.0, &["START"]));
        assert_eq!(pads.states[2].buttons, vec!["START"]);
        pads.apply(9, &state(0.0, 0.0, 0.0, 0.0, &["A"])); // 没有这个手柄：什么也不发生
        pads.reset_all();
        assert_eq!(pads.states, vec![PadState::default(); 3]);
        assert_eq!(pads.created.load(Ordering::SeqCst), 3);
        assert!(!pads.is_empty());
    }

    #[test]
    fn resize_adds_and_removes_pads() {
        let mut pads = RecordPads::new();
        pads.resize(2).unwrap();
        pads.resize(3).unwrap();
        assert_eq!(pads.created.load(Ordering::SeqCst), 3);
        pads.apply(0, &state(1.0, 0.0, 0.0, 0.0, &[]));
        pads.resize(1).unwrap(); // 多出来的被复位后丢弃
        assert_eq!(pads.len(), 1);
        pads.resize(1).unwrap();
        assert_eq!(pads.created.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn resize_failure_keeps_existing_pads() {
        let mut pads = RecordPads::failing_at(3);
        pads.resize(2).unwrap();
        let error = pads.resize(4).unwrap_err();
        assert!(error.0.contains("ViGEmBus"), "{error}");
        assert_eq!(pads.len(), 2);
        pads.apply(1, &state(0.0, 0.0, 0.0, 0.0, &["A"])); // 原来的两个还能用
        assert_eq!(pads.states[1].buttons, vec!["A"]);
    }

    #[test]
    fn creation_failure_is_reported_with_a_hint() {
        let mut pads = RecordPads::failing_at(1);
        let error = pads.resize(3).unwrap_err();
        assert!(error.0.contains("ViGEmBus"), "{error}");
        assert!(pads.is_empty());
    }

    #[test]
    fn engine_output_can_be_written_straight_into_a_report() {
        let players = vec![PlayerBinding::new(
            "P1",
            vec![("A".into(), 0x39), ("LS_UP".into(), 0x11)],
        )];
        let mut engine = crate::engine::Engine::new(players);
        let mut pads = RecordPads::new();
        pads.resize(1).unwrap();
        for (player, state) in engine
            .feed(0x11, true)
            .into_iter()
            .chain(engine.feed(0x39, true))
        {
            pads.apply(player, &state);
        }
        let report = XusbReport::from_state(&pads.states[0]);
        assert_eq!(report.thumb_ly, 32767);
        assert_eq!(report.buttons, 0x1000);
    }
}
