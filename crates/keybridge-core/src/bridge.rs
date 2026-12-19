//! 桥接运行时：一个专门的线程，拥有键盘钩子、消息窗口、键区引擎和虚拟手柄。
//!
//! 界面线程用 [`BridgeHandle::post`] 投递命令，从通道里收 [`BridgeEvent`]。
//! 钩子回调和消息循环都在桥接线程上，所以引擎和手柄的状态不需要加锁：
//! 回调只把按键攒进队列并叫醒消息循环，真正处理按键的是消息循环。

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::config::{describe, Config};
use crate::engine::{Engine, HotkeyKind, HotkeyTracker, PadState, PlayerBinding};
use crate::keymap::key_name;
use crate::win::hook::KeyboardHook;
use crate::win::raw_input;
use crate::win::vigem::{PadError, Pads};
use crate::win::window::{self, MessageWindow, WindowMessage, FADE_TIMER};

/// 按键松开后还在界面上高亮多久，免得轻按一下看不清
const RECENT_SECONDS: Duration = Duration::from_millis(1500);

/// 界面给桥接线程的命令。
#[derive(Debug, Clone)]
pub enum Command {
    /// 开启（true）或暂停（false）接管
    SetTakeover(bool),
    /// 是否在日志里显示每个按键
    SetVerbose(bool),
    /// 换一份配置，并启用前 `players` 个玩家
    ApplyConfig(Config, usize),
    Quit,
}

/// 一条日志。`at_ms` 是 1970 年以来的毫秒数，由界面负责显示成本地时间。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogLine {
    pub at_ms: u64,
    pub text: String,
}

/// 桥接线程发给界面的事件。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum BridgeEvent {
    /// 状态快照。任何看得见的变化都会发一次。
    State(Snapshot),
    Log(LogLine),
    /// 桥接线程已经结束。`error` 是结束的原因，正常退出时是 None。
    Stopped {
        error: Option<String>,
    },
}

/// 某一时刻的完整状态。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    pub takeover: bool,
    pub verbose: bool,
    pub players: Vec<PlayerView>,
    /// 当前连着的键盘数
    pub keyboards: usize,
    /// (名字, 给人看的写法)，顺序是 toggle、quit
    pub hotkeys: Vec<(String, String)>,
}

/// 一个玩家此刻的样子。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlayerView {
    pub name: String,
    pub state: PadState,
    /// 此刻按住的键
    pub held: Vec<String>,
    /// 刚按过、现在已经松开的功能
    pub recent: Vec<String>,
}

/// 启动桥接时的设置。
#[derive(Debug, Clone)]
pub struct Options {
    pub config: Config,
    /// 启用几个玩家
    pub players: usize,
    pub verbose: bool,
    /// 一启动就接管键盘
    pub takeover: bool,
    /// 处理软件注入的按键，只给测试和自检用
    pub include_injected: bool,
}

/// 造一组虚拟手柄（一开始是空的）。在桥接线程上调用。
pub type PadFactory = Box<dyn FnMut() -> Result<Box<dyn Pads>, PadError> + Send>;

thread_local! {
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
}

