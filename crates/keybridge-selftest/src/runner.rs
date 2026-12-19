//! 自检的实现，见 main.rs 开头的说明。

use std::fmt;
use std::io::Write;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde::Serialize;
use windows_sys::Win32::System::Console::SetConsoleOutputCP;

use keybridge_core::bridge::{self, BridgeEvent, BridgeHandle, Command, Options, Snapshot};
use keybridge_core::config::default_config;
use keybridge_core::engine::PadState;
use keybridge_core::win::driver;
use keybridge_core::win::elevate;
use keybridge_core::win::inject;
use keybridge_core::win::raw_input;
use keybridge_core::win::vigem::{self, PadBank, PadError, Pads};
use keybridge_core::win::xinput::{self, XInput, XInputGamepad};

/// 出问题时整个进程最多活这么久：到点直接结束，键盘随之恢复
const WATCHDOG: Duration = Duration::from_secs(40);
/// XInput 认为摇杆「推到位」的读数
const STICK_PUSHED: i16 = 30_000;
/// XInput 的 A 键
const XINPUT_A: u16 = 0x1000;
/// 默认键位里要用的键的扫描码：W、空格（1 号玩家），I（2 号玩家），左 Ctrl、左 Alt、F12（热键）
const W: u16 = 0x11;
const SPACE: u16 = 0x39;
const I: u16 = 0x17;
const CTRL: u16 = 0x1D;
const ALT: u16 = 0x38;
const F12: u16 = 0x58;

pub fn run(args: Vec<String>) -> i32 {
    std::thread::spawn(|| {
        std::thread::sleep(WATCHDOG);
        eprintln!("自检超时，强制结束。");
        std::process::exit(2);
    });
    // 让控制台按 UTF-8 显示中文
    // SAFETY: 只改本进程自己控制台的代码页。
    unsafe { SetConsoleOutputCP(65001) };

    let mut report = Report::default();
    checks(&mut report);
    print!("{report}");
    if let Some(path) = json_path(&args) {
        match write_json(&report, Path::new(&path)) {
            Ok(()) => println!("报告已写入 {path}"),
            Err(error) => println!("报告没有写进去：{error}"),
        }
    }
    i32::from(report.failed())
}

/// `--json <文件>` 里的文件。
fn json_path(args: &[String]) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == "--json")
        .map(|pair| pair[1].clone())
}

fn write_json(report: &Report, path: &Path) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(report).expect("报告一定能转成 JSON");
    text.push('\n');
    let mut file = std::fs::File::create(path)?;
    file.write_all(text.as_bytes())
}

fn checks(report: &mut Report) {
    report.info(
        "运行权限",
        if elevate::is_admin() {
            "管理员"
        } else {
            "普通权限（自检用不着管理员权限）"
        },
    );
    let installed = driver::vigem_bus_installed();
    let dll = vigem::find_dll();
    report.check("ViGEmBus 驱动", installed, || {
        if installed {
            "已安装".to_string()
        } else {
            format!("没有安装，请先装：{}", driver::DOWNLOAD_URL)
        }
    });
    report.check("客户端库 ViGEmClient.dll", dll.is_some(), || match &dll {
        Some(path) => format!("找到 {}", path.display()),
        None => "找不到，它应该和本程序放在一起".to_string(),
    });
    let xinput = XInput::load();
    let baseline = xinput.as_ref().map(XInput::connected).unwrap_or_default();
    report.check("XInput", xinput.is_ok(), || match &xinput {
        Ok(_) => format!("能读到手柄状态，当前连着的手柄：{baseline:?}"),
        Err(error) => format!("加载失败：{error}"),
    });
    report.info(
        "键盘",
        format!("当前连着 {} 个", raw_input::list_keyboards().len()),
    );
    if report.failed() {
        report.skip("后面的检查", "驱动、客户端库或 XInput 有一项不通，没法继续");
        return;
    }
    // 自检要建两个虚拟手柄；XInput 的位置不够时硬建，会把别的手柄挤掉
    let free = xinput::free_slots(0);
    if free < 2 {
        report.skip(
            "后面的检查",
            format!("系统只剩 {free} 个手柄位置，不够自检用的两个虚拟手柄；拔掉一个实体手柄再试"),
        );
        return;
    }
    let Ok(xinput) = xinput else {
        return;
    };

    let (handle, events) = bridge::start(
        Options {
            config: default_config(),
            players: 2,
            verbose: false,
            takeover: true,
            include_injected: true,
        },
        Box::new(|| -> Result<Box<dyn Pads>, PadError> { Ok(Box::new(PadBank::connect()?)) }),
    );
    let mut session = Session {
        report,
        handle: &handle,
        events: &events,
        xinput: &xinput,
        baseline,
        fresh: Vec::new(),
        ended: false,
    };
    session.start();
    session.walk_through();
    session.finish();
}

