//! 单实例：同一时间只运行一个 KeyBridge。又启动一个时，新的不运行，只把原来那个的窗口叫到前面。
//!
//! 判断「有没有人在运行」靠一个有名字的互斥量；「把窗口叫到前面」靠一个从来不显示的窗口：
//! 它用固定的类名注册，后来的进程按类名找到它，给它投递一条消息。
//! 以管理员权限运行的程序默认收不到普通权限程序发来的这类消息，所以这里对这一条消息单独放行。

use std::cell::RefCell;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::sync::OnceLock;
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowW, GetMessageW, PostMessageW, PostQuitMessage, RegisterWindowMessageW,
    TranslateMessage, MSG, MSGFLT_ALLOW,
};

use super::window::Class;

/// 互斥量的名字。第一个实例创建它之后，后来的实例一看它已经存在，就知道有人在运行。
const MUTEX_NAME: &str = "KeyBridge.Running";
/// 那个不显示的窗口的类名，后来的进程按它找
const CLASS_NAME: &str = "KeyBridge.InstanceWindow";
/// 「把窗口叫到前面」的消息。各进程各自按这个名字注册，拿到的消息号相同。
const SHOW_MESSAGE: &str = "KeyBridge.ShowWindow";
const WM_CLOSE: u32 = 0x0010;
const WM_DESTROY: u32 = 0x0002;

static CLASS: Class = Class::new(CLASS_NAME);

