use super::check;
use anyhow::{Result, ensure};
use std::{
    io,
    marker::PhantomData,
    ptr::{null, null_mut},
    rc::Rc,
    sync::mpsc,
    thread,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Power::*,
            Shutdown::*,
            SystemInformation::GetTickCount64,
            Threading::*,
            WindowsProgramming::{QueryUnbiasedInterruptTime, THREAD_PRIORITY_ERROR_RETURN},
        },
        UI::WindowsAndMessaging::*,
    },
    w,
};

/// The difference between the two clocks accumulates time spent suspended.
pub fn system_times() -> (Duration, Duration) {
    let mut active = 0;
    // SAFETY: the only pointer is a valid output for the active time.
    unsafe {
        let up = Duration::from_millis(GetTickCount64());
        let sleep = if QueryUnbiasedInterruptTime(&mut active) != 0 {
            up.saturating_sub(Duration::from_micros(active / 10))
        } else {
            Duration::ZERO
        };
        (up, sleep)
    }
}

pub fn on_battery() -> bool {
    let mut state = SYSTEM_POWER_STATUS::default();
    // SAFETY: state is a valid output power status.
    unsafe { GetSystemPowerStatus(&mut state) != 0 && state.ACLineStatus == 0 }
}

/// Thread-local settings must be restored on the thread that set them.
#[derive(Default)]
pub struct WorkerScope {
    mask: usize,
    priority: Option<i32>,
    execution: u32,
    _local: PhantomData<Rc<()>>,
}

pub fn worker_scope(cpu: &str, low: bool, awake: bool) -> Result<WorkerScope> {
    let mut guard = WorkerScope::default();
    // SAFETY: the pseudo handle always denotes the calling thread. On partial
    // initialization the guard restores all settings successfully changed.
    unsafe {
        let h = GetCurrentThread();
        if !cpu.is_empty() {
            let mask = usize::from_str_radix(cpu.trim_start_matches("0x"), 16)?;
            guard.mask = SetThreadAffinityMask(h, mask);
            if guard.mask == 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
        if low {
            let old = GetThreadPriority(h);
            ensure!(
                old != THREAD_PRIORITY_ERROR_RETURN as i32,
                "Reading worker priority failed"
            );
            check(SetThreadPriority(h, THREAD_PRIORITY_BELOW_NORMAL))?;
            guard.priority = Some(old);
        }
        if awake {
            guard.execution = SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
            ensure!(guard.execution != 0, "Cannot request system wake lock");
        }
    }
    Ok(guard)
}

impl Drop for WorkerScope {
    fn drop(&mut self) {
        // SAFETY: this !Send guard owns the changes on the current thread.
        unsafe {
            let h = GetCurrentThread();
            if self.mask != 0 {
                SetThreadAffinityMask(h, self.mask);
            }
            if let Some(p) = self.priority {
                SetThreadPriority(h, p);
            }
            if self.execution != 0 {
                SetThreadExecutionState(self.execution | ES_CONTINUOUS);
            }
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_QUERYENDSESSION {
        return 0;
    }
    // SAFETY: unchanged parameters from the system window procedure.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// ShutdownBlockReasonCreate requires the window-owning thread. Use a small
/// top-level window with a message pump independent of the GUI or service.
pub struct ShutdownGuard {
    hwnd: usize,
    pump: Option<thread::JoinHandle<()>>,
}
impl ShutdownGuard {
    pub fn start() -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let pump = thread::Builder::new()
            .name("shutdown-guard".into())
            .spawn(move || {
                // SAFETY: all window objects live on this thread, class strings are
                // static. Posting the private stop message is the only cross-thread call.
                unsafe {
                    let class = WNDCLASSW {
                        lpfnWndProc: Some(wnd_proc),
                        hInstance: GetModuleHandleW(null()),
                        lpszClassName: w!("Harbor.Backup.Run"),
                        ..Default::default()
                    };
                    RegisterClassW(&class); // May already be registered by another run.
                    let h = CreateWindowExW(
                        0,
                        class.lpszClassName,
                        w!("Harbor Backup"),
                        0,
                        0,
                        0,
                        0,
                        0,
                        null_mut(),
                        null_mut(),
                        class.hInstance,
                        null(),
                    );
                    if h.is_null()
                        || ShutdownBlockReasonCreate(h, w!("Harbor is saving backup files.")) == 0
                    {
                        let _ = tx.send(Err(io::Error::last_os_error()));
                        if !h.is_null() {
                            DestroyWindow(h);
                        }
                        return;
                    }
                    if tx.send(Ok(h as usize)).is_ok() {
                        let mut msg = MSG::default();
                        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                            if msg.message == WM_APP || msg.message == WM_CLOSE {
                                break;
                            }
                            DispatchMessageW(&msg);
                        }
                    }
                    ShutdownBlockReasonDestroy(h);
                    DestroyWindow(h);
                }
            })?;
        let hwnd = rx.recv()??;
        Ok(Self {
            hwnd,
            pump: Some(pump),
        })
    }
}
impl Drop for ShutdownGuard {
    fn drop(&mut self) {
        // SAFETY: posting a message does not dereference the window handle.
        if unsafe { PostMessageW(self.hwnd as HWND, WM_APP, 0, 0) } != 0
            && let Some(pump) = self.pump.take()
        {
            let _ = pump.join();
        }
    }
}