/// 一次自检的全过程。按顺序检查，哪一步不通就不再往下走，但总会把桥接停掉。
struct Session<'a> {
    report: &'a mut Report,
    handle: &'a BridgeHandle,
    events: &'a Receiver<BridgeEvent>,
    xinput: &'a XInput,
    /// 开始之前就连着的手柄，它们不是我们造出来的
    baseline: Vec<u32>,
    /// 我们造出来的手柄占的 XInput 编号
    fresh: Vec<u32>,
    /// 桥接线程是不是已经停了
    ended: bool,
}

impl Session<'_> {
    /// 等桥接启动，认出新建的手柄占了哪几个 XInput 编号。
    fn start(&mut self) {
        if self
            .bridge("键盘钩子和桥接", |snapshot| {
                snapshot.players.len() == 2
            })
            .is_none()
        {
            return;
        }
        self.report
            .pass("键盘钩子和桥接", "已接管键盘，建好了 2 个玩家的手柄");
        let (connected, enough) = poll(
            Duration::from_secs(5),
            || self.xinput.connected(),
            |now| now.len() >= self.baseline.len() + 2,
        );
        self.fresh = connected
            .iter()
            .copied()
            .filter(|slot| !self.baseline.contains(slot))
            .collect();
        self.report.check("虚拟手柄", enough, || {
            if enough {
                format!("系统里多出了 {:?} 号手柄", self.fresh)
            } else {
                format!(
                    "5 秒内只多出 {:?} 号手柄，不够两个（开始之前连着 {:?}）",
                    self.fresh, self.baseline
                )
            }
        });
    }

    fn walk_through(&mut self) {
        if self.fresh.len() < 2 {
            return;
        }
        if !self.press(W) {
            self.report.skip(
                "按键到手柄",
                "这个环境不让注入输入（比如没有交互式桌面），后面的检查没法做",
            );
            return;
        }
        if self
            .bridge("按住 W 后左摇杆朝上", |snapshot| {
                snapshot.players[0].state.ly == 1.0
            })
            .is_none()
        {
            return;
        }
        if !self.xinput("XInput 读到 1 号玩家的左摇杆", |pads| {
            pads.iter().any(|pad| pad.thumb_ly > STICK_PUSHED)
        }) {
            return;
        }
        self.press(I);
        if self
            .bridge("按住 I 后 2 号玩家的左摇杆朝上", |snapshot| {
                snapshot.players[1].state.ly == 1.0
            })
            .is_none()
        {
            return;
        }
        if !self.xinput("两个玩家的手柄同时在动", |pads| {
            pads.iter()
                .filter(|pad| pad.thumb_ly > STICK_PUSHED)
                .count()
                >= 2
        }) {
            return;
        }
        self.press(SPACE);
        if self
            .bridge("按住空格后按下 A 键", |snapshot| {
                snapshot.players[0]
                    .state
                    .buttons
                    .iter()
                    .any(|button| *button == "A")
            })
            .is_none()
        {
            return;
        }
        if !self.xinput("XInput 读到 A 键", |pads| {
            pads.iter().any(|pad| pad.buttons & XINPUT_A != 0)
        }) {
            return;
        }
        for scan in [W, I, SPACE] {
            self.release(scan);
        }
        if self
            .bridge("全部松开后回到中位", |snapshot| {
                snapshot
                    .players
                    .iter()
                    .all(|player| player.state == PadState::default())
            })
            .is_none()
        {
            return;
        }
        if !self.xinput("XInput 读到全部回中", |pads| {
            pads.iter().all(|pad| pad.thumb_ly == 0 && pad.buttons == 0)
        }) {
            return;
        }
        for scan in [CTRL, ALT, F12] {
            self.press(scan);
        }
        if self
            .bridge("Ctrl+Alt+F12 暂停接管", |snapshot| !snapshot.takeover)
            .is_none()
        {
            return;
        }
        for scan in [F12, ALT, CTRL] {
            self.release(scan);
        }
        self.handle.post(Command::SetTakeover(true));
        if self
            .bridge("重新开启接管", |snapshot| snapshot.takeover)
            .is_none()
        {
            return;
        }
        self.report
            .pass("热键", "Ctrl+Alt+F12 暂停了接管，也能重新开启");
    }

    /// 退出，并确认手柄收回了。
    fn finish(&mut self) {
        self.handle.post(Command::Quit);
        if !self.ended {
            match next_stopped(self.events, Duration::from_secs(10)) {
                Stopped::Cleanly => self.report.pass("退出", "桥接正常停下，键盘钩子已卸掉"),
                Stopped::With(error) => self
                    .report
                    .fail("退出", format!("桥接停下了，但报告了问题：{error}")),
                Stopped::Never => self.report.fail("退出", "10 秒内没有停下来"),
            }
            self.ended = true;
        }
        let (_, gone) = poll(
            Duration::from_secs(5),
            || self.xinput.connected(),
            |now| *now == self.baseline,
        );
        self.report.check("虚拟手柄收回", gone, || {
            format!(
                "XInput 现在连着的手柄：{:?}，开始之前是 {:?}",
                self.xinput.connected(),
                self.baseline
            )
        });
    }

    /// 按扫描码注入一个「按下」，返回系统收没收下。
    fn press(&self, scan: u16) -> bool {
        inject::key(0, scan, true)
    }

    fn release(&self, scan: u16) -> bool {
        inject::key(0, scan, false)
    }

    /// 等桥接进入满足 `ready` 的状态。等不到（超时，或者桥接停了）就记一条失败，返回 None。
    fn bridge(
        &mut self,
        what: &'static str,
        ready: impl Fn(&Snapshot) -> bool,
    ) -> Option<Snapshot> {
        match next_state(self.events, Duration::from_secs(10), ready) {
            Ok(snapshot) => Some(snapshot),
            Err(Aborted::Timeout) => {
                self.report.fail(what, "10 秒内没有等到");
                None
            }
            Err(Aborted::Stopped(reason)) => {
                self.ended = true;
                self.report.fail(what, format!("桥接停了：{reason}"));
                None
            }
        }
    }

    /// 反复读新建的那几个手柄，直到 `done` 满意为止（最多 3 秒），记下通过还是失败。
    fn xinput(&mut self, what: &'static str, done: impl Fn(&[XInputGamepad]) -> bool) -> bool {
        let (pads, ok) = poll(
            Duration::from_secs(3),
            || self.read_fresh(),
            |pads| done(pads),
        );
        self.report
            .check(what, ok, || format!("读到的手柄状态：{pads:?}"));
        ok
    }

    fn read_fresh(&self) -> Vec<XInputGamepad> {
        self.fresh
            .iter()
            .filter_map(|slot| self.xinput.state(*slot))
            .collect()
    }
}

