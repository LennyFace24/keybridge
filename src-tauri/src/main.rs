//! KeyBridge 桌面版入口。
//!
//! 界面框架起来之前要先做两件事，顺序不能反：
//!
//! - 单实例：已经有一个 KeyBridge 在运行时，新启动的只把它叫到前面，自己退出。
//! - 提权：键盘钩子只对权限不高于自己的窗口生效，而游戏常以管理员运行，所以默认请求管理员权限。
//!   提权后起来的新进程要重新走一遍启动流程，所以旧进程不能先去登记单实例。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod tray;

use std::ffi::{OsStr, OsString};

use keybridge_core::win::{dialog, elevate, single_instance};

/// 带着它启动表示不再请求管理员权限（提权后的新进程会带上）
const NO_ELEVATE: &str = "--no-elevate";

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Err(error) = start(&args) {
        dialog::error(&format!("KeyBridge 启动失败：{error}"));
    }
}

fn start(args: &[OsString]) -> Result<(), String> {
    // 已经有一个在运行：它已经被叫到前面了，这里什么都不用做
    if single_instance::show_existing() {
        return Ok(());
    }
    let notice = if wants_elevation(args) {
        let program =
            std::env::current_exe().map_err(|error| format!("找不到自己的程序文件：{error}"))?;
        let mut forwarded: Vec<OsString> = vec![NO_ELEVATE.into()];
        forwarded.extend_from_slice(args);
        if elevate::run_elevated(&program, &forwarded) {
            return Ok(()); // 提权后的新进程接手
        }
        Some("未获得管理员权限，以普通权限继续：以管理员运行的游戏会收不到按键。".to_string())
    } else {
        None
    };
    app::run(notice)
}

/// 要不要请求管理员权限：调用方没说不提权，而且现在还没有。
fn wants_elevation(args: &[OsString]) -> bool {
    !args
        .iter()
        .any(|arg| arg.as_os_str() == OsStr::new(NO_ELEVATE))
        && !elevate::is_admin()
}
