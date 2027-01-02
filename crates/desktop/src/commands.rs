//! The desktop's window and notification-area commands. Keep these hooks on
//! the root component so changing pages never replaces their listeners.
use crate::{MARK, state::Ui};
use dioxus::{
    desktop::{self, WindowCloseBehaviour},
    prelude::*,
};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

const OPEN: &str = "harbor.open";
const PAUSE: &str = "harbor.toggle-scheduling";
const QUIT: &str = "harbor.quit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayCommand {
    Open,
    ToggleScheduling,
    Quit,
}

fn menu_command(event: &MenuEvent) -> Option<TrayCommand> {
    match event.id().0.as_str() {
        OPEN => Some(TrayCommand::Open),
        PAUSE => Some(TrayCommand::ToggleScheduling),
        QUIT => Some(TrayCommand::Quit),
        _ => None,
    }
}

fn tray_menu() -> anyhow::Result<Menu> {
    let menu = Menu::new();
    let open = MenuItem::with_id(OPEN, "Open Harbor", true, None);
    let pause = MenuItem::with_id(PAUSE, "Pause or resume scheduling", true, None);
    let quit = MenuItem::with_id(QUIT, "Quit Harbor", true, None);
    menu.append_items(&[&open, &pause, &PredefinedMenuItem::separator(), &quit])?;
    Ok(menu)
}

fn tray() -> anyhow::Result<tray_icon::TrayIcon> {
    let icon = tray_icon::Icon::from_rgba(MARK.to_vec(), 64, 64)?;
    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu()?))
        .with_tooltip("Harbor Backup")
        .with_menu_on_left_click(false)
        .with_icon(icon)
        .build()?)
}

pub fn use_commands(ui: Ui) {
    let tray = use_hook(|| tray().ok());
    let available = tray.is_some();
    let hidden = use_hook(|| ui.model.peek().config.preferences.start_in_tray);
    use_effect(move || {
        #[cfg(windows)]
        let hidden = if let Some(visible) = crate::recovery::restored_visibility() {
            // Dioxus applies the launch visibility to every new window.
            desktop::window().set_visible(visible || !available);
            !visible
        } else {
            hidden
        };
        if hidden && !available {
            ui.show();
        } else if !hidden {
            let _ = desktop::window().webview.focus();
        }
    });
    // Dioxus invokes native event handlers before applying its close
    // behavior. Read the committed preference here, at the actual close,
    // so a deferred render can never turn an explicit Quit into a hide.
    desktop::use_wry_event_handler(move |event, _| {
        if matches!(
            event,
            desktop::tao::event::Event::WindowEvent {
                event: desktop::WindowEvent::CloseRequested,
                ..
            }
        ) {
            let behavior = if ui.hide_on_close(available) {
                WindowCloseBehaviour::WindowHides
            } else {
                WindowCloseBehaviour::WindowCloses
            };
            desktop::window().set_close_behavior(behavior);
        }
    });
    #[cfg(windows)]
    {
        use_future(move || async move {
            let quit = std::sync::Arc::new(tokio::sync::Notify::new());
            let Ok(Some(_listener)) = harbor_platform::DesktopInstance::listen_for_uninstall({
                let quit = quit.clone();
                move || quit.notify_one()
            }) else {
                return;
            };
            loop {
                quit.notified().await;
                ui.quit();
            }
        });
        let activation = use_context::<std::sync::Arc<tokio::sync::Notify>>();
        use_future(move || {
            let activation = activation.clone();
            async move {
                loop {
                    activation.notified().await;
                    ui.show();
                }
            }
        });
    }
    desktop::use_tray_icon_event_handler(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            }
        ) {
            ui.show();
        }
    });

    // tray-icon re-exports muda. They share one process-wide MenuEvent
    // handler. Dioxus 0.7 registers the ordinary menu handler first, so
    // it receives tray clicks too. Support either registration order.
    let on_menu = move |event: &MenuEvent| match menu_command(event) {
        Some(TrayCommand::Open) => ui.show(),
        Some(TrayCommand::ToggleScheduling) => ui.toggle_scheduling(),
        Some(TrayCommand::Quit) => ui.quit(),
        None => {}
    };
    desktop::use_muda_event_handler(on_menu);
    desktop::use_tray_menu_event_handler(on_menu);

    // Document focus starts on <body>, outside Dioxus's layout element.
    // Listen inside this WebView only, never via a system-wide hotkey.
    use_future(move || async move {
        let mut keys = document::eval(include_str!("shortcuts.js"));
        while let Ok(command) = keys.recv::<String>().await {
            match command.as_str() {
                "new" => ui.new_job(),
                "escape" => ui.escape(),
                _ => {}
            }
        }
    });
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn native_tray_items_resolve_through_dioxus_menu_events() {
        // Build the real menu. This also checks that the Dioxus and tray
        // libraries agree on the type of the incoming native message.
        let menu = tray_menu().unwrap();
        let commands: Vec<_> = menu
            .items()
            .into_iter()
            .filter_map(|item| {
                let event = desktop::muda::MenuEvent {
                    id: item.id().clone(),
                };
                menu_command(&event).map(|action| (item.as_menuitem().unwrap().text(), action))
            })
            .collect();
        assert_eq!(
            commands,
            [
                ("Open Harbor".to_owned(), TrayCommand::Open),
                (
                    "Pause or resume scheduling".to_owned(),
                    TrayCommand::ToggleScheduling
                ),
                ("Quit Harbor".to_owned(), TrayCommand::Quit),
            ]
        );
        let unrelated = MenuEvent {
            id: "other.quit".into(),
        };
        assert_eq!(menu_command(&unrelated), None);
    }
}