enum Aborted {
    Timeout,
    Stopped(String),
}

/// 一直读到出现满足 `ready` 的状态快照为止。桥接停下或超时都算失败。
fn next_state(
    events: &Receiver<BridgeEvent>,
    timeout: Duration,
    ready: impl Fn(&Snapshot) -> bool,
) -> Result<Snapshot, Aborted> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Aborted::Timeout);
        }
        match events.recv_timeout(remaining) {
            Ok(BridgeEvent::State(snapshot)) if ready(&snapshot) => return Ok(snapshot),
            Ok(BridgeEvent::State(_)) | Ok(BridgeEvent::Log(_)) => {}
            Ok(BridgeEvent::Stopped { error }) => {
                return Err(Aborted::Stopped(
                    error.unwrap_or_else(|| "没有说明原因".to_string()),
                ))
            }
            Err(_) => return Err(Aborted::Stopped("事件通道断了".to_string())),
        }
    }
}

enum Stopped {
    Cleanly,
    With(String),
    /// 等到最后也没停
    Never,
}

/// 等桥接停下（中途的状态和日志直接跳过）。
fn next_stopped(events: &Receiver<BridgeEvent>, timeout: Duration) -> Stopped {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Stopped::Never;
        }
        match events.recv_timeout(remaining) {
            Ok(BridgeEvent::Stopped { error: None }) => return Stopped::Cleanly,
            Ok(BridgeEvent::Stopped { error: Some(error) }) => return Stopped::With(error),
            Ok(_) => {}
            Err(_) => return Stopped::With("事件通道断了".to_string()),
        }
    }
}

