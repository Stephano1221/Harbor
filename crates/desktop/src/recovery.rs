//! A dead WebView can leave Dioxus waiting for an edit acknowledgement.
//! Drive replacement from native events, independently of the DOM task queue.
use crate::{
    Service, app,
    state::{QuitState, Ui},
    theme::Theme,
    window_config,
};
use dioxus::{
    desktop::{self, wry::WebViewExtWindows},
    prelude::*,
};
use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Replacement {
    started: Instant,
    visible: bool,
}

pub fn restored_visibility() -> Option<bool> {
    try_consume_context::<Replacement>().map(|p| p.visible)
}

// A replacement window gets a fresh DOM, but shares this session's warning.
static WARNED: AtomicBool = AtomicBool::new(false);

fn needs_prompt(age: Option<Duration>, warned: &AtomicBool) -> bool {
    age.is_some_and(|elapsed| elapsed < Duration::from_secs(60))
        && !warned.swap(true, Ordering::Relaxed)
}

fn watch(previous: Option<Replacement>) -> Arc<AtomicBool> {
    let window = desktop::window();
    let native = Arc::downgrade(&window.window);
    let pending = Arc::new(AtomicBool::new(false));
    let ready = pending.clone();
    let fired = Cell::new(false);
    let result = harbor_platform::on_webview_exit(&window.webview.webview(), move || {
        // A single browser failure can generate several process events.
        if fired.replace(true) {
            return;
        }
        let native = native.clone();
        let ready = ready.clone();
        let wake = move || {
            if let Some(window) = native.upgrade() {
                ready.store(true, Ordering::Release);
                window.request_redraw();
            }
        };
        let age = previous.map(|p| p.started.elapsed());
        if needs_prompt(age, &WARNED) {
            // Never run a modal message loop inside a WebView2 callback.
            std::thread::spawn(move || {
                rfd::MessageDialog::new()
                    .set_title("Harbor could not keep the window open")
                    .set_level(rfd::MessageLevel::Error)
                    .set_description("WebView2 stopped again. If you use an overlay such as RivaTuner Statistics Server, try closing it first. Select OK to reopen Harbor's window. The scheduler stays running.")
                    .show();
                wake();
            });
        } else if let Some(delay) = age.and_then(|age| Duration::from_secs(5).checked_sub(age)) {
            // Throttle immediate crashes without blocking the event loop.
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                wake();
            });
        } else {
            wake();
        }
    });
    if let Err(error) = result {
        eprintln!("Could not monitor WebView2: {error:#}");
    }
    pending
}

pub fn use_recovery(ui: Ui, theme: Signal<Theme>, service: Service) {
    let previous = try_consume_context::<Replacement>();
    let pending = use_hook(|| watch(previous));
    let activation = use_context::<Arc<tokio::sync::Notify>>();
    use_effect(move || {
        if previous.is_some() {
            ui.notify(
                "Harbor reopened after WebView2 stopped. Unsaved edits may have been lost.",
                true,
                None,
            );
        }
    });
    desktop::use_wry_event_handler(move |_, _| {
        if !pending.swap(false, Ordering::AcqRel) || *ui.quit_state.peek() == QuitState::Closing {
            return;
        }
        let old = desktop::window();
        let home = ui.data();
        let theme = *theme.peek();
        let config = window_config(&home, theme, false);
        let dom = VirtualDom::new(app)
            .with_root_context(home)
            .with_root_context(ui.model.peek().clone())
            .with_root_context(theme)
            .with_root_context(activation.clone())
            .with_root_context(service.clone())
            .with_root_context(Replacement {
                started: Instant::now(),
                visible: old.is_visible(),
            });
        // Queue creation before closing the last window. Both operations run
        // on the event loop, outside the WebView2 callback.
        drop(old.new_window(dom, config));
        old.set_close_behavior(desktop::WindowCloseBehaviour::WindowCloses);
        old.close();
    });
}

#[test]
fn repeated_failure_warns_only_once_per_session() {
    let warned = AtomicBool::new(false);
    let rapid = Some(Duration::from_secs(5));
    assert!(!needs_prompt(None, &warned));
    assert!(!needs_prompt(Some(Duration::from_secs(60)), &warned));
    assert!(needs_prompt(rapid, &warned));
    assert!(!needs_prompt(rapid, &warned));
    assert!(!needs_prompt(Some(Duration::from_secs(120)), &warned));
    assert!(!needs_prompt(rapid, &warned));
    assert!(needs_prompt(rapid, &AtomicBool::new(false)));
}
