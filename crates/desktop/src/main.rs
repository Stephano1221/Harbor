#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod commands;
mod editor;
mod exchange;
mod history;
mod icons;
mod library;
mod paths;
mod preferences;
#[cfg(windows)]
mod recovery;
mod shell;
mod state;
mod theme;
mod widgets;

#[cfg(windows)]
use dioxus::desktop::tao::platform::windows::WindowBuilderExtWindows;
use dioxus::{
    desktop::{self, LogicalSize, WindowBuilder},
    prelude::*,
};
use harbor_core::{Home, Scheduler};
use state::{Dialog, Page, QuitState};
use std::{rc::Rc, time::Duration};

const MARK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mark.rgba"));

fn startup_error(error: anyhow::Error) {
    rfd::MessageDialog::new()
        .set_title("Harbor could not start")
        .set_description(format!("{error:#}"))
        .set_level(rfd::MessageLevel::Error)
        .show();
}

#[cfg(windows)]
fn register_startup() -> anyhow::Result<()> {
    let home = Home::discover()?;
    let mut startup = harbor_platform::Startup::load(home.path())?;
    startup.set_enabled(true);
    startup.save_with(|| Ok(()))
}

fn main() {
    // Setup must not open a window or activate another running copy.
    #[cfg(windows)]
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
    {
        Some("--quit-for-uninstall") => std::process::exit(i32::from(
            harbor_platform::DesktopInstance::request_uninstall_quit().is_err(),
        )),
        Some("--register-startup") => std::process::exit(i32::from(register_startup().is_err())),
        Some("--unregister-startup") => std::process::exit(i32::from(
            harbor_platform::Startup::remove_for_current_exe().is_err(),
        )),
        _ => {}
    }
    // The elevated setup process must not activate the existing desktop.
    #[cfg(windows)]
    if let Some(status) = harbor_platform::vss_setup_status() {
        std::process::exit(status);
    }
    // Claim the login session before touching any profile, scheduler, tray
    // icon or WebView. A second shortcut just reopens the current desktop.
    #[cfg(windows)]
    let activation = std::sync::Arc::new(tokio::sync::Notify::new());
    #[cfg(windows)]
    let _instance = match harbor_platform::DesktopInstance::claim({
        let activation = activation.clone();
        move || activation.notify_one()
    }) {
        Ok(Some(instance)) => instance,
        Ok(None) => return,
        Err(error) => return startup_error(error),
    };
    let mut args = std::env::args_os().skip(1);
    let home = if args.next().is_some_and(|s| s == "--home") {
        args.next()
            .ok_or_else(|| anyhow::anyhow!("Supply a directory after --home"))
            .and_then(Home::open)
    } else {
        Home::discover()
    };
    let home = match home {
        Ok(h) => h,
        Err(e) => return startup_error(e),
    };
    let theme = theme::Theme::load(home.path());
    let model = state::Model::startup(&home);
    let config = window_config(&home, theme, !model.config.preferences.start_in_tray);
    let launcher = LaunchBuilder::desktop()
        .with_cfg(config)
        .with_context(home)
        .with_context(model)
        .with_context(theme);
    #[cfg(windows)]
    let launcher = launcher.with_context(activation);
    launcher.launch(app);
}

fn window_config(home: &Home, theme: theme::Theme, visible: bool) -> desktop::Config {
    let window = WindowBuilder::new()
        .with_visible(visible)
        .with_focused(visible)
        .with_theme(Some(theme.window()))
        .with_title("Harbor Backup")
        .with_inner_size(LogicalSize::new(1140., 760.))
        .with_min_inner_size(LogicalSize::new(830., 590.))
        .with_resizable(true);
    #[cfg(windows)]
    let window = window.with_window_classname(harbor_platform::DESKTOP_CLASS);
    let icon = desktop::tao::window::Icon::from_rgba(MARK.to_vec(), 64, 64).expect("Built-in icon");
    desktop::Config::new()
        .with_window(window)
        .with_exits_when_last_window_closes(true)
        .with_close_behaviour(desktop::WindowCloseBehaviour::WindowCloses)
        .with_menu(None)
        .with_icon(icon)
        .with_data_directory(home.path().join("webview"))
        .with_disable_context_menu(true)
        .with_background_color(theme.background())
}

type Service = Rc<Result<Scheduler, String>>;

fn app() -> Element {
    let home = use_context::<Home>();
    let initial = use_context::<theme::Theme>();
    let theme = use_signal(|| initial);
    use_context_provider(|| theme);
    let mut ui = state::use_ui(home.clone());
    let service = use_hook(|| {
        try_consume_context::<Service>().unwrap_or_else(|| {
            Rc::new(Scheduler::start(home.clone()).map_err(|e| format!("{e:#}")))
        })
    });
    commands::use_commands(ui);
    #[cfg(windows)]
    recovery::use_recovery(ui, theme, service.clone());
    use_future(move || {
        let host = service.clone();
        async move {
            let mut first = true;
            loop {
                let status = match host.as_ref() {
                    Ok(s) => s.status(),
                    Err(e) => harbor_core::SchedulerStatus {
                        message: e.clone(),
                        ..Default::default()
                    },
                };
                if *ui.scheduler.peek() != status {
                    ui.scheduler.set(status);
                }
                ui.refresh().await;
                let prefs = ui.model.peek().config.preferences.clone();
                if first && prefs.check_updates {
                    ui.check_updates(prefs, false);
                }
                first = false;
                let active = !ui.model.peek().active.is_empty() || !ui.pending.peek().is_empty();
                tokio::time::sleep(Duration::from_millis(if active { 400 } else { 1400 })).await;
            }
        }
    });
    let page = *ui.page.read();
    let dialog = ui.dialog.read().clone();
    let confirm_quit = *ui.quit_state.read() == QuitState::Confirm;
    let modal = confirm_quit || !matches!(dialog, Dialog::None);
    rsx! {
        style { {include_str!("theme.css")} }
        style { {include_str!("style.css")} }
        div { class: "layout", "data-theme": theme().key(),
            div { class: "layer", inert: if modal { "true" },
                shell::Sidebar {}
                main { class: "main",
                    match page {
                        Page::Backups => rsx! {
                            library::Backups {}
                        },
                        Page::Detail(id) => rsx! {
                            // Put the key on the dynamic root. Jobs must never
                            // share query results or in-flight restore state.
                            library::Detail { key: "{id}", id }
                        },
                        Page::Activity => rsx! {
                            history::Activity {}
                        },
                        Page::Preferences => rsx! {
                            preferences::PreferencesPage {}
                        },
                    }
                }
            }
            div { class: "layer", inert: if confirm_quit { "true" },
                match dialog {
                    Dialog::None => rsx! {
                        shell::Notices {}
                    },
                    Dialog::ChooseJob(jobs) => rsx! {
                        exchange::ChooseJob { jobs }
                    },
                    Dialog::Editor(job, imported) => rsx! {
                        editor::Editor { initial: *job, imported }
                    },
                    Dialog::Log(report) => rsx! {
                        history::RunLog { key: "{report.id}", report: *report }
                    },
                    Dialog::Forget(job) => rsx! {
                        shell::Forget { job: *job }
                    },
                }
            }
            if confirm_quit {
                shell::Quit {}
            }
        }
    }
}
