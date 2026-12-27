//! Защита от запуска нескольких копий Zapret UI одновременно.
//! При повторном запуске будит уже работающий экземпляр через Win32 Named Event
//! (чтобы он корректно поднял своё окно из системного трея, не задевая чужие окна).

use std::sync::Arc;

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
pub struct SingleInstanceGuard {
    mutex_handle: windows_sys::Win32::Foundation::HANDLE,
    wake_event: usize,
    stopping: Arc<AtomicBool>,
}

#[cfg(not(windows))]
pub struct SingleInstanceGuard;

#[cfg(windows)]
impl SingleInstanceGuard {
    /// Запускает фоновый поток ожидания сигнала пробуждения от второй копии.
    /// Потребляет 0% CPU (блокируется на `WaitForSingleObject`).
    pub fn start_wake_listener(&self, on_wake: Arc<dyn Fn() + Send + Sync + 'static>) {
        use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};

        if self.wake_event == 0 {
            return;
        }
        let event_raw = self.wake_event;
        let stopping = Arc::clone(&self.stopping);

        std::thread::spawn(move || {
            let h = event_raw as HANDLE;
            loop {
                let res = unsafe { WaitForSingleObject(h, INFINITE) };
                if stopping.load(Ordering::SeqCst) || res != WAIT_OBJECT_0 {
                    break;
                }
                on_wake();
            }
        });
    }
}

#[cfg(not(windows))]
impl SingleInstanceGuard {
    pub fn start_wake_listener(&self, _on_wake: Arc<dyn Fn() + Send + Sync + 'static>) {}
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::Threading::SetEvent;

        self.stopping.store(true, Ordering::SeqCst);
        unsafe {
            if self.wake_event != 0 {
                let h = self.wake_event as HANDLE;
                let _ = SetEvent(h);
                CloseHandle(h);
                self.wake_event = 0;
            }
            if !self.mutex_handle.is_null() {
                CloseHandle(self.mutex_handle);
                self.mutex_handle = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(windows)]
fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn acquire_or_focus_existing(_window_title: &str) -> Option<SingleInstanceGuard> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const ASFW_ANY: u32 = 0xFFFF_FFFF;

    let mutex_name = wide_z("Local\\ZapretUI_SingleInstance_Mutex_v1");
    let wake_name = wide_z("Local\\ZapretUI_WakeEvent_v1");

    unsafe {
        let mutex_handle = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
        if mutex_handle.is_null() {
            // Если по какой-то причине мьютекс не создался — не блокируем запуск.
            return Some(SingleInstanceGuard {
                mutex_handle: std::ptr::null_mut(),
                wake_event: 0,
                stopping: Arc::new(AtomicBool::new(false)),
            });
        }

        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex_handle);
            // Разрешаем первому экземпляру забрать фокус перед отправкой события.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let evt = OpenEventW(EVENT_MODIFY_STATE, 0, wake_name.as_ptr());
            if !evt.is_null() {
                let _ = SetEvent(evt);
                CloseHandle(evt);
            }
            return None;
        }

        // Auto-reset event (bManualReset = 0, bInitialState = 0).
        let wake_handle = CreateEventW(std::ptr::null(), 0, 0, wake_name.as_ptr());
        let wake_event = if wake_handle.is_null() {
            0
        } else {
            wake_handle as usize
        };

        Some(SingleInstanceGuard {
            mutex_handle,
            wake_event,
            stopping: Arc::new(AtomicBool::new(false)),
        })
    }
}

#[cfg(not(windows))]
pub fn acquire_or_focus_existing(_window_title: &str) -> Option<SingleInstanceGuard> {
    Some(SingleInstanceGuard)
}

/// Поднимает и фокусирует строго окно НАШЕГО процесса с заданным заголовком
/// (никогда не задевает чужие окна Проводника с похожим заголовком).
#[cfg(windows)]
pub fn focus_own_window_by_title(window_title: &str) {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    struct SearchCtx<'a> {
        pid: u32,
        title: &'a str,
        found: HWND,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut SearchCtx<'_>);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid != ctx.pid {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        if copied > 0 && String::from_utf16_lossy(&buf[..copied as usize]) == ctx.title {
            ctx.found = hwnd;
            return 0;
        }
        1
    }

    unsafe {
        let mut ctx = SearchCtx {
            pid: GetCurrentProcessId(),
            title: window_title,
            found: std::ptr::null_mut(),
        };
        EnumWindows(Some(enum_cb), (&mut ctx as *mut SearchCtx<'_>) as LPARAM);
        if !ctx.found.is_null() {
            ShowWindow(ctx.found, SW_SHOW);
            if IsIconic(ctx.found) != 0 {
                ShowWindow(ctx.found, SW_RESTORE);
            }
            SetForegroundWindow(ctx.found);
        }
    }
}

#[cfg(not(windows))]
pub fn focus_own_window_by_title(_window_title: &str) {}

/// Отправляет WM_CLOSE окну НАШЕГО процесса с заданным заголовком (надёжный выход, даже если окно скрыто в трее).
#[cfg(windows)]
pub fn close_own_window_by_title(window_title: &str) {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, PostMessageW,
        WM_CLOSE,
    };

    struct SearchCtx<'a> {
        pid: u32,
        title: &'a str,
        found: HWND,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut SearchCtx<'_>);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid != ctx.pid {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        if copied > 0 && String::from_utf16_lossy(&buf[..copied as usize]) == ctx.title {
            ctx.found = hwnd;
            return 0;
        }
        1
    }

    unsafe {
        let mut ctx = SearchCtx {
            pid: GetCurrentProcessId(),
            title: window_title,
            found: std::ptr::null_mut(),
        };
        EnumWindows(Some(enum_cb), (&mut ctx as *mut SearchCtx<'_>) as LPARAM);
        if !ctx.found.is_null() {
            let _ = PostMessageW(ctx.found, WM_CLOSE, 0, 0);
        }
    }
}

#[cfg(not(windows))]
pub fn close_own_window_by_title(_window_title: &str) {}
