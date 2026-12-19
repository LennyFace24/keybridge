//! KeyBridge 的核心：按键识别、配置、键区引擎，以及 Windows 上的键盘钩子、虚拟手柄和桥接线程。
//!
//! 这一层不依赖任何界面。纯逻辑部分（`config`、`engine`、`keymap`）不碰 Windows API，
//! 可以在任何平台上编译和测试；Windows 相关的部分在 `win` 模块和 `bridge` 里。

pub mod config;
pub mod engine;
pub mod keymap;

#[cfg(windows)]
pub mod bridge;
#[cfg(windows)]
pub mod win;
