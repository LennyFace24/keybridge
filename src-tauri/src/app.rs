//! 桌面程序的运行时状态，以及界面能调用的命令。
//!
//! 桥接线程的事件由 [`pump`] 转给界面：一条 Tauri 事件对应一条 [`UiEvent`]。
//! 界面只在收到事件时更新，不轮询。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use keybridge_core::bridge::{self, BridgeEvent, BridgeHandle, Command, Options, Snapshot};
use keybridge_core::config;
use keybridge_core::engine::MAX_PLAYERS;
use keybridge_core::win::single_instance;
use keybridge_core::win::vigem::{find_dll, PadBank, PadError, Pads};
use keybridge_core::win::{driver, elevate, xinput};

use crate::tray;

/// 发给界面的事件名
const EVENT: &str = "bridge";
/// 日志里最多留多少行
const LOG_LINES: usize = 200;
/// 退出时最多等桥接线程多久
const STOP_TIMEOUT: Duration = Duration::from_millis(1500);
/// 主窗口的标签
const MAIN_WINDOW: &str = "main";

/// 所有会变的状态，放在一把锁后面。
#[derive(Default)]
struct Inner {
    /// 还在跑的桥接；停了之后是 None
    handle: Option<BridgeHandle>,
    /// 桥接上一次为什么停了；在跑的时候是 None
    failure: Option<String>,
    /// 桥接发来的最新一份状态。界面刚打开时要靠它画出第一帧：
    /// 桥接只在状态变化时才发，而最早的几次发送比界面挂上监听还早
    latest: Option<Snapshot>,
    log: VecDeque<UiLog>,
    /// 默认配置叠加用户文件之后的原始 JSON；键位编辑表从它填
    raw: Value,
    players: usize,
    /// 最近一次启动桥接之前，不是我们建的手柄占了几个位置。见 [`player_limit`]
    foreign: usize,
    verbose: bool,
    /// 下一条日志的序号；界面靠它去重
    sequence: u64,
}

/// 各个线程共享的状态。`changed` 在桥接停下时叫醒等它的人。
#[derive(Default)]
pub struct Shared {
    inner: Mutex<Inner>,
    changed: Condvar,
}

/// 发给界面的事件。
#[derive(Debug, Clone, Serialize)]
pub enum UiEvent {
    State(Snapshot),
    Log(UiLog),
    Stopped { error: Option<String> },
}

/// 一条日志。`at_ms` 是 1970 年以来的毫秒数，界面负责显示成本地时间。
#[derive(Debug, Clone, Serialize)]
pub struct UiLog {
    pub seq: u64,
    pub at_ms: u64,
    pub text: String,
}

/// 界面刚打开时一次性要到的全部状态。
#[derive(Debug, Clone, Serialize)]
pub struct Bootstrap {
    pub running: bool,
    pub failure: Option<String>,
    /// 桥接发来的最新一份状态；桥接没在跑时是 None
    pub snapshot: Option<Snapshot>,
    pub log: Vec<UiLog>,
    pub raw: Value,
    pub players: usize,
    pub verbose: bool,
    pub admin: bool,
    pub driver: bool,
    pub dll: bool,
    pub download: &'static str,
    /// 现在最多能有几个虚拟手柄，玩家数最多只能设到它
    pub max_players: usize,
}

/// 起界面，把一切都接好，一直跑到用户退出。
pub fn run(notice: Option<String>) -> Result<(), String> {
    tauri::Builder::default()
        .manage(Shared::default())
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            environment,
            set_takeover,
            set_verbose,
            apply_settings,
            save_bindings,
            reset_bindings,
            restart,
            open_driver_page,
            frontend_ready,
            hide_window,
            quit,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            // 已经有一个 KeyBridge 在运行：它已经被叫到前面了，这里什么都不建
            let listener = handle.clone();
            let Some(instance) = single_instance::acquire(move || show_window(&listener))? else {
                std::process::exit(0);
            };
            app.manage(instance);

            {
                let shared = app.state::<Shared>();
                let mut inner = lock(&shared);
                load_settings(&handle, &mut inner);
                if let Some(text) = notice {
                    note(&mut inner, &handle, text);
                }
                launch(&handle, &mut inner);
            }
            tray::build(&handle)?;
            // 界面没能起来时（比如 WebView2 出了问题），到点也把窗口亮出来，别让人以为程序没启动
            let later = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                show_window(&later);
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // 关掉窗口不等于退出：程序留在托盘里，要退出走「退出」
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .map_err(|error| format!("创建主窗口失败：{error}"))?
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                stop_bridge(&app.state::<Shared>());
            }
        });
    Ok(())
}