/// 从别的线程指挥桥接线程的把手。可以克隆，可以跨线程。
#[derive(Clone)]
pub struct BridgeHandle {
    commands: Sender<Command>,
    /// 消息窗口的句柄，0 表示还没建好或已经销毁
    hwnd: Arc<AtomicIsize>,
    takeover: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl BridgeHandle {
    /// 投递一条命令。桥接线程还没准备好或者已经结束时返回 false。
    pub fn post(&self, command: Command) -> bool {
        if !self.is_running() || self.commands.send(command).is_err() {
            return false;
        }
        window::wake(self.hwnd.load(Ordering::Acquire));
        true
    }

    /// 桥接线程还在不在跑。
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// 此刻是否在接管键盘。
    pub fn takeover(&self) -> bool {
        self.takeover.load(Ordering::Acquire)
    }
}

/// 启动桥接线程，返回指挥它的把手和收事件的通道。
pub fn start(options: Options, make_pads: PadFactory) -> (BridgeHandle, Receiver<BridgeEvent>) {
    let (commands, inbox) = mpsc::channel();
    let (events, outbox) = mpsc::channel();
    let handle = BridgeHandle {
        commands,
        hwnd: Arc::default(),
        takeover: Arc::default(),
        running: Arc::new(AtomicBool::new(true)),
    };
    let thread_handle = handle.clone();
    std::thread::Builder::new()
        .name("keybridge-bridge".into())
        .spawn(move || run_thread(options, make_pads, inbox, events, thread_handle))
        .expect("没能启动桥接线程");
    (handle, outbox)
}

fn run_thread(
    options: Options,
    mut make_pads: PadFactory,
    inbox: Receiver<Command>,
    events: Sender<BridgeEvent>,
    handle: BridgeHandle,
) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let failure = Bridge::create(options, &mut make_pads, inbox, events.clone(), &handle).err();
        if failure.is_none() {
            window::run_loop();
            with_bridge(Bridge::finish);
        }
        // 在线程结束前把东西收干净：按声明顺序，先卸钩子、再收手柄、最后销毁窗口
        BRIDGE.with(|slot| drop(slot.borrow_mut().take()));
        failure
    }));
    handle.hwnd.store(0, Ordering::Release);
    handle.takeover.store(false, Ordering::Release);
    handle.running.store(false, Ordering::Release);
    let error = match outcome {
        Ok(failure) => failure,
        Err(_) => Some("桥接线程崩溃了。键盘已经恢复，可以重新启动桥接。".to_string()),
    };
    let _ = events.send(BridgeEvent::Stopped { error });
}

/// 在桥接线程上对桥接本身做一件事。桥接还没建好、或正在处理别的消息时返回 None。
fn with_bridge<R>(action: impl FnOnce(&mut Bridge) -> R) -> Option<R> {
    BRIDGE.with(|slot| match slot.try_borrow_mut() {
        Ok(mut slot) => slot.as_mut().map(action),
        Err(_) => None,
    })
}

/// 桥接线程上的全部状态。字段按释放的顺序排列：钩子先卸载，手柄再收回，窗口最后销毁。
struct Bridge {
    config: Config,
    engine: Engine,
    hotkeys: HotkeyTracker,
    verbose: bool,
    takeover: bool,
    /// 键 ID -> 最近一次按下的时刻
    recent: HashMap<u32, Instant>,
    /// 钩子回调攒下、还没喂给引擎的按键事件
    pending: VecDeque<(u32, bool)>,
    /// 热键在钩子回调里触发了切换，等消息循环来执行
    sync_requested: bool,
    quit_requested: bool,
    keyboards: usize,
    inbox: Receiver<Command>,
    events: Sender<BridgeEvent>,
    handle: BridgeHandle,
    /// 钩子攥在手里只是为了 drop 时自动卸载
    _hook: KeyboardHook,
    pads: Box<dyn Pads>,
    window: MessageWindow,
}

impl Bridge {
    fn create(
        options: Options,
        make_pads: &mut PadFactory,
        inbox: Receiver<Command>,
        events: Sender<BridgeEvent>,
        handle: &BridgeHandle,
    ) -> Result<(), String> {
        // 消息窗口要最先建好：键盘钩子的回调靠它的消息循环才会被调用
        let window = MessageWindow::create(Box::new(|message| {
            with_bridge(|bridge| bridge.on_message(message));
        }))?;
        raw_input::register(window.hwnd()).map_err(|error| format!("监听键盘插拔失败：{error}"))?;

        let mut pads = make_pads().map_err(|error| error.0)?;
        let bindings: Vec<PlayerBinding> = options
            .config
            .players
            .iter()
            .take(options.players)
            .cloned()
            .collect();
        pads.resize(bindings.len()).map_err(|error| error.0)?;

        // 钩子最后装：装上之前一切都准备好了，不会吞掉不该吞的按键
        let hook = KeyboardHook::install(
            Box::new(|key, down| with_bridge(|bridge| bridge.on_key(key, down)).unwrap_or(false)),
            options.include_injected,
        )?;

        let hotkeys = HotkeyTracker::new(&options.config.hotkeys);
        let keyboards = raw_input::list_keyboards().len();
        let hwnd = window.hwnd();
        let bridge = Bridge {
            config: options.config,
            engine: Engine::new(bindings),
            hotkeys,
            verbose: options.verbose,
            takeover: options.takeover,
            recent: HashMap::new(),
            pending: VecDeque::new(),
            sync_requested: false,
            quit_requested: false,
            keyboards,
            inbox,
            events,
            handle: handle.clone(),
            _hook: hook,
            pads,
            window,
        };
        BRIDGE.with(|slot| *slot.borrow_mut() = Some(bridge));
        handle.hwnd.store(hwnd as isize, Ordering::Release);
        // 叫醒一次：创建期间积压的命令马上处理，不用等到有人按键
        window::wake(hwnd as isize);
        with_bridge(|bridge| bridge.announce());
        Ok(())
    }

