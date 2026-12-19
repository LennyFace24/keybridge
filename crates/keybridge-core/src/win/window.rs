//! 消息窗口：一个看不见的窗口，专门用来收消息。
//!
//! 键盘钩子的回调只在这个线程取消息时才被系统调用，所以桥接线程需要一个消息循环；
//! Raw Input 的键盘插拔通知、别的线程发来的唤醒消息和定时器消息也都发给这个窗口。

use std::cell::RefCell;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer, TranslateMessage, MSG,
    WNDCLASSEXW, WNDPROC,
};

/// 唤醒消息：别的线程有事要交给这个线程处理时发它
pub const WM_WAKE: u32 = 0x8001;
/// 「刚按过」的高亮到点褪色，用的定时器编号
pub const FADE_TIMER: usize = 1;

/// 传给 CreateWindowExW 的父窗口：建出来的是只收消息、不显示的窗口
const HWND_MESSAGE: HWND = -3isize as HWND;
const WM_DESTROY: u32 = 0x0002;
const WM_QUIT: u32 = 0x0012;
const WM_CLOSE: u32 = 0x0010;
const WM_TIMER: u32 = 0x0113;
/// Raw Input 的键盘插拔通知；wParam 是 1 表示插入，2 表示拔出
const WM_INPUT_DEVICE_CHANGE: u32 = 0x00FE;
const DEVICE_ARRIVED: usize = 1;
const PM_REMOVE: u32 = 0x0001;

/// 窗口收到的、需要上层处理的消息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMessage {
    /// 别的线程发来了唤醒：有排队的事件或命令要处理
    Wake,
    /// 有键盘插入或拔出
    DeviceChange { arrived: bool },
    /// 定时器到点
    Timer,
}

/// 收到一条需要处理的消息。
pub type MessageHandler = dyn FnMut(WindowMessage);

thread_local! {
    static HANDLER: RefCell<Option<Box<MessageHandler>>> = const { RefCell::new(None) };
}

/// 消息窗口用的窗口类
static CLASS: Class = Class::new("KeyBridgeMessageWindow");

/// 只收消息、不显示的窗口。必须在创建它的线程上跑 [`run_loop`]。
pub struct MessageWindow {
    hwnd: HWND,
    /// 窗口属于创建它的线程，不能挪到别的线程上去销毁。
    _thread_bound: PhantomData<*mut c_void>,
}

impl MessageWindow {
    /// 创建消息窗口。必须在之后跑消息循环的那个线程上调用。
    pub fn create(handler: Box<MessageHandler>) -> Result<MessageWindow, String> {
        HANDLER.with(|slot| *slot.borrow_mut() = Some(handler));
        discard_stale_quit();
        let name = CLASS.registered_name(Some(window_proc))?;
        // SAFETY: 窗口类已经注册好；父窗口给 HWND_MESSAGE，得到一个只收消息、不显示的窗口。
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                name,
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            HANDLER.with(|slot| *slot.borrow_mut() = None);
            return Err(format!(
                "创建消息窗口失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(MessageWindow {
            hwnd,
            _thread_bound: PhantomData,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// 叫醒这个线程的消息循环：有事要处理。任何线程都能调。
    pub fn wake(&self) {
        wake(self.hwnd as isize);
    }

    /// 请求退出消息循环。退出要等消息循环处理到这条请求。
    pub fn close(&self) {
        // SAFETY: 只是投递一条消息。
        unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
    }

    /// 每隔 `ms` 毫秒发一次 [`WindowMessage::Timer`]；`ms` 为 0 时取消。
    pub fn set_timer(&self, id: usize, ms: u32) {
        // SAFETY: 定时器只影响这个窗口；取消一个不存在的定时器没有副作用。
        unsafe {
            if ms == 0 {
                KillTimer(self.hwnd, id);
            } else {
                SetTimer(self.hwnd, id, ms, None);
            }
        }
    }

    /// 跑消息循环，直到窗口被关闭。
    pub fn run(&self) {
        run_loop();
    }

    /// 处理已经到达的消息，最多等 `timeout_ms` 毫秒。收到退出消息时返回 false。
    ///
    /// 只给测试和自检用；正常运行走 [`run_loop`]。
    pub fn pump(&self, timeout_ms: u32) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        loop {
            if !drain() {
                return false;
            }
            if Instant::now() >= deadline {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        // SAFETY: 窗口是在本线程创建的，只在这里销毁一次。
        unsafe { DestroyWindow(self.hwnd) };
        HANDLER.with(|slot| *slot.borrow_mut() = None);
    }
}

/// 给这个窗口的线程发唤醒消息。`hwnd` 是 [`MessageWindow::hwnd`] 给出的句柄，0 时什么都不做。
///
/// 句柄只是个编号，当整数用、当整数传，所以别的线程也能拿着它来叫醒这个窗口。
pub fn wake(hwnd: isize) {
    if hwnd != 0 {
        // SAFETY: 只是投递一条消息；窗口万一刚被销毁，投递失败也没有影响。
        unsafe { PostMessageW(hwnd as HWND, WM_WAKE, 0, 0) };
    }
}

/// 跑当前线程的消息循环，直到收到退出消息（窗口被关闭时会发出）。
pub fn run_loop() {
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: 标准的消息循环：取消息、翻译、分发给窗口过程。
        let status = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
        if status <= 0 {
            return; // 0 是退出消息，-1 是出错
        }
        dispatch_message(&message);
    }
}

/// 把已经到达的消息处理掉。收到退出消息时返回 false。
fn drain() -> bool {
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: 取出一条消息（如果有的话）。
        let has_message =
            unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) };
        if has_message == 0 {
            return true;
        }
        if message.message == WM_QUIT {
            return false;
        }
        dispatch_message(&message);
    }
}