fn lock(shared: &Shared) -> MutexGuard<'_, Inner> {
    shared
        .inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn running(inner: &Inner) -> bool {
    inner.handle.as_ref().is_some_and(BridgeHandle::is_running)
}

/// 用户配置文件：系统给每个程序准备的配置目录下的 config.json。
fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|directory| directory.join("config.json"))
        .map_err(|error| format!("找不到配置目录：{error}"))
}

/// 读用户配置。读不了（比如文件被改坏了）就先用默认配置，并把原因记进日志。
fn load_settings(app: &AppHandle, inner: &mut Inner) {
    inner.raw =
        match config_path(app).and_then(|path| config::load_raw(&path).map_err(|error| error.0)) {
            Ok(raw) => raw,
            Err(error) => {
                note(inner, app, format!("用户配置读不了，先用默认键位：{error}"));
                config::default_raw()
            }
        };
    let config = config::validate(&inner.raw).unwrap_or_else(|_| config::default_config());
    inner.players = config.active_players;
    inner.verbose = inner
        .raw
        .get("verbose")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Err(text) = fit_players(inner, app) {
        note(inner, app, text);
    }
}

/// 玩家数不能超过系统还认得下的手柄数：超了就降到上限并在日志里说明，一个位置都不剩时说明原因。
///
/// XInput 一共只认 4 个手柄，实体和虚拟加在一起算。比如插着一个实体手柄时最多只能有 3 个虚拟的，
/// 硬要建第 4 个，被挤掉的很可能是玩家的实体手柄。
/// 只在启动桥接之前调用：那一刻我们自己的虚拟手柄还不存在，连着的都是别人的，正好记下几个。
fn fit_players(inner: &mut Inner, app: &AppHandle) -> Result<(), String> {
    let free = xinput::free_slots(0);
    inner.foreign = MAX_PLAYERS.saturating_sub(free);
    if inner.players <= free {
        return Ok(());
    }
    if free == 0 {
        return Err(no_room(0));
    }
    let wanted = inner.players;
    inner.players = free;
    note(
        inner,
        app,
        format!(
            "玩家数按 {free} 个生效（设置里是 {wanted} 个）：系统最多同时认 {MAX_PLAYERS} 个手柄，实体和虚拟一起算。"
        ),
    );
    Ok(())
}

/// 现在最多能有几个虚拟手柄：XInput 的位置，减去不是我们建的那些手柄占走的。
///
/// 桥接在跑的时候，自己建的虚拟手柄也连着，得先从「已连接」里扣掉再数。
/// 桥接刚起步的那一小会儿，自己的手柄还没被系统认出来，现数的会偏多，所以不超过启动时数出来的。
fn player_limit(inner: &Inner) -> usize {
    let ours = if running(inner) { inner.players } else { 0 };
    MAX_PLAYERS
        .min(xinput::free_slots(ours))
        .min(MAX_PLAYERS - inner.foreign)
}

/// 手柄位置不够时给用户看的一句话。`max` 是现在还能有几个虚拟手柄。
fn no_room(max: usize) -> String {
    if max == 0 {
        "系统的手柄位置全被别的手柄占着（实体手柄也算）。拔掉一个再试。".to_string()
    } else {
        format!(
            "系统最多同时认 {MAX_PLAYERS} 个手柄（实体和虚拟一起算），现在玩家数最多只能设 {max} 个。"
        )
    }
}

/// 起桥接线程，再起一个线程把它的事件转给界面。
fn launch(app: &AppHandle, inner: &mut Inner) {
    // 手柄是热插的，每次启动都重新数一遍还剩几个位置
    if let Err(error) = fit_players(inner, app) {
        inner.failure = Some(error);
        return;
    }
    let config = match config::validate(&inner.raw) {
        Ok(config) => config,
        Err(error) => {
            inner.failure = Some(format!("配置不可用：{}", error.0));
            return;
        }
    };
    let (handle, events) = bridge::start(
        Options {
            config,
            players: inner.players,
            verbose: inner.verbose,
            takeover: false,
            include_injected: false,
        },
        Box::new(real_pads),
    );
    let forwarder = app.clone();
    match std::thread::Builder::new()
        .name("keybridge-events".into())
        .spawn(move || pump(forwarder, events))
    {
        Ok(_) => {
            inner.handle = Some(handle);
            inner.failure = None;
            inner.latest = None; // 新的桥接马上会发来新的状态
        }
        Err(error) => {
            // 没人转事件了：让桥接马上停下，别让它孤零零地跑着
            handle.post(Command::Quit);
            inner.failure = Some(format!("没能启动事件转发线程：{error}"));
        }
    }
}

