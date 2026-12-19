//! 键区映射引擎：按键事件 -> 各玩家的虚拟手柄状态，以及热键检测。
//!
//! 这一层是纯逻辑，不碰 Windows API，方便单元测试。
//! 分区模式下没有「哪个键盘」的信息，玩家完全由按键所在的键区决定。

use std::collections::{HashMap, HashSet};

use serde::Serialize;

/// XInput 最多 4 个手柄
pub const MAX_PLAYERS: usize = 4;

/// 两根摇杆：(配置里的字段名, 功能名前缀, 中文名)
pub const STICKS: [(&str, &str, &str); 2] = [
    ("left_stick", "LS", "左摇杆"),
    ("right_stick", "RS", "右摇杆"),
];

/// 四个方向：(功能名后缀, 配置里的键名, 中文名)
pub const DIRECTIONS: [(&str, &str, &str); 4] = [
    ("UP", "up", "上"),
    ("DOWN", "down", "下"),
    ("LEFT", "left", "左"),
    ("RIGHT", "right", "右"),
];

/// 能绑定到按键的功能名
pub const BUTTONS: &[&str] = &[
    "A",
    "B",
    "X",
    "Y",
    "LB",
    "RB",
    "LT",
    "RT",
    "BACK",
    "START",
    "LS_CLICK",
    "RS_CLICK",
    "GUIDE",
    "DPAD_UP",
    "DPAD_DOWN",
    "DPAD_LEFT",
    "DPAD_RIGHT",
];

/// 走模拟量（扳机）而不是数字按钮的功能
const ANALOG_BUTTONS: &[&str] = &["LT", "RT"];

/// 功能名对应的 XInput 按钮位
pub const XUSB_BUTTONS: &[(&str, u16)] = &[
    ("DPAD_UP", 0x0001),
    ("DPAD_DOWN", 0x0002),
    ("DPAD_LEFT", 0x0004),
    ("DPAD_RIGHT", 0x0008),
    ("START", 0x0010),
    ("BACK", 0x0020),
    ("LS_CLICK", 0x0040),
    ("RS_CLICK", 0x0080),
    ("LB", 0x0100),
    ("RB", 0x0200),
    ("GUIDE", 0x0400),
    ("A", 0x1000),
    ("B", 0x2000),
    ("X", 0x4000),
    ("Y", 0x8000),
];

/// 一个虚拟手柄的完整状态。摇杆取值 -1.0 到 1.0，扳机 0.0 到 1.0。
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct PadState {
    pub lx: f64,
    pub ly: f64,
    pub rx: f64,
    pub ry: f64,
    pub lt: f64,
    pub rt: f64,
    /// 按住的功能（LT、RT 走扳机，不在这里），顺序和绑定顺序一致
    pub buttons: Vec<&'static str>,
}

impl PadState {
    /// 按 XInput 的位掩码给出按住的按钮。
    pub fn button_mask(&self) -> u16 {
        self.buttons
            .iter()
            .filter_map(|name| xusb_button(name))
            .fold(0, |mask, bit| mask | bit)
    }
}

/// 功能名对应的 XInput 按钮位，没有对应位时返回 None。
pub fn xusb_button(target: &str) -> Option<u16> {
    XUSB_BUTTONS
        .iter()
        .find(|(name, _bit)| *name == target)
        .map(|(_name, bit)| *bit)
}

/// 一个玩家的键位。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerBinding {
    pub name: String,
    /// (功能名, 键 ID)，顺序：左右摇杆各四个方向，然后是按钮
    pub targets: Vec<(String, u32)>,
}

impl PlayerBinding {
    pub fn new(name: impl Into<String>, targets: Vec<(String, u32)>) -> PlayerBinding {
        PlayerBinding {
            name: name.into(),
            targets,
        }
    }

    /// 某个功能绑定的键，没绑定返回 None。
    pub fn target(&self, target: &str) -> Option<u32> {
        self.targets
            .iter()
            .find(|(name, _key)| name == target)
            .map(|(_name, key)| *key)
    }
}

/// 把按键事件翻译成每个玩家的 [`PadState`]。
///
/// 按键来自哪个键盘是不知道的，所以同一时刻一个键只算按下一次。
pub struct Engine {
    players: Vec<PlayerBinding>,
    /// 键 ID -> 用到这个键的 (玩家序号, 功能序号)
    by_key: HashMap<u32, Vec<(usize, usize)>>,
    /// 每个玩家按住的键
    pressed: Vec<HashSet<u32>>,
    /// 当前按下的所有键，包括没绑定的（用来过滤自动重复）
    down: HashSet<u32>,
    /// 每个玩家上次算出的状态
    last: Vec<Option<PadState>>,
}