    fn announce(&mut self) {
        self.handle.takeover.store(self.takeover, Ordering::Release);
        let players = self.engine.len();
        self.log(format!(
            "KeyBridge 已启动：玩家 {players} 个，已连接键盘 {} 个。",
            self.keyboards
        ));
        let bindings = describe(&self.active_config());
        self.log(bindings);
        let status = self.takeover_text();
        self.log(status);
        self.emit_state();
    }

    fn finish(&mut self) {
        self.takeover = false;
        self.handle.takeover.store(false, Ordering::Release);
        self.handle.hwnd.store(0, Ordering::Release);
        self.window.set_timer(FADE_TIMER, 0);
        self.log("桥接已停止，键盘恢复正常。");
    }

    // ---- 钩子回调 ----

    fn on_key(&mut self, key: u32, down: bool) -> bool {
        // 热键在这里直接生效，不经过消息循环：即使循环出了问题，Ctrl+Alt+F12 也能恢复键盘。
        let fired = match self.hotkeys.feed(key, down) {
            Some(HotkeyKind::Toggle) => {
                self.takeover = !self.takeover;
                self.handle.takeover.store(self.takeover, Ordering::Release);
                self.sync_requested = true;
                true
            }
            Some(HotkeyKind::Quit) => {
                self.takeover = false;
                self.handle.takeover.store(false, Ordering::Release);
                self.quit_requested = true;
                true
            }
            None => false,
        };
        if self.takeover {
            self.pending.push_back((key, down));
        }
        self.window.wake();
        // 触发热键的那一下不外传：比如暂停接管时按的 F12 不会漏给别的程序
        self.takeover || fired
    }

    // ---- 消息循环 ----

    fn on_message(&mut self, message: WindowMessage) {
        match message {
            WindowMessage::Wake => self.on_wake(),
            WindowMessage::DeviceChange { arrived } => self.on_device_change(arrived),
            WindowMessage::Timer => self.emit_state(),
        }
    }

    fn on_wake(&mut self) {
        // 先把钩子回调攒下的按键喂给引擎
        while let Some((key, down)) = self.pending.pop_front() {
            self.feed_key(key, down);
        }
        if self.sync_requested {
            self.sync_requested = false;
            self.sync();
        }
        while let Ok(command) = self.inbox.try_recv() {
            self.apply(command);
        }
        if self.quit_requested {
            self.quit_requested = false;
            self.window.close();
            return;
        }
        self.emit_state();
    }

    fn feed_key(&mut self, key: u32, down: bool) {
        if self.verbose {
            let name = key_name(key);
            self.log(if down {
                format!("  {name} 按下")
            } else {
                format!("  {name} 抬起")
            });
        }
        if down {
            self.recent.insert(key, Instant::now());
        }
        for (player, state) in self.engine.feed(key, down) {
            self.pads.apply(player, &state);
        }
    }

    fn apply(&mut self, command: Command) {
        match command {
            Command::SetTakeover(value) => {
                self.takeover = value;
                self.handle.takeover.store(value, Ordering::Release);
                self.sync();
            }
            Command::SetVerbose(value) => {
                self.verbose = value;
                self.log(if value {
                    "详细日志已开启"
                } else {
                    "详细日志已关闭"
                });
            }
            Command::ApplyConfig(config, players) => self.apply_config(config, players),
            Command::Quit => self.quit_requested = true,
        }
    }

