use crate::{
    icons::{Icon, Mark},
    state::{Page, Ui},
};
use dioxus::{
    desktop::{self, WindowCloseBehaviour},
    prelude::*,
};
use harbor_core::Job;

pub fn show() {
    let w = desktop::window();
    w.set_visible(true);
    w.set_minimized(false);
    w.set_focus();
    let _ = w.webview.focus();
}
pub fn exit() {
    let w = desktop::window();
    w.set_close_behavior(WindowCloseBehaviour::WindowCloses);
    w.close();
}

#[component]
pub fn Sidebar() -> Element {
    let ui = use_context::<Ui>();
    let m = ui.model.read();
    let current = *ui.page.read();
    let n = m.config.jobs.len();
    let disabled = m.config.preferences.paused;
    let status = ui.scheduler.read();
    let pause_icon = if disabled { "play" } else { "pause" };
    let caption = if disabled {
        "Paused"
    } else if status.leader {
        "Running"
    } else if status.message.contains("Another") {
        "External"
    } else {
        "Starting"
    };
    rsx! {
        aside { class: "sidebar",
            div { class: "brand",
                Mark {}
                "Harbor"
            }
            nav { class: "navigation",
                button {
                    class: if current == Page::Backups { "nav active" } else { "nav" },
                    onclick: move |_| ui.go(Page::Backups),
                    Icon { name: "folders", size: 20 }
                    "Backups"
                    if n > 0 {
                        span { class: "count", "{n}" }
                    }
                }
                button {
                    class: if current == Page::Activity { "nav active" } else { "nav" },
                    onclick: move |_| ui.go(Page::Activity),
                    Icon { name: "activity", size: 20 }
                    "Activity"
                }
            }
            if n > 0 {
                div { class: "job-heading",
                    "Backup jobs"
                    button {
                        class: "icon-btn",
                        title: "New backup (Ctrl+N)",
                        "aria-keyshortcuts": "Control+N",
                        onclick: move |_| ui.new_job(),
                        Icon { name: "plus", size: 16 }
                    }
                }
            }
            div { class: "job-nav",
                for job in &m.config.jobs {
                    {
                        let id = job.id;
                        let class = if m.active(id).is_some() {
                            "running"
                        } else if !job.enabled {
                            "disabled"
                        } else if let Some(r) = m.health(id) {
                            crate::widgets::outcome(r.outcome).0
                        } else {
                            "none"
                        };
                        rsx! {
                            button {
                                key: "{id}",
                                class: if current == Page::Detail(id) { "nav job active" } else { "nav job" },
                                title: "{job.name}",
                                onclick: move |_| ui.go(Page::Detail(id)),
                                i { class: "dot {class}" }
                                span { class: "truncate", "{job.name}" }
                            }
                        }
                    }
                }
            }
            div { class: "nav-bottom",
                button {
                    class: if current == Page::Preferences { "nav active" } else { "nav" },
                    onclick: move |_| ui.go(Page::Preferences),
                    Icon { name: "settings", size: 20 }
                    "Preferences"
                }
                crate::theme::ThemeSwitch {}
                div { class: "scheduler", title: "{status.message}",
                    i { class: if disabled { "indicator paused" } else { "indicator" } }
                    div {
                        strong { "Scheduler" }
                        small { "{caption}" }
                    }
                    button {
                        class: "icon-btn",
                        title: if disabled { "Resume scheduling" } else { "Pause scheduling" },
                        onclick: move |_| ui.toggle_scheduling(),
                        Icon { name: pause_icon, size: 16 }
                    }
                }
            }
        }
    }
}

#[component]
pub fn Notices() -> Element {
    let mut ui = use_context::<Ui>();
    let n = ui.notice.read().clone();
    let fault = ui.fault.read().clone();
    let icon = if n.as_ref().is_some_and(|n| n.error) {
        "warning"
    } else {
        "check"
    };
    rsx! {
        if let Some(e) = fault {
            div { class: "toast error fault",
                Icon { name: "warning" }
                span { "{e}" }
            }
        }
        if let Some(n) = n {
            div { class: if n.error { "toast error" } else { "toast" }, role: "status",
                Icon { name: icon }
                span { "{n.text}" }
                if let Some(r) = n.report {
                    button {
                        class: "text-btn",
                        onclick: move |_| ui.log(r.clone()),
                        "View log"
                    }
                }
                button {
                    class: "icon-btn",
                    title: "Dismiss",
                    onclick: move |_| ui.notice.set(None),
                    Icon { name: "x" }
                }
            }
        }
    }
}

#[component]
pub fn Forget(job: Job) -> Element {
    let ui = use_context::<Ui>();
    let id = job.id;
    rsx! {
        div { class: "overlay",
            div {
                class: "dialog confirm",
                role: "dialog",
                "aria-modal": "true",
                h2 { "Remove “{job.name}”?" }
                p {
                    "This stops scheduling and removes the job from Harbor. Files at the source, destination and in version history stay on disk."
                }
                div { class: "actions end",
                    button { class: "btn", onclick: move |_| ui.close(), "Cancel" }
                    button {
                        class: "btn danger",
                        onclick: move |_| {
                            ui.change(
                                move |cfg| {
                                    cfg.jobs.retain(|j| j.id != id);
                                    Ok(())
                                },
                                "Backup removed",
                            );
                            ui.close();
                            ui.go(Page::Backups);
                        },
                        "Remove job"
                    }
                }
            }
        }
    }
}

#[component]
pub fn Quit() -> Element {
    let ui = use_context::<Ui>();
    rsx! {
        div { class: "overlay",
            div { class: "dialog confirm", role: "alertdialog", "aria-modal": "true",
                "aria-labelledby": "quit-title",
                h2 { id: "quit-title", "Backups are running" }
                p {
                    "Quitting interrupts transfers started by this app. Close the window to keep Harbor running in the tray."
                }
                div { class: "actions end",
                    button {
                        class: "btn",
                        onmounted: move |element| async move {
                            let _ = element.set_focus(true).await;
                        },
                        onclick: move |_| ui.stay_open(),
                        "Stay open"
                    }
                    button { class: "btn danger", onclick: move |_| ui.quit_now(), "Quit now" }
                }
            }
        }
    }
}