impl Engine {
    pub fn new(players: Vec<PlayerBinding>) -> Engine {
        let mut by_key: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
        for (player, binding) in players.iter().enumerate() {
            for (target, (_name, key)) in binding.targets.iter().enumerate() {
                by_key.entry(*key).or_default().push((player, target));
            }
        }
        let pressed = vec![HashSet::new(); players.len()];
        let last = vec![None; players.len()];
        Engine {
            players,
            by_key,
            pressed,
            down: HashSet::new(),
            last,
        }
    }

    /// 玩家数
    pub fn len(&self) -> usize {
        self.players.len()
    }

    /// 没有玩家时为真
    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    /// 全部玩家的键位
    pub fn players(&self) -> &[PlayerBinding] {
        &self.players
    }

    /// 某个玩家的键位
    pub fn player(&self, player: usize) -> &PlayerBinding {
        &self.players[player]
    }

    /// 喂一个按键事件，返回状态因此改变的那些 (玩家序号, 新状态)。
    ///
    /// 系统自动重复触发的按下、没有对应按下的抬起，都会被忽略。
    pub fn feed(&mut self, key: u32, down: bool) -> Vec<(usize, PadState)> {
        if down {
            if !self.down.insert(key) {
                return Vec::new();
            }
        } else if !self.down.remove(&key) {
            return Vec::new();
        }
        let owners: Vec<(usize, usize)> = self.by_key.get(&key).cloned().unwrap_or_default();
        let mut changed = Vec::new();
        for (player, _target) in owners {
            if down {
                self.pressed[player].insert(key);
            } else {
                self.pressed[player].remove(&key);
            }
            if let Some(state) = self.emit(player) {
                changed.push((player, state));
            }
        }
        changed
    }

    /// 松开所有按键（暂停接管、设备拔出、防止卡键时用），返回状态因此改变的玩家。
    pub fn release_all(&mut self) -> Vec<(usize, PadState)> {
        self.down.clear();
        let mut changed = Vec::new();
        for player in 0..self.pressed.len() {
            self.pressed[player].clear();
            if let Some(state) = self.emit(player) {
                changed.push((player, state));
            }
        }
        changed
    }

    /// 某个玩家此刻按住的键
    pub fn pressed_keys(&self, player: usize) -> Vec<u32> {
        let mut keys: Vec<u32> = self.pressed[player].iter().copied().collect();
        keys.sort_unstable();
        keys
    }

    /// 这个键在该玩家手里对应哪个功能，没绑定返回 None。
    pub fn target_of(&self, player: usize, key: u32) -> Option<&str> {
        self.players[player]
            .targets
            .iter()
            .find(|(_name, bound)| *bound == key)
            .map(|(name, _key)| name.as_str())
    }

    /// 某个玩家此刻的手柄状态。
    pub fn state(&self, player: usize) -> PadState {
        let binding = &self.players[player];
        let pressed = &self.pressed[player];
        let held = |target: &str| {
            binding
                .target(target)
                .is_some_and(|key| pressed.contains(&key))
        };
        let stick = |prefix: &str| {
            let direction = |suffix: &str| {
                if held(&format!("{prefix}{suffix}")) {
                    1.0
                } else {
                    0.0
                }
            };
            normalize(
                direction("_RIGHT") - direction("_LEFT"),
                direction("_UP") - direction("_DOWN"),
            )
        };
        let (lx, ly) = stick("LS");
        let (rx, ry) = stick("RS");
        PadState {
            lx,
            ly,
            rx,
            ry,
            lt: if held("LT") { 1.0 } else { 0.0 },
            rt: if held("RT") { 1.0 } else { 0.0 },
            buttons: binding
                .targets
                .iter()
                .filter_map(|(name, key)| {
                    let name = BUTTONS
                        .iter()
                        .copied()
                        .find(|button| *button == name.as_str())?;
                    (pressed.contains(key) && !ANALOG_BUTTONS.contains(&name)).then_some(name)
                })
                .collect(),
        }
    }

    /// 状态和上次不同才返回它。
    fn emit(&mut self, player: usize) -> Option<PadState> {
        let state = self.state(player);
        if self.last[player].as_ref() == Some(&state) {
            return None;
        }
        self.last[player] = Some(state.clone());
        Some(state)
    }
}

/// 斜向时把 (1, 1) 归一化成 (0.707, 0.707)，和真实摇杆的量程一致。
fn normalize(x: f64, y: f64) -> (f64, f64) {
    if x != 0.0 && y != 0.0 {
        let scale = std::f64::consts::FRAC_1_SQRT_2;
        return (x * scale, y * scale);
    }
    (x, y)
}

