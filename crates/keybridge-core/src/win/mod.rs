//! Windows 相关的底层封装。只在 Windows 上编译。
//!
//! 每个模块只做一件事，并且都把 `unsafe` 关在模块内部，对上提供安全的接口。

pub mod dialog;
pub mod driver;
pub mod elevate;
pub mod hook;
pub mod inject;
pub mod raw_input;
pub mod single_instance;
pub mod vigem;
pub mod window;
pub mod xinput;