/// 交给系统翻译并分发到各自的窗口过程。
fn dispatch_message(message: &MSG) {
    // SAFETY: 取到的消息交给系统处理。
    unsafe {
        TranslateMessage(message);
        DispatchMessageW(message);
    }
}

/// 上一个窗口销毁时留下的退出消息会让新的消息循环立刻退出，建新窗口前先清掉。
fn discard_stale_quit() {
    let mut message: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: 只取退出消息这一种，取到就丢掉。
    while unsafe {
        PeekMessageW(
            &mut message,
            std::ptr::null_mut(),
            WM_QUIT,
            WM_QUIT,
            PM_REMOVE,
        )
    } != 0
    {}
}

/// 注册窗口类，返回类名。整个进程只注册一次；几个线程同时来，也只有先到的那个真正去注册。
///
/// 一个窗口类对应一个固定的类名和窗口过程，所以调用方必须每次传同一个 `window_proc`。
pub(super) struct Class {
    name: &'static str,
    registered: OnceLock<Result<Vec<u16>, String>>,
}

impl Class {
    pub(super) const fn new(name: &'static str) -> Class {
        Class {
            name,
            registered: OnceLock::new(),
        }
    }

    /// 注册这个类，返回以 0 结尾的类名，可以直接交给 CreateWindowExW。
    pub(super) fn registered_name(&self, window_proc: WNDPROC) -> Result<*const u16, String> {
        self.registered
            .get_or_init(|| {
                let name: Vec<u16> = self.name.encode_utf16().chain(Some(0)).collect();
                // SAFETY: 结构体里只有整数和指针，全 0 是合法的初始状态。
                let blank: WNDCLASSEXW = unsafe { std::mem::zeroed() };
                let class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: window_proc,
                    // SAFETY: 取本程序的模块句柄。
                    hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
                    lpszClassName: name.as_ptr(),
                    ..blank
                };
                // SAFETY: 结构体按文档的要求填好了大小、窗口过程、模块句柄和类名。
                if unsafe { RegisterClassExW(&class) } == 0 {
                    Err(format!(
                        "注册窗口类失败：{}",
                        std::io::Error::last_os_error()
                    ))
                } else {
                    Ok(name)
                }
            })
            .as_ref()
            .map(|name| name.as_ptr())
            .map_err(|error| error.clone())
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    _lparam: LPARAM,
) -> LRESULT {
    let forwarded = match message {
        WM_WAKE => Some(WindowMessage::Wake),
        WM_INPUT_DEVICE_CHANGE => Some(WindowMessage::DeviceChange {
            arrived: wparam == DEVICE_ARRIVED,
        }),
        WM_TIMER => Some(WindowMessage::Timer),
        _ => None,
    };
    if let Some(forwarded) = forwarded {
        // 处理函数 panic 时不能让异常穿出窗口过程：吞掉，继续走默认处理。
        let _ = catch_unwind(AssertUnwindSafe(|| dispatch(forwarded)));
    }
    if message == WM_CLOSE {
        // SAFETY: 在窗口过程里销毁自己，系统接着会发 WM_DESTROY。
        DestroyWindow(hwnd);
        return 0;
    }
    if message == WM_DESTROY {
        // SAFETY: 让本线程的消息循环退出。
        PostQuitMessage(0);
        return 0;
    }
    // SAFETY: 其余消息（包括 Raw Input 的收尾）交给系统默认处理。
    DefWindowProcW(hwnd, message, wparam, _lparam)
}

fn dispatch(message: WindowMessage) {
    HANDLER.with(|slot| {
        // 处理函数还在处理上一条消息（重入了）：这一条先丢掉
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(handler) = slot.as_mut() {
                handler(message);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn delivers_wake_timer_and_close() {
        let (sender, receiver) = mpsc::channel();
        let window = MessageWindow::create(Box::new(move |message| {
            let _ = sender.send(message);
        }))
        .unwrap();
        // 句柄是个整数编号，可以直接带到别的线程上
        let other = window.hwnd() as isize;
        std::thread::spawn(move || wake(other)).join().unwrap();
        window.set_timer(FADE_TIMER, 20);
        std::thread::sleep(Duration::from_millis(120));
        window.pump(10);
        let messages: Vec<WindowMessage> = receiver.try_iter().collect();
        assert!(messages.contains(&WindowMessage::Wake), "{messages:?}");
        assert!(messages.contains(&WindowMessage::Timer), "{messages:?}");
        window.set_timer(FADE_TIMER, 0);
        window.close();
        assert!(!window.pump(200));
    }

    #[test]
    fn another_window_can_be_created_after_the_first_is_gone() {
        let window = MessageWindow::create(Box::new(|_message| {})).unwrap();
        drop(window);
        let window = MessageWindow::create(Box::new(|_message| {})).unwrap();
        // 上一个窗口留下的退出消息已经清掉，所以这里等不到任何消息也还活着
        assert!(window.pump(60));
    }
}