/// 组合键：trigger 是最后按下的那个键，mods 是其余必须按住的键。
///
/// mods 里每一项是一组可互相替代的键（比如左/右 Ctrl 任选一个），任一按下即算满足。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    /// 给人看的写法，比如 Ctrl+Alt+F12
    pub label: String,
    pub trigger: u32,
    pub mods: Vec<HashSet<u32>>,
}

impl Hotkey {
    /// 按住的键是否满足全部修饰条件。
    pub fn satisfied_by(&self, down: &HashSet<u32>) -> bool {
        self.mods
            .iter()
            .all(|group| group.iter().any(|key| down.contains(key)))
    }
}

/// 两种热键：暂停/恢复接管，退出桥接。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyKind {
    Toggle,
    Quit,
}

/// 配置里的两条热键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkeys {
    pub toggle: Hotkey,
    pub quit: Hotkey,
}

impl Hotkeys {
    pub fn get(&self, kind: HotkeyKind) -> &Hotkey {
        match kind {
            HotkeyKind::Toggle => &self.toggle,
            HotkeyKind::Quit => &self.quit,
        }
    }
}

/// 热键检测：组合键里最后一个键按下、且其余键都已按住时触发。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyTracker {
    hotkeys: Hotkeys,
    down: HashSet<u32>,
}

impl HotkeyTracker {
    pub fn new(hotkeys: &Hotkeys) -> HotkeyTracker {
        HotkeyTracker {
            hotkeys: hotkeys.clone(),
            down: HashSet::new(),
        }
    }

    /// 喂一个按键事件，返回触发的热键；没触发返回 None。
    pub fn feed(&mut self, key: u32, down: bool) -> Option<HotkeyKind> {
        if !down {
            self.down.remove(&key);
            return None;
        }
        if !self.down.insert(key) {
            return None; // 自动重复
        }
        [HotkeyKind::Toggle, HotkeyKind::Quit]
            .into_iter()
            .find(|kind| {
                let hotkey = self.hotkeys.get(*kind);
                key == hotkey.trigger && hotkey.satisfied_by(&self.down)
            })
    }

