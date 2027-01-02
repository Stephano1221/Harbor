//! A session-local desktop instance, independent of the backup scheduler.
//! A named auto-reset event doubles as an atomic registration and an
//! activation request. A second launch can signal it even before a window
//! exists. The last process handle disappearing also cleans up after a crash.
use super::{check, wide};
use anyhow::{Context, Result};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, SetLastError, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
    UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId},
};

/// Version-independent to cover shortcuts to different copies of Harbor.
pub const DESKTOP_CLASS: &str = "Harbor.Backup.Desktop.853ae767-0461-4309-a2ac-f204b3c983b7";

struct Event {
    handle: OwnedHandle,
    stopping: AtomicBool,
}

impl Event {
    fn signal(&self) -> io::Result<()> {
        // SAFETY: this object keeps the event handle open for the call.
        check(unsafe { SetEvent(self.handle.as_raw_handle()) })
    }
}

/// Keep this guard alive for as long as the desktop owns its session.
pub struct DesktopInstance {
    event: Arc<Event>,
    waiter: Option<JoinHandle<()>>,
}

impl DesktopInstance {
    // Only the copy being removed should quit. Use a short event name even
    // when the executable is installed under a long or non-Unicode path.
    fn quit_event() -> Result<String> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        std::env::current_exe()?.canonicalize()?.hash(&mut hash);
        Ok(format!("{DESKTOP_CLASS}.Quit.{:016x}", hash.finish()))
    }

    pub fn listen_for_uninstall(quit: impl Fn() + Send + 'static) -> Result<Option<Self>> {
        Self::register(&Self::quit_event()?, quit)
    }

    pub fn request_uninstall_quit() -> Result<()> {
        use windows_sys::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW};
        let name = wide(format!(r"Local\{}", Self::quit_event()?))?;
        // SAFETY: the name is terminated and the returned handle is owned.
        let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: OpenEventW succeeded and this is the only owner.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: handle remains open through SetEvent.
        check(unsafe { SetEvent(handle.as_raw_handle()) })?;
        Ok(())
    }

    /// Returns None to a subsequent launch after notifying the first.
    /// The callback runs on a worker and should only wake the UI thread.
    pub fn claim(activate: impl Fn() + Send + 'static) -> Result<Option<Self>> {
        Self::register(DESKTOP_CLASS, activate)
    }

    fn register(class: &str, activate: impl Fn() + Send + 'static) -> Result<Option<Self>> {
        let name = wide(format!(r"Local\{class}"))?;
        // SAFETY: the name is NUL terminated, the default descriptor does
        // not allow inheritance, and last-error is read before any other API.
        let (raw, status) = unsafe {
            SetLastError(ERROR_SUCCESS);
            let raw = CreateEventW(null(), 0, 0, name.as_ptr());
            (raw, GetLastError())
        };
        if raw.is_null() {
            return Err(io::Error::from_raw_os_error(status as i32))
                .context("Register the Harbor desktop for this Windows session");
        }
        let event = Arc::new(Event {
            // SAFETY: CreateEventW returned a new, non-null owned handle.
            handle: unsafe { OwnedHandle::from_raw_handle(raw) },
            stopping: AtomicBool::new(false),
        });
        if status == ERROR_ALREADY_EXISTS {
            allow_foreground(class)?;
            event
                .signal()
                .context("Request the existing Harbor window")?;
            return Ok(None);
        }

        let listener = event.clone();
        let waiter = thread::Builder::new()
            .name("harbor-activation".into())
            .spawn(move || {
                loop {
                    // SAFETY: the listener owns an Arc covering the entire wait.
                    let result =
                        unsafe { WaitForSingleObject(listener.handle.as_raw_handle(), INFINITE) };
                    if result != WAIT_OBJECT_0 || listener.stopping.load(Ordering::Acquire) {
                        break;
                    }
                    activate();
                }
            })?;
        Ok(Some(Self {
            event,
            waiter: Some(waiter),
        }))
    }
}

impl Drop for DesktopInstance {
    fn drop(&mut self) {
        self.event.stopping.store(true, Ordering::Release);
        if self.event.signal().is_ok()
            && let Some(waiter) = self.waiter.take()
        {
            let _ = waiter.join();
        }
    }
}

fn allow_foreground(class: &str) -> Result<()> {
    let class = wide(class)?;
    // A user-launched instance may pass its foreground permission to the
    // existing window. It may still be starting, so signal it either way.
    // SAFETY: the class is NUL terminated and pid is a valid output. No
    // window is addressed by title or sent commands from this process.
    unsafe {
        let window = FindWindowW(class.as_ptr(), null());
        if !window.is_null() {
            let mut pid = 0;
            if GetWindowThreadProcessId(window, &mut pid) != 0 && pid != 0 {
                let _ = AllowSetForegroundWindow(pid);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env, process,
        sync::{Barrier, mpsc},
        time::Duration,
    };

    #[test]
    fn another_process_wakes_the_owner_and_does_not_become_an_owner() {
        const PARENT: &str = "HARBOR_TEST_ACTIVATION_PARENT";
        let name = |id: u32| format!("Harbor.Test.CrossProcess.{id}");
        if let Ok(id) = env::var(PARENT) {
            let secondary = DesktopInstance::register(&name(id.parse().unwrap()), || {}).unwrap();
            assert!(secondary.is_none());
            return;
        }

        let class = name(process::id());
        let (tx, rx) = mpsc::channel();
        let owner = DesktopInstance::register(&class, move || tx.send(()).unwrap())
            .unwrap()
            .unwrap();
        for _ in 0..2 {
            let result = crate::background_command(env::current_exe().unwrap())
                .arg("another_process_wakes_the_owner")
                .env(PARENT, process::id().to_string())
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        drop(owner);
        assert!(DesktopInstance::register(&class, || {}).unwrap().is_some());
    }

    #[test]
    fn a_process_exiting_without_cleanup_releases_the_registration() {
        const PARENT: &str = "HARBOR_TEST_UNCLEAN_EXIT_PARENT";
        let name = |id: u32| format!("Harbor.Test.UncleanExit.{id}");
        if let Ok(id) = env::var(PARENT) {
            let _owner = DesktopInstance::register(&name(id.parse().unwrap()), || {})
                .unwrap()
                .unwrap();
            // Skip Rust destructors in this test child. Only the operating
            // system will release its handle, as in an interrupted desktop.
            process::exit(17);
        }
        let child = crate::background_command(env::current_exe().unwrap())
            .arg("a_process_exiting_without_cleanup_releases_the_registration")
            .env(PARENT, process::id().to_string())
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(17), "{child:?}");
        assert!(
            DesktopInstance::register(&name(process::id()), || {})
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn concurrent_launches_elect_one_desktop() {
        let class = format!("Harbor.Test.Concurrent.{}", process::id());
        let start = Barrier::new(12);
        let owners = thread::scope(|scope| {
            let attempts: Vec<_> = (0..12)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        DesktopInstance::register(&class, || {}).unwrap()
                    })
                })
                .collect();
            attempts
                .into_iter()
                .filter_map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(owners.len(), 1);
        drop(owners);
        assert!(DesktopInstance::register(&class, || {}).unwrap().is_some());
    }
}
