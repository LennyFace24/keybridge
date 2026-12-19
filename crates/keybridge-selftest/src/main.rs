//! KeyBridge 自检：在这台机器上把真实的链路走一遍，报告哪一步通、哪一步不通。
//!
//! 依次检查：驱动和客户端库 → XInput → 键盘钩子和桥接 → 虚拟手柄 → 按键变成手柄输入 → 热键 → 退出后手柄收回。
//! 结束时打印一份报告；带 `--json <文件>` 时另外写一份 JSON。全部通过退出码为 0，有一步不通为 1，
//! 卡死被看门狗结束为 2。
//!
//! 它会短暂接管键盘（几秒钟），期间请不要打字。

#[cfg(windows)]
mod runner;

fn main() {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        std::process::exit(runner::run(args));
    }
    #[cfg(not(windows))]
    {
        eprintln!("keybridge-selftest 只支持 Windows。");
    }
}