    pub fn reset(&mut self) {
        self.down.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{default_config, parse_hotkey};
    use crate::keymap::key_id;
    use serde_json::json;

    fn kid(name: &str) -> u32 {
        key_id(name).unwrap()
    }

    /// 默认键位的前两个玩家
    fn two_players() -> Vec<PlayerBinding> {
        default_config().players.into_iter().take(2).collect()
    }

    fn stick(lx: f64, ly: f64) -> PadState {
        PadState {
            lx,
            ly,
            ..PadState::default()
        }
    }

    #[test]
    fn stick_directions() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("W"), true);
        assert_eq!(engine.state(0), stick(0.0, 1.0));
        engine.feed(kid("W"), false);
        engine.feed(kid("S"), true);
        assert_eq!(engine.state(0).ly, -1.0);
        engine.feed(kid("S"), false);
        engine.feed(kid("A"), true);
        assert_eq!(engine.state(0).lx, -1.0);
        engine.feed(kid("A"), false);
        engine.feed(kid("D"), true);
        assert_eq!(engine.state(0).lx, 1.0);
    }

    #[test]
    fn diagonal_is_normalized() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("W"), true);
        engine.feed(kid("D"), true);
        let state = engine.state(0);
        let diagonal = 1.0 / 2f64.sqrt();
        assert!((state.lx - diagonal).abs() < 1e-5, "{state:?}");
        assert!((state.ly - diagonal).abs() < 1e-5, "{state:?}");
        engine.feed(kid("W"), false);
        assert_eq!(engine.state(0), stick(1.0, 0.0));
    }

    #[test]
    fn opposite_directions_cancel() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("W"), true);
        engine.feed(kid("S"), true);
        assert_eq!(engine.state(0), PadState::default());
    }

    #[test]
    fn buttons_and_triggers() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("Space"), true);
        assert_eq!(engine.state(0).buttons, vec!["A"]);
        engine.feed(kid("Z"), true);
        assert_eq!(engine.state(0).lt, 1.0);
        engine.feed(kid("Space"), false);
        assert_eq!(engine.state(0).buttons, Vec::<&str>::new());
        assert_eq!(engine.state(0).lt, 1.0);
    }

    #[test]
    fn button_mask_follows_xinput_bits() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("Space"), true);
        engine.feed(kid("Tab"), true);
        engine.feed(kid("F"), true);
        assert_eq!(engine.state(0).button_mask(), 0x1000 | 0x0010 | 0x0100);
    }

    #[test]
    fn players_are_independent() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("W"), true);
        engine.feed(kid("I"), true);
        engine.feed(kid("H"), true);
        assert_eq!(engine.state(0), stick(0.0, 1.0));
        assert_eq!(
            engine.state(1),
            PadState {
                ly: 1.0,
                buttons: vec!["A"],
                ..PadState::default()
            }
        );
    }

    #[test]
    fn only_changes_are_emitted() {
        let mut engine = Engine::new(two_players());
        let mut changes = Vec::new();
        changes.extend(engine.feed(kid("W"), true));
        changes.extend(engine.feed(kid("W"), true)); // 自动重复
        changes.extend(engine.feed(kid("V"), true)); // 没绑定的键
        changes.extend(engine.feed(kid("W"), false));
        changes.extend(engine.feed(kid("W"), false)); // 多余的抬起
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].0, 0);
        assert_eq!(changes[1].1, PadState::default());
    }

    #[test]
    fn release_all_resets_every_player() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("W"), true);
        engine.feed(kid("K"), true);
        let changes = engine.release_all();
        let mut players: Vec<usize> = changes.iter().map(|(player, _state)| *player).collect();
        players.sort_unstable();
        assert_eq!(players, vec![0, 1]);
        assert_eq!(engine.state(0), PadState::default());
        assert_eq!(engine.state(1), PadState::default());
        // 复位后仍然按着的键再次上报（自动重复）会被当作新的按下
        engine.feed(kid("W"), true);
        assert_eq!(engine.state(0).ly, 1.0);
    }

    #[test]
    fn held_keys_and_targets_can_be_looked_up() {
        let mut engine = Engine::new(two_players());
        engine.feed(kid("W"), true);
        engine.feed(kid("D"), true);
        engine.feed(kid("F12"), true); // 没绑定的键不算
        assert_eq!(engine.pressed_keys(0), vec![kid("W"), kid("D")]);
        assert_eq!(engine.target_of(0, kid("W")).unwrap(), "LS_UP");
        assert_eq!(engine.target_of(0, kid("F12")), None);
        assert_eq!(engine.target_of(1, kid("W")), None);
        assert_eq!(engine.player(0).name, "P1");
        assert_eq!(engine.len(), 2);
        assert!(!engine.is_empty());
        assert!(Engine::new(Vec::new()).is_empty());
    }

    fn tracker() -> HotkeyTracker {
        HotkeyTracker::new(&Hotkeys {
            toggle: parse_hotkey("toggle", &[json!("Ctrl"), json!("Alt"), json!("F12")]).unwrap(),
            quit: parse_hotkey("quit", &[json!("Ctrl"), json!("Alt"), json!("F11")]).unwrap(),
        })
    }

    #[test]
    fn fires_when_trigger_completes_the_combo() {
        let mut tracker = tracker();
        assert_eq!(tracker.feed(kid("LCtrl"), true), None);
        assert_eq!(tracker.feed(kid("LAlt"), true), None);
        assert_eq!(tracker.feed(kid("F12"), true), Some(HotkeyKind::Toggle));
    }

    #[test]
    fn either_side_of_modifier_works() {
        let mut tracker = tracker();
        tracker.feed(kid("RCtrl"), true);
        tracker.feed(kid("RAlt"), true);
        assert_eq!(tracker.feed(kid("F12"), true), Some(HotkeyKind::Toggle));
        assert_eq!(tracker.feed(kid("F11"), true), Some(HotkeyKind::Quit));
    }

    #[test]
    fn missing_modifier_does_not_fire() {
        let mut tracker = tracker();
        tracker.feed(kid("LCtrl"), true);
        assert_eq!(tracker.feed(kid("F12"), true), None);
        // 触发键已经按下了，补上修饰键不再触发
        assert_eq!(tracker.feed(kid("LAlt"), true), None);
    }

    #[test]
    fn repeat_does_not_refire() {
        let mut tracker = tracker();
        tracker.feed(kid("LCtrl"), true);
        tracker.feed(kid("LAlt"), true);
        assert_eq!(tracker.feed(kid("F12"), true), Some(HotkeyKind::Toggle));
        assert_eq!(tracker.feed(kid("F12"), true), None);
        tracker.feed(kid("F12"), false);
        assert_eq!(tracker.feed(kid("F12"), true), Some(HotkeyKind::Toggle));
    }

    #[test]
    fn reset_forgets_held_modifiers() {
        let mut tracker = tracker();
        tracker.feed(kid("LCtrl"), true);
        tracker.feed(kid("LAlt"), true);
        tracker.reset();
        assert_eq!(tracker.feed(kid("F12"), true), None);
    }
}