/// 造一组真实的虚拟手柄（ViGEmBus）。在桥接线程上调用。
fn real_pads() -> Result<Box<dyn Pads>, PadError> {
    Ok(Box::new(PadBank::connect()?))
}

/// 把桥接线程的事件转给界面；日志和「为什么停了」顺便记进状态里。
fn pump(app: AppHandle, events: Receiver<BridgeEvent>) {
    let shared = app.state::<Shared>();
    while let Ok(event) = events.recv() {
        let (ui, ended) = {
            let mut inner = lock(&shared);
            match event {
                BridgeEvent::Log(line) => (
                    UiEvent::Log(record(&mut inner, line.at_ms, line.text)),
                    false,
                ),
                BridgeEvent::State(snapshot) => {
                    inner.latest = Some(snapshot.clone());
                    (UiEvent::State(snapshot), false)
                }
                BridgeEvent::Stopped { error } => {
                    inner.handle = None;
                    inner.failure = error.clone();
                    inner.latest = None;
                    (UiEvent::Stopped { error }, true)
                }
            }
        };
        // 托盘菜单里的勾和界面保持一致
        if let UiEvent::State(snapshot) = &ui {
            tray::sync(&app, snapshot.takeover);
        }
        if ended {
            shared.changed.notify_all();
        }
        let _ = app.emit(EVENT, &ui);
    }
}

/// 让桥接停下，最多等 [`STOP_TIMEOUT`]。退出程序前调用，键盘钩子和虚拟手柄都收干净。
pub fn stop_bridge(shared: &Shared) {
    let handle = {
        let inner = lock(shared);
        match &inner.handle {
            Some(handle) if handle.is_running() => handle.clone(),
            _ => return,
        }
    };
    handle.post(Command::Quit);
    let mut inner = lock(shared);
    let deadline = Instant::now() + STOP_TIMEOUT;
    while inner.handle.is_some() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let (guard, _) = shared
            .changed
            .wait_timeout(inner, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner = guard;
    }
}