/// 每 20 毫秒探测一次，直到 `done` 对结果满意或者超时。返回最后一次的结果和满不满意。
fn poll<T>(
    timeout: Duration,
    mut probe: impl FnMut() -> T,
    done: impl Fn(&T) -> bool,
) -> (T, bool) {
    let deadline = Instant::now() + timeout;
    let mut value = probe();
    while !done(&value) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        value = probe();
    }
    let satisfied = done(&value);
    (value, satisfied)
}

#[derive(Serialize)]
struct Report {
    checks: Vec<Check>,
}

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: Status,
    detail: String,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pass,
    Fail,
    Skipped,
    Info,
}

impl Status {
    fn mark(self) -> &'static str {
        match self {
            Status::Pass => "通过",
            Status::Fail => "失败",
            Status::Skipped => "跳过",
            Status::Info => "信息",
        }
    }
}

impl Report {
    fn add(&mut self, name: &'static str, status: Status, detail: impl Into<String>) {
        self.checks.push(Check {
            name,
            status,
            detail: detail.into(),
        });
    }

    fn info(&mut self, name: &'static str, detail: impl Into<String>) {
        self.add(name, Status::Info, detail);
    }

    fn pass(&mut self, name: &'static str, detail: impl Into<String>) {
        self.add(name, Status::Pass, detail);
    }

    fn fail(&mut self, name: &'static str, detail: impl Into<String>) {
        self.add(name, Status::Fail, detail);
    }

    fn skip(&mut self, name: &'static str, detail: impl Into<String>) {
        self.add(name, Status::Skipped, detail);
    }

    /// 一项检查的结果：`ok` 为真是通过，为假是失败。
    fn check(&mut self, name: &'static str, ok: bool, detail: impl Fn() -> String) {
        let status = if ok { Status::Pass } else { Status::Fail };
        self.add(name, status, detail());
    }

    fn failed(&self) -> bool {
        self.checks.iter().any(|check| check.status == Status::Fail)
    }
}

impl Default for Report {
    fn default() -> Report {
        Report { checks: Vec::new() }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "KeyBridge 自检")?;
        for check in &self.checks {
            writeln!(
                f,
                "  [{}] {}：{}",
                check.status.mark(),
                check.name,
                check.detail
            )?;
        }
        let failed = self
            .checks
            .iter()
            .filter(|check| check.status == Status::Fail)
            .count();
        if failed == 0 {
            writeln!(f, "结果：全部通过")
        } else {
            writeln!(f, "结果：有 {failed} 项没有通过")
        }
    }
}