    fn sync(&mut self) {
        for (player, state) in self.engine.release_all() {
            self.pads.apply(player, &state);
        }
        self.recent.clear();
        let status = self.takeover_text();
        self.log(status);
    }

    fn apply_config(&mut self, config: Config, players: usize) {
        // 先让旧引擎把复位信号发给还存在的手柄，再增减手柄，否则减少玩家时会发给已经删掉的手柄
        for (player, state) in self.engine.release_all() {
            self.pads.apply(player, &state);
        }
        let bindings: Vec<PlayerBinding> = config.players.iter().take(players).cloned().collect();
        if let Err(error) = self.pads.resize(bindings.len()) {
            self.log(format!("设置没有生效：{error}")); // 原来的配置继续用
            return;
        }
        self.hotkeys = HotkeyTracker::new(&config.hotkeys);
        self.engine = Engine::new(bindings);
        self.config = config;
        self.recent.clear();
        let players = self.engine.len();
        self.log(format!(
            "设置已生效：玩家 {players} 个。正在运行的游戏可能需要重进才会认出手柄。"
        ));
        if self.verbose {
            let bindings = describe(&self.active_config());
            self.log(bindings);
        }
    }

    fn on_device_change(&mut self, arrived: bool) {
        let before = self.keyboards;
        self.keyboards = raw_input::list_keyboards().len();
        if arrived {
            // 刚注册通知时，系统会把现有的每个键盘都报一遍「接入」；数量没变就不用声张
            if self.keyboards != before {
                self.log(format!("检测到键盘接入，当前键盘 {} 个。", self.keyboards));
            }
        } else {
            // 键盘拔出后它按着的键再也等不到抬起，干脆全部松开
            self.log("检测到键盘拔出，已松开全部虚拟按键。");
            for (player, state) in self.engine.release_all() {
                self.pads.apply(player, &state);
            }
            self.recent.clear();
        }
        self.emit_state();
    }

    // ---- 给界面的状态 ----

    fn emit_state(&mut self) {
        let now = Instant::now();
        self.recent
            .retain(|_key, seen| now.saturating_duration_since(*seen) < RECENT_SECONDS);
        let snapshot = Snapshot {
            takeover: self.takeover,
            verbose: self.verbose,
            players: self.players_view(now),
            keyboards: self.keyboards,
            hotkeys: self.hotkey_labels(),
        };
        self.arm_fade_timer(now);
        let _ = self.events.send(BridgeEvent::State(snapshot));
    }

    fn players_view(&self, now: Instant) -> Vec<PlayerView> {
        (0..self.engine.len())
            .map(|player| {
                let pressed = self.engine.pressed_keys(player);
                let recent: Vec<String> = self
                    .recent
                    .iter()
                    .filter_map(|(key, seen)| {
                        // 刚按过、现在没按着的键，对应的功能
                        let fresh = now.saturating_duration_since(*seen) < RECENT_SECONDS;
                        let pressed = pressed.contains(key);
                        (fresh && !pressed)
                            .then(|| self.engine.target_of(player, *key))
                            .flatten()
                            .map(str::to_string)
                    })
                    .collect();
                PlayerView {
                    name: self.engine.player(player).name.clone(),
                    state: self.engine.state(player),
                    held: pressed.iter().copied().map(key_name).collect(),
                    recent,
                }
            })
            .collect()
    }

    fn hotkey_labels(&self) -> Vec<(String, String)> {
        vec![
            (
                "toggle".to_string(),
                self.config.hotkeys.toggle.label.clone(),
            ),
            ("quit".to_string(), self.config.hotkeys.quit.label.clone()),
        ]
    }

    /// 最近一次按下之后再过 [`RECENT_SECONDS`]，「刚按过」的高亮就该褪色了：
    /// 到点让窗口发一条定时器消息，消息循环会再推一次状态，中间不需要有人按键。
    fn arm_fade_timer(&self, now: Instant) {
        match self.recent.values().max() {
            Some(seen) => {
                let remaining = RECENT_SECONDS.saturating_sub(now.saturating_duration_since(*seen));
                self.window
                    .set_timer(FADE_TIMER, remaining.as_millis() as u32 + 1);
            }
            None => self.window.set_timer(FADE_TIMER, 0),
        }
    }

