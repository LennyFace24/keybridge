//! 以管理员权限重新启动自己；另外是调用系统打开链接。
//!
//! 钩子只对权限不高于自己的窗口生效：游戏如果以管理员运行，普通权限的键盘钩子收不到它的按键。
//! 所以启动时发现没有管理员权限，就请求一次提权。

use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[link(name = "shell32")]
extern "system" {
    fn IsUserAnAdmin() -> i32;
    fn ShellExecuteW(
        hwnd: *mut c_void,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> *mut c_void;
}

/// 正常显示窗口
const SW_SHOWNORMAL: i32 = 1;
/// ShellExecute 返回值不超过 32 表示失败
const SE_MAX_ERROR: usize = 32;

/// 当前进程有没有管理员权限。
pub fn is_admin() -> bool {
    // SAFETY: 纯查询，没有参数。
    unsafe { IsUserAnAdmin() != 0 }
}

/// 用管理员权限启动 `program args`，系统会弹出确认框。
///
/// 返回 false 表示用户拒绝了提权，或者启动失败。
pub fn run_elevated(program: &Path, args: &[OsString]) -> bool {
    let file: Vec<u16> = program.as_os_str().encode_wide().chain(Some(0)).collect();
    let parameters = command_line(args);
    shell_execute("runas", &file, parameters.as_ptr())
}

/// 用系统默认的程序打开一个链接，比如驱动的下载页。
pub fn open_url(url: &str) -> bool {
    let file: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    shell_execute("open", &file, std::ptr::null())
}

/// ShellExecuteW 的薄封装：`operation` 是动词（runas、open），`parameters` 为空指针表示没有参数。
fn shell_execute(operation: &str, file: &[u16], parameters: *const u16) -> bool {
    let operation: Vec<u16> = operation.encode_utf16().chain(Some(0)).collect();
    // SAFETY: 所有字符串都以 0 结尾，缓冲区在调用期间一直有效。
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters,
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    (result as usize) > SE_MAX_ERROR
}

/// 把参数拼成一条命令行，每个参数都按 Windows 命令行的规则加引号和转义。
fn command_line(args: &[OsString]) -> Vec<u16> {
    let mut line = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            line.push(u16::from(b' '));
        }
        quote(arg.as_os_str(), &mut line);
    }
    line.push(0);
    line
}

/// 给一个参数加上双引号。规则来自 Windows 解析命令行的写法：
/// 引号前的反斜杠要翻倍，引号本身前面加一个反斜杠，结尾的反斜杠（在收尾引号前）也要翻倍。
fn quote(arg: &OsStr, out: &mut Vec<u16>) {
    out.push(u16::from(b'"'));
    let mut backslashes = 0usize;
    for unit in arg.encode_wide() {
        if unit == u16::from(b'\\') {
            backslashes += 1;
            continue;
        }
        if unit == u16::from(b'"') {
            backslashes *= 2;
        }
        repeat(out, b'\\', backslashes);
        backslashes = 0;
        if unit == u16::from(b'"') {
            out.push(u16::from(b'\\'));
        }
        out.push(unit);
    }
    repeat(out, b'\\', backslashes * 2);
    out.push(u16::from(b'"'));
}

fn repeat(out: &mut Vec<u16>, byte: u8, count: usize) {
    for _ in 0..count {
        out.push(u16::from(byte));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(text: &str) -> OsString {
        OsString::from(text)
    }

    fn text(line: &[u16]) -> String {
        String::from_utf16_lossy(&line[..line.len() - 1]) // 去掉结尾的 0
    }

    #[test]
    fn arguments_are_quoted_and_terminated() {
        let line = command_line(&[os("--no-elevate"), os("--port"), os("80 80")]);
        assert_eq!(text(&line), "\"--no-elevate\" \"--port\" \"80 80\"");
        assert_eq!(*line.last().unwrap(), 0);
        assert_eq!(command_line(&[]), vec![0]);
    }

    #[test]
    fn quotes_and_backslashes_are_escaped() {
        let line = command_line(&[os("a\\\"b"), os("dir\\")]);
        // 引号前的反斜杠翻倍再加一个转义；结尾的反斜杠翻倍，免得和收尾引号连成转义
        assert_eq!(text(&line), r#""a\\\"b" "dir\\""#);
    }

    #[test]
    fn admin_check_does_not_crash() {
        // 是不是管理员取决于运行环境，这里只保证这个查询本身能用
        let _ = is_admin();
    }
}