/// 给一行日志编上序号，记进日志缓冲，返回要发给界面的那一行。
fn record(inner: &mut Inner, at_ms: u64, text: impl Into<String>) -> UiLog {
    inner.sequence += 1;
    let line = UiLog {
        seq: inner.sequence,
        at_ms,
        text: text.into(),
    };
    inner.log.push_back(line.clone());
    while inner.log.len() > LOG_LINES {
        inner.log.pop_front();
    }
    line
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

/// 记一条程序自己的日志，并发给界面。
fn note(inner: &mut Inner, app: &AppHandle, text: impl Into<String>) {
    let line = record(inner, now_ms(), text);
    let _ = app.emit(EVENT, UiEvent::Log(line));
}

/// 把状态里的配置交给桥接（如果它在跑），并记一条日志。
fn activate(
    inner: &mut Inner,
    app: &AppHandle,
    running_note: &str,
    stopped_note: &str,
) -> Result<(), String> {
    let Some(handle) = inner.handle.clone().filter(|handle| handle.is_running()) else {
        note(inner, app, stopped_note);
        return Ok(());
    };
    let config = config::validate(&inner.raw).map_err(|error| error.0)?;
    handle.post(Command::ApplyConfig(config, inner.players));
    note(inner, app, running_note);
    Ok(())
}

/// 把主窗口亮到最前面。任何线程都能调。
pub fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// 托盘菜单用：接管开着的就暂停，暂停的就开启。
pub fn toggle_takeover(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let inner = lock(&shared);
    if let Some(handle) = &inner.handle {
        handle.post(Command::SetTakeover(!handle.takeover()));
    }
}

/// 完全退出：先让桥接收干净，再结束进程。
pub fn quit_everything(app: &AppHandle) {
    let shared = app.state::<Shared>();
    stop_bridge(&shared);
    app.exit(0);
}

// ---- 界面能调用的命令 ----

/// 界面刚打开时调用：一次拿到全部状态。
#[tauri::command]
fn bootstrap(shared: State<'_, Shared>) -> Bootstrap {
    let inner = lock(&shared);
    Bootstrap {
        running: running(&inner),
        failure: inner.failure.clone(),
        snapshot: inner.latest.clone(),
        log: inner.log.iter().cloned().collect(),
        raw: inner.raw.clone(),
        players: inner.players,
        verbose: inner.verbose,
        admin: elevate::is_admin(),
        driver: driver::vigem_bus_installed(),
        dll: find_dll().is_some(),
        download: driver::DOWNLOAD_URL,
        max_players: player_limit(&inner),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Environment {
    pub admin: bool,
    pub driver: bool,
    pub dll: bool,
    pub max_players: usize,
}

/// 重新检查这台机器的环境（装完驱动之后用）。
#[tauri::command]
fn environment(shared: State<'_, Shared>) -> Environment {
    let max_players = player_limit(&lock(&shared));
    Environment {
        admin: elevate::is_admin(),
        driver: driver::vigem_bus_installed(),
        dll: find_dll().is_some(),
        max_players,
    }
}

/// 开启（on 为真）或暂停接管。桥接没在跑时返回 false。
#[tauri::command]
fn set_takeover(shared: State<'_, Shared>, on: bool) -> bool {
    let inner = lock(&shared);
    inner
        .handle
        .as_ref()
        .is_some_and(|handle| handle.post(Command::SetTakeover(on)))
}

#[tauri::command]
fn set_verbose(shared: State<'_, Shared>, on: bool) -> bool {
    let inner = lock(&shared);
    inner
        .handle
        .as_ref()
        .is_some_and(|handle| handle.post(Command::SetVerbose(on)))
}

/// 玩家数和日志详细程度：先存进用户配置，桥接在跑的话马上生效。
#[tauri::command]
fn apply_settings(
    app: AppHandle,
    shared: State<'_, Shared>,
    players: usize,
    verbose: bool,
) -> Result<(), String> {
    if !(1..=MAX_PLAYERS).contains(&players) {
        return Err(format!("玩家数必须是 1 到 {MAX_PLAYERS}"));
    }
    let mut inner = lock(&shared);
    let limit = player_limit(&inner);
    if players > limit {
        return Err(no_room(limit));
    }
    let path = config_path(&app)?;
    let fields = json!({ "active_players": players, "verbose": verbose });
    config::update_file(&path, fields, &[]).map_err(|error| error.0)?;
    inner.raw = config::load_raw(&path).map_err(|error| error.0)?;
    inner.players = players;
    inner.verbose = verbose;
    activate(&mut inner, &app, "设置已生效", "设置已保存，桥接启动后生效")
}

/// 保存键位。`raw` 是界面拼好的 `{players, hotkeys}`，桥接在跑的话马上生效。返回保存后的完整配置。
#[tauri::command]
fn save_bindings(app: AppHandle, shared: State<'_, Shared>, raw: Value) -> Result<Value, String> {
    if raw.get("players").is_none() || raw.get("hotkeys").is_none() {
        return Err("键位数据不完整".to_string());
    }
    let mut inner = lock(&shared);
    let mut merged = inner.raw.clone();
    config::merge(&mut merged, raw.clone());
    config::validate(&merged).map_err(|error| error.0)?;
    let path = config_path(&app)?;
    config::update_file(&path, raw, &[]).map_err(|error| error.0)?;
    inner.raw = config::load_raw(&path).map_err(|error| error.0)?;
    activate(
        &mut inner,
        &app,
        "键位已保存并生效",
        "键位已保存，桥接启动后生效",
    )?;
    Ok(inner.raw.clone())
}

/// 恢复默认键位。返回恢复后的完整配置。
#[tauri::command]
fn reset_bindings(app: AppHandle, shared: State<'_, Shared>) -> Result<Value, String> {
    let mut inner = lock(&shared);
    let path = config_path(&app)?;
    config::update_file(&path, json!({}), &["players", "hotkeys"]).map_err(|error| error.0)?;
    inner.raw = config::load_raw(&path).map_err(|error| error.0)?;
    activate(
        &mut inner,
        &app,
        "已恢复默认键位",
        "已恢复默认键位，桥接启动后生效",
    )?;
    Ok(inner.raw.clone())
}

/// 桥接停了之后重新启动。
#[tauri::command]
fn restart(app: AppHandle, shared: State<'_, Shared>) -> Result<(), String> {
    let mut inner = lock(&shared);
    if running(&inner) {
        return Ok(());
    }
    note(&mut inner, &app, "正在重新启动桥接…");
    launch(&app, &mut inner);
    match &inner.failure {
        Some(error) => Err(error.clone()),
        None => Ok(()),
    }
}

/// 打开 ViGEmBus 驱动的下载页。地址写死在这里，不接收界面传来的参数。
#[tauri::command]
fn open_driver_page() -> bool {
    elevate::open_url(driver::DOWNLOAD_URL)
}

/// 界面画好第一帧了：把窗口亮出来。
#[tauri::command]
fn frontend_ready(app: AppHandle) {
    show_window(&app);
}

#[tauri::command]
fn hide_window(app: AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.hide();
    }
}

#[tauri::command]
fn quit(app: AppHandle) {
    quit_everything(&app);
}