    fn takeover_text(&self) -> &'static str {
        if self.takeover {
            "接管已开启：所有键盘按键被屏蔽，只有热键有效。"
        } else {
            "接管已暂停：键盘恢复正常打字。"
        }
    }

    /// 只有启用的那些玩家的配置，用来打印键位表。
    fn active_config(&self) -> Config {
        let players = self.engine.len();
        Config {
            players: self.config.players.iter().take(players).cloned().collect(),
            hotkeys: self.config.hotkeys.clone(),
            active_players: players,
        }
    }

    fn log(&mut self, text: impl Into<String>) {
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_millis() as u64)
            .unwrap_or(0);
        let _ = self.events.send(BridgeEvent::Log(LogLine {
            at_ms,
            text: text.into(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_config;
    use crate::win::inject;
    use crate::win::vigem::RecordPads;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::RecvTimeoutError;

    struct Running {
        handle: BridgeHandle,
        events: Receiver<BridgeEvent>,
        created: Arc<AtomicUsize>,
    }

    fn options(players: usize) -> Options {
        Options {
            config: default_config(),
            players,
            verbose: false,
            takeover: false,
            include_injected: false,
        }
    }

    /// 用记录用的假手柄启动一个真实的桥接线程（装了真实的键盘钩子）。
    fn start_recorded(options: Options) -> Running {
        let pads = RecordPads::new();
        let created = pads.created.clone();
        let (handle, events) = start(
            options,
            Box::new(move || -> Result<Box<dyn Pads>, PadError> { Ok(Box::new(pads.clone())) }),
        );
        Running {
            handle,
            events,
            created,
        }
    }

    /// 一直读到出现满足 `ready` 的状态快照为止。桥接停下或超时都算失败。
    fn wait_for(running: &Running, what: &str, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "等不到：{what}");
            match running
                .events
                .recv_timeout(remaining.min(Duration::from_millis(500)))
            {
                Ok(BridgeEvent::State(snapshot)) if ready(&snapshot) => return snapshot,
                Ok(BridgeEvent::Stopped { error }) => {
                    panic!("桥接提前停了：{error:?}（在等：{what}）")
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => panic!("桥接的事件通道断了（在等：{what}）"),
            }
        }
    }

    /// 等桥接线程结束，返回它报告的原因。
    fn wait_stopped(running: &Running) -> Option<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "桥接线程没有停下来");
            match running.events.recv_timeout(remaining) {
                Ok(BridgeEvent::Stopped { error }) => {
                    while running.handle.is_running()
                        && !deadline.saturating_duration_since(Instant::now()).is_zero()
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    return error;
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => panic!("桥接的事件通道断了"),
            }
        }
    }

    #[test]
    fn commands_are_applied_in_the_message_loop() {
        let running = start_recorded(options(2));
        let first = wait_for(&running, "两个玩家上线", |snapshot| {
            snapshot.players.len() == 2
        });
        assert!(!first.takeover);
        assert_eq!(first.players.len(), 2);
        assert!(!running.handle.takeover());

        assert!(running.handle.post(Command::SetTakeover(false)));
        assert!(running.handle.post(Command::SetVerbose(true)));
        wait_for(&running, "详细日志打开", |snapshot| snapshot.verbose);

        assert!(running
            .handle
            .post(Command::ApplyConfig(default_config(), 3)));
        let three = wait_for(&running, "玩家变成 3 个", |snapshot| {
            snapshot.players.len() == 3
        });
        assert_eq!(three.players[2].name, "P3");
        assert_eq!(running.created.load(Ordering::SeqCst), 3);

        assert!(running
            .handle
            .post(Command::ApplyConfig(default_config(), 1)));
        wait_for(&running, "玩家变成 1 个", |snapshot| {
            snapshot.players.len() == 1
        });

        assert!(running.handle.post(Command::Quit));
        assert_eq!(wait_stopped(&running), None);
        assert!(!running.handle.is_running());
        assert!(!running.handle.post(Command::Quit)); // 退出后不再接收命令
    }

    #[test]
    fn takeover_can_be_switched_on_and_off() {
        let running = start_recorded(options(1));
        wait_for(&running, "启动时没有接管", |snapshot| {
            !snapshot.takeover
        });
        running.handle.post(Command::SetTakeover(true));
        let on = wait_for(&running, "接管打开", |snapshot| snapshot.takeover);
        assert!(running.handle.takeover());
        assert_eq!(
            on.hotkeys,
            vec![
                ("toggle".to_string(), "Ctrl+Alt+F12".to_string()),
                ("quit".to_string(), "Ctrl+Alt+F11".to_string())
            ]
        );
        running.handle.post(Command::SetTakeover(false));
        wait_for(&running, "接管关闭", |snapshot| !snapshot.takeover);
        assert!(!running.handle.takeover());
        running.handle.post(Command::Quit);
        assert_eq!(wait_stopped(&running), None);
    }

    #[test]
    fn a_driver_failure_is_reported_and_the_thread_ends() {
        let hint = "创建虚拟手柄失败：请确认已安装 ViGEmBus 驱动";
        let (handle, events) = start(
            options(2),
            Box::new(|| -> Result<Box<dyn Pads>, PadError> { Err(PadError(hint.to_string())) }),
        );
        let running = Running {
            handle,
            events,
            created: Arc::default(),
        };
        assert_eq!(wait_stopped(&running), Some(hint.to_string()));
        assert!(!running.handle.is_running());
        assert!(!running.handle.takeover());
        assert!(!running.handle.post(Command::Quit));
    }

    #[test]
    fn injected_keys_reach_the_engine_and_the_hotkey_recovers_the_keyboard() {
        // 这个测试会真的接管键盘：留一个硬看门狗，出问题时进程到点直接结束，键盘自然恢复
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(30));
            std::process::exit(3);
        });
        // 它的钩子会屏蔽注入的按键，同一时刻只能有一个这样的测试
        let _serial = inject::serial();
        let mut options = options(1);
        options.takeover = true;
        options.include_injected = true;
        let running = start_recorded(options);
        let on = wait_for(&running, "启动时就接管", |snapshot| snapshot.takeover);
        assert_eq!(on.players[0].state.ly, 0.0);

        // 按扫描码注入 W（0x11）
        if !inject::key(0x57, 0x11, true) {
            running.handle.post(Command::Quit);
            wait_stopped(&running);
            eprintln!("跳过：这个环境不让注入输入（比如没有交互式桌面）");
            return;
        }
        let pressed = wait_for(&running, "W 按下后左摇杆朝上", |snapshot| {
            snapshot.players[0].state.ly == 1.0
        });
        assert_eq!(pressed.players[0].held, vec!["W"]);
        assert!(inject::key(0x57, 0x11, false));
        let released = wait_for(&running, "W 抬起", |snapshot| {
            snapshot.players[0].held.is_empty()
        });
        assert_eq!(released.players[0].state.ly, 0.0);
        assert_eq!(released.players[0].recent, vec!["LS_UP"]);
        // 一秒半后「刚按过」的高亮自己褪掉，中间不需要再有按键
        wait_for(&running, "高亮按时褪色", |snapshot| {
            snapshot.players[0].recent.is_empty()
        });

        // Ctrl+Alt+F12 在钩子里直接暂停接管，键盘立刻恢复
        assert!(inject::key(0xA2, 0x1D, true));
        assert!(inject::key(0xA4, 0x38, true));
        assert!(inject::key(0x7B, 0x58, true));
        let paused = wait_for(&running, "热键暂停接管", |snapshot| {
            !snapshot.takeover
        });
        assert!(!running.handle.takeover());
        assert!(paused.players[0].held.is_empty());
        assert!(inject::key(0x7B, 0x58, false));
        assert!(inject::key(0xA4, 0x38, false));
        assert!(inject::key(0xA2, 0x1D, false));

        running.handle.post(Command::Quit);
        assert_eq!(wait_stopped(&running), None);
    }
}