thread_local! {
    static ON_SHOW: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// 本进程是唯一的那个实例。放着别动，直到程序退出。
pub struct Instance {
    /// 攥着互斥量的句柄：它在，互斥量才在
    _mutex: OwnedHandle,
    /// 那个不显示的窗口，0 表示已经结束
    hwnd: Arc<AtomicIsize>,
    thread: Option<JoinHandle<()>>,
}

/// 已经有一个实例在运行了吗？只看一眼，不改任何东西。
pub fn is_running() -> bool {
    // SAFETY: 打开的句柄马上关掉。
    open_mutex().is_some_and(|(_handle, already_exists)| already_exists)
}

/// 成为唯一的实例。已经有一个在运行时，请它把窗口显示出来，然后返回 None。
///
/// `on_show` 在别的进程请求「把窗口叫到前面」时被调用，可能在任何一个线程上。
pub fn acquire<F>(on_show: F) -> Result<Option<Instance>, String>
where
    F: FnMut() + Send + 'static,
{
    let (mutex, already_exists) = open_mutex().ok_or_else(|| {
        format!(
            "检查有没有别的 KeyBridge 在运行失败：{}",
            std::io::Error::last_os_error()
        )
    })?;
    if already_exists {
        drop(mutex);
        show_existing();
        return Ok(None);
    }
    let (sender, receiver) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("keybridge-instance".into())
        .spawn(move || run(Box::new(on_show), sender))
        .map_err(|error| format!("没能启动单实例线程：{error}"))?;
    let hwnd = match receiver.recv() {
        Ok(Ok(hwnd)) => hwnd,
        Ok(Err(error)) => {
            let _ = thread.join();
            return Err(error);
        }
        Err(_) => {
            let _ = thread.join();
            return Err("单实例线程没能启动".to_string());
        }
    };
    Ok(Some(Instance {
        _mutex: mutex,
        hwnd: Arc::new(AtomicIsize::new(hwnd)),
        thread: Some(thread),
    }))
}

/// 已经有一个实例在运行时，请它把窗口显示出来。找不到那个窗口（比如它还没建好）时返回 false。
pub fn show_existing() -> bool {
    let class: Vec<u16> = CLASS_NAME.encode_utf16().chain(Some(0)).collect();
    // SAFETY: 类名以 0 结尾；按类名找顶层窗口，找不到就返回空。
    let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    // SAFETY: 只是投递一条不带数据的消息；窗口万一刚被销毁，投递失败也没有影响。
    !hwnd.is_null() && unsafe { PostMessageW(hwnd, show_message(), 0, 0) } != 0
}

impl Instance {
    /// 结束这个实例（销毁窗口、放开互斥量），等它的线程退出。程序退出时可以不调用。
    pub fn stop(mut self) {
        let hwnd = self.hwnd.swap(0, Ordering::AcqRel);
        if hwnd != 0 {
            // SAFETY: 只是投递一条消息；窗口万一已经没了，投递失败也没有影响。
            unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 打开（必要时创建）互斥量，返回它的句柄，以及「它是不是本来就在」。
fn open_mutex() -> Option<(OwnedHandle, bool)> {
    let name: Vec<u16> = MUTEX_NAME.encode_utf16().chain(Some(0)).collect();
    // SAFETY: 不继承句柄，不占用；名字以 0 结尾。
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: CreateMutexW 刚返回，现在取错误码才是它的结果。
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: handle 是 CreateMutexW 返回的非空句柄，之后只在这里转交一次。
    let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
    Some((owned, already_exists))
}

/// 「把窗口叫到前面」的消息号，整个进程只注册一次。
fn show_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        let name: Vec<u16> = SHOW_MESSAGE.encode_utf16().chain(Some(0)).collect();
        // SAFETY: 字符串以 0 结尾。
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

/// 单实例线程：建好那个不显示的窗口，然后一直跑消息循环。
fn run(mut on_show: Box<dyn FnMut()>, ready: mpsc::Sender<Result<isize, String>>) {
    let hwnd = match create_window() {
        Ok(hwnd) => hwnd,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    ON_SHOW.with(|slot| *slot.borrow_mut() = Some(on_show));
    if ready.send(Ok(hwnd as isize)).is_err() {
        return;
    }
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: 标准的消息循环：取消息、翻译、分发给窗口过程。
        if unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } <= 0 {
            return; // 0 是退出消息，-1 是出错
        }
        // SAFETY: 取到的消息交给系统处理。
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn create_window() -> Result<HWND, String> {
    let class = CLASS.registered_name(Some(instance_proc))?;
    // SAFETY: 窗口类注册好了；不设父窗口、不显示，得到一个普通的顶层窗口，只是谁也看不见它，
    // 所以别的进程能按类名找到它。
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class,
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(format!(
            "创建单实例窗口失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    // 以管理员权限运行时，普通权限的进程发来的这条消息默认会被系统挡掉，这里放行它
    // SAFETY: 只调整这个窗口自己的消息过滤，不带附加参数。
    unsafe {
        ChangeWindowMessageFilterEx(hwnd, show_message(), MSGFLT_ALLOW, std::ptr::null_mut())
    };
    Ok(hwnd)
}

unsafe extern "system" fn instance_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == show_message() {
        // 回调 panic 不能穿出窗口过程：吞掉。
        let _ = catch_unwind(AssertUnwindSafe(|| {
            ON_SHOW.with(|slot| match slot.try_borrow_mut() {
                Ok(mut slot) => {
                    if let Some(on_show) = slot.as_mut() {
                        on_show();
                    }
                }
                // 上一个请求还在处理：这一条丢掉
                Err(_) => {}
            })
        }));
        return 0;
    }
    match message {
        WM_CLOSE => {
            // SAFETY: 在窗口过程里销毁自己，系统接着会发 WM_DESTROY。
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            // SAFETY: 让本线程的消息循环退出。
            PostQuitMessage(0);
            0
        }
        // SAFETY: 其余消息交给系统默认处理。
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn shown(receiver: &mpsc::Receiver<()>) -> bool {
        receiver.recv_timeout(Duration::from_secs(3)).is_ok()
    }

    #[test]
    fn only_one_instance_runs_and_the_other_one_shows_its_window() {
        // 同一个进程里「互斥量已存在」和「别的实例在运行」是一回事，所以这个测试自己串起了两种情况
        let (sender, receiver) = mpsc::channel();
        let first = acquire(move || {
            let _ = sender.send(());
        })
        .unwrap()
        .expect("第一个实例应该能启动");
        assert!(is_running());
        // 第二个实例：启动不了，但会把第一个的窗口叫出来
        assert!(acquire(|| {}).unwrap().is_none());
        assert!(shown(&receiver));
        assert!(show_existing());
        assert!(shown(&receiver));

        first.stop();
        assert!(!is_running());
        let second = acquire(|| {}).unwrap().expect("前一个停了之后可以再启动");
        second.stop();
    }
}
