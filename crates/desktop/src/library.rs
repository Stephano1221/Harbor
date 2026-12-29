use crate::{
    history::{Plan, Runs, Versions},
    icons::{Icon, Illustration},
    state::{Dialog, Page, Ui},
    widgets::{Badge, Empty, bytes, removal, schedule, time},
};
use dioxus::prelude::*;
use harbor_core::{Active, Job, Mode, Request, Uuid};

#[component]
pub fn Backups() -> Element {
    let ui = use_context::<Ui>();
    let m = ui.model.read();
    let mut search = use_signal(String::new);
    let query = search().to_lowercase();
    let jobs: Vec<_> = m
        .config
        .jobs
        .iter()
        .filter(|j| {
            [&j.name, &j.source, &j.destination]
                .iter()
                .any(|v| v.to_lowercase().contains(&query))
        })
        .collect();
    let empty = m.config.jobs.is_empty();
    let running = m.active.len();
    let automatic = m
        .config
        .jobs
        .iter()
        .filter(|j| j.enabled && j.options.schedule.trigger != harbor_core::config::Trigger::Manual)
        .count();
    rsx! {
        header { class: "page-head",
            div {
                h1 { "Backups" }
                if !empty {
                    p { class: "subtitle", "{automatic} automatic · {running} running" }
                }
            }
            div { class: "actions",
                if !empty && m.config.jobs.len() > 3 {
                    div { class: "search",
                        Icon { name: "search", size: 16 }
                        input {
                            placeholder: "Search backups",
                            value: "{search}",
                            oninput: move |e| search.set(e.value()),
                        }
                    }
                }
                button {
                    class: "btn",
                    title: "Import from a job or settings file",
                    onclick: move |_| crate::exchange::import_job(ui),
                    Icon { name: "import", size: 16 }
                    "Import job"
                }
                if !empty {
                    button {
                        class: "btn primary",
                        title: "New backup (Ctrl+N)",
                        "aria-keyshortcuts": "Control+N",
                        onclick: move |_| ui.new_job(),
                        Icon { name: "plus" }
                        "New backup"
                    }
                }
            }
        }
        if !m.ready {
            div { class: "empty-small", "Opening library…" }
        } else if empty {
            section { class: "welcome",
                Illustration {}
                h2 { "Create your first backup" }
                p {
                    "Choose a folder and where to copy it. Harbor can back it up on a schedule or whenever files change."
                }
                button {
                    class: "btn primary large",
                    "aria-keyshortcuts": "Control+N",
                    onclick: move |_| ui.new_job(),
                    Icon { name: "plus", size: 20 }
                    "New backup"
                }
                span { class: "shortcut",
                    "or press "
                    kbd { "Ctrl" }
                    " + "
                    kbd { "N" }
                }
            }
        } else if jobs.is_empty() {
            Empty {
                title: "No matching backups",
                text: "Try a different name or folder.",
                icon: "search",
            }
        } else {
            div { class: "scroller",
                div { class: "job-list",
                    for j in jobs {
                        JobRow { key: "{j.id}", job: j.clone() }
                    }
                }
            }
        }
    }
}

// Let the middle of a long path collapse first. Adjacent source and
// destination folders often share the same drive and parent directory.
fn route_parts(path: &str) -> (&str, &str) {
    let separators = ['\\', '/'];
    let split = path
        .trim_end_matches(separators)
        .rmatch_indices(separators)
        .take(2)
        .map(|(i, _)| i)
        .filter(|&i| path[..i].chars().take(5).count() == 5)
        .last()
        .unwrap_or(path.len());
    path.split_at(split)
}

#[derive(Clone, Copy)]
enum Folder {
    Source,
    Destination,
}

impl Folder {
    fn resolve(self, job: &Job) -> anyhow::Result<std::path::PathBuf> {
        let (pattern, device) = match self {
            Self::Source => (&job.source, &job.options.source_device),
            Self::Destination => (&job.destination, &job.options.destination_device),
        };
        let path = harbor_core::paths::endpoint(pattern, device, job, chrono::Local::now())?;
        anyhow::ensure!(path.is_dir(), "Folder unavailable: {}", path.display());
        Ok(explorer_path(&path))
    }
}

fn explorer_path(path: &std::path::Path) -> std::path::PathBuf {
    // Quoting a path with spaces doubles trailing backslashes on the command
    // line. Explorer can misread them. Rebuild the path to preserve drive roots.
    path.components().collect()
}

fn folder_button(ui: Ui, job: &Job, folder: Folder, compact: bool) -> Element {
    let (label, path, icon, style) = match folder {
        Folder::Source => ("Source", &job.source, "folder", "soft-icon"),
        Folder::Destination => ("Destination", &job.destination, "drive", "soft-icon blue"),
    };
    let (prefix, tail) = route_parts(path);
    let saved = job.clone();
    rsx! {
        button {
            class: if compact { "route-path" } else { "route-point" },
            title: "Open in File Explorer: {path}",
            "aria-label": "Open {label} in File Explorer: {path}",
            onclick: move |_| {
                let job = saved.clone();
                spawn(async move {
                    let result = crate::state::blocking(move || {
                            let directory = folder.resolve(&job)?;
                            std::process::Command::new("explorer.exe").arg(directory).spawn()?;
                            Ok(())
                        })
                        .await;
                    if let Err(error) = result {
                        ui.notify(
                            format!("Could not open {label} in File Explorer: {error}"),
                            true,
                            None,
                        );
                    }
                });
            },
            if compact {
                span { class: "truncate", "{prefix}" }
                if !tail.is_empty() {
                    span { class: "truncate route-tail", "{tail}" }
                }
            } else {
                span { class: style,
                    Icon { name: icon, size: 22 }
                }
                span {
                    small { "{label}" }
                    span { class: "route-value", "{path}" }
                }
            }
        }
    }
}

fn file_summary(files: u64, size: u64) -> String {
    let unit = if files == 1 { "file" } else { "files" };
    format!("{files} {unit} · {}", bytes(size))
}

#[component]
fn JobRow(job: Job) -> Element {
    let ui = use_context::<Ui>();
    let m = ui.model.read();
    let id = job.id;
    let active = m.active(id);
    let busy = ui.busy(id);
    let last = m.latest.get(&id);
    let trigger = schedule(&job.options.schedule);
    let clone = job.clone();
    rsx! {
        article { class: "job-row",
            div { class: "row-head",
                button {
                    class: "job-title",
                    title: "View job details",
                    onclick: move |_| ui.go(Page::Detail(id)),
                    div { class: "soft-icon",
                        Icon { name: "folder", size: 22 }
                    }
                    span { class: "truncate", "{job.name}" }
                }
                if busy {
                    span { class: "badge running",
                        i {}
                        "Running"
                    }
                } else if !job.enabled {
                    span { class: "badge muted",
                        i {}
                        "Disabled"
                    }
                } else if let Some(r) = m.health(id) {
                    Badge { status: r.outcome }
                } else {
                    span { class: "badge muted", "Not run yet" }
                }
                div { class: "spacer" }
                if let Some(a) = active {
                    Controls { active: a.clone() }
                } else {
                    button {
                        class: "btn tiny",
                        onclick: move |_| ui.go(Page::Detail(id)),
                        "Details"
                        Icon { name: "next", size: 14 }
                    }
                    button {
                        class: "btn tiny primary",
                        disabled: busy,
                        onclick: move |_| ui.start(clone.clone(), Mode::Backup),
                        Icon { name: "play", size: 14 }
                        "Run now"
                    }
                }
            }
            div { class: "route-row",
                {folder_button(ui, &job, Folder::Source, true)}
                Icon { name: "arrow", size: 16 }
                {folder_button(ui, &job, Folder::Destination, true)}
            }
            if let Some(a) = active {
                ProgressBar { active: a.clone() }
            } else {
                div { class: "row-foot",
                    Icon { name: "time", size: 15 }
                    "{trigger}"
                    if m.verify_issue(id).is_some() {
                        span { class: "divider" }
                        span { class: "issue-text", "Check verification" }
                    } else if let Some(r) = last {
                        span { class: "divider" }
                        "Last backup {time(r.started)}"
                        span { class: "divider" }
                        {file_summary(r.stats.source_files, r.stats.source_bytes)}
                    }
                }
            }
        }
    }
}

#[component]
fn Controls(active: Active) -> Element {
    let ui = use_context::<Ui>();
    let id = active.job;
    let paused = active.progress.paused;
    let icon = if paused { "play" } else { "pause" };
    rsx! {
        div { class: "actions",
            button {
                class: "btn tiny",
                onclick: move |_| ui.request(id, if paused { Request::Resume } else { Request::Pause }),
                Icon { name: icon, size: 14 }
                if paused {
                    "Resume"
                } else {
                    "Pause"
                }
            }
            button {
                class: "btn tiny red",
                onclick: move |_| ui.request(id, Request::Cancel),
                Icon { name: "stop", size: 14 }
                "Stop"
            }
        }
    }
}

#[component]
fn ProgressBar(active: Active) -> Element {
    let p = &active.progress;
    let (a, b) = if p.total_bytes > 0 {
        (p.bytes, p.total_bytes)
    } else {
        (p.processed, p.total)
    };
    let pct = if b == 0 {
        0
    } else {
        a.saturating_mul(100).checked_div(b).unwrap_or(0).min(100)
    };
    rsx! {
        div { class: "progress",
            div { class: "progress-caption",
                strong {
                    if p.paused {
                        "Paused"
                    } else {
                        "{p.phase:?}"
                    }
                }
                span { class: "truncate", title: "{p.path}", "{p.path}" }
                if b != 0 {
                    strong { "{pct}%" }
                } else {
                    strong { "{p.processed} entries" }
                }
            }
            div { class: "track",
                div {
                    class: if b == 0 { "bar pulse" } else { "bar" },
                    style: "width: {pct}%",
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Runs,
    Plan,
    Versions,
}

#[component]
pub fn Detail(id: Uuid) -> Element {
    let mut ui = use_context::<Ui>();
    let m = ui.model.read();
    let mut tab = use_signal(|| Tab::Runs);
    let Some(j) = m.job(id).cloned() else {
        return rsx! {
            button { class: "btn back", onclick: move |_| ui.go(Page::Backups), "Back to backups" }
        };
    };
    let active = m.active(id);
    let busy = ui.busy(id);
    let run = j.clone();
    let preview = j.clone();
    let verify = j.clone();
    let audit = j.clone();
    let remove = j.clone();
    let last = m.latest.get(&id);
    let sched = ui
        .scheduler
        .read()
        .jobs
        .iter()
        .find(|v| v.job == id)
        .map(|v| v.message.clone())
        .unwrap_or_default();
    let sched_label = schedule(&j.options.schedule);
    let rules = removal(j.options.plan.removal);
    let current = tab();
    rsx! {
        div { class: "detail-top",
            button { class: "crumb", onclick: move |_| ui.go(Page::Backups),
                Icon { name: "back", size: 14 }
                "Backups"
            }
            div { class: "row-head",
                h1 { class: "truncate", title: "{j.name}", "{j.name}" }
                if !j.enabled {
                    span { class: "badge muted", "Disabled" }
                } else if let Some(r) = m.health(id) && !busy {
                    Badge { status: r.outcome }
                }
                div { class: "spacer" }
                button {
                    class: "icon-btn bordered",
                    title: "Export job",
                    "aria-label": "Export job",
                    onclick: move |_| crate::exchange::export(ui, Some(id)),
                    Icon { name: "export", size: 17 }
                }
                button {
                    class: "icon-btn bordered red",
                    title: "Remove job",
                    disabled: busy,
                    onclick: move |_| ui.dialog.set(Dialog::Forget(Box::new(remove.clone()))),
                    Icon { name: "bin", size: 17 }
                }
                button {
                    class: "btn",
                    disabled: busy,
                    onclick: move |_| ui.edit(id),
                    Icon { name: "edit", size: 16 }
                    "Edit"
                }
                if let Some(a) = active {
                    Controls { active: a.clone() }
                } else {
                    button {
                        class: "btn primary",
                        disabled: busy,
                        onclick: move |_| ui.start(run.clone(), Mode::Backup),
                        Icon { name: "play", size: 16 }
                        "Run now"
                    }
                }
            }
        }
        div { class: "scroller detail-content",
            section { class: "route-card",
                div { class: "route-main",
                    {folder_button(ui, &j, Folder::Source, false)}
                    Icon { name: "arrow", size: 20 }
                    {folder_button(ui, &j, Folder::Destination, false)}
                }
                div { class: "route-bottom",
                    span { title: "{sched}",
                        Icon { name: "time", size: 16 }
                        "{sched_label}"
                    }
                    span {
                        Icon { name: "archive", size: 16 }
                        "{rules}"
                    }
                    div { class: "spacer" }
                    button {
                        class: "btn tiny",
                        disabled: busy,
                        onclick: move |_| {
                            tab.set(Tab::Plan);
                            ui.start(preview.clone(), Mode::Preview);
                        },
                        Icon { name: "preview", size: 16 }
                        "Preview"
                    }
                    button {
                        class: "btn tiny",
                        title: "Compare selected files with the current source",
                        disabled: busy,
                        onclick: move |_| {
                            tab.set(Tab::Runs);
                            ui.start(verify.clone(), Mode::Verify);
                        },
                        Icon { name: "verify", size: 16 }
                        "Verify"
                    }
                    button {
                        class: "btn tiny",
                        title: "Check against the last backup’s hashes without reading the source",
                        disabled: busy,
                        onclick: move |_| {
                            tab.set(Tab::Runs);
                            ui.start(audit.clone(), Mode::Audit);
                        },
                        "Check copy"
                    }
                }
                if let Some(a) = active {
                    ProgressBar { active: a.clone() }
                } else if !sched.is_empty() {
                    div { class: "monitor",
                        Icon { name: "activity", size: 15 }
                        "{sched}"
                    }
                }
            }
            if let Some(issue) = m.verify_issue(id).cloned() {
                div { class: "callout warning verify-issue",
                    Icon { name: "warning", size: 18 }
                    div {
                        strong { "Verification needs attention" }
                        p { "{issue.message}" }
                    }
                    div { class: "spacer" }
                    button {
                        class: "btn tiny",
                        onclick: move |_| ui.log(issue.clone()),
                        "View log"
                    }
                }
            }
            if let Some(r) = last {
                div { class: "facts",
                    div {
                        small { "Last backup" }
                        strong { "{time(r.started)}" }
                    }
                    div {
                        small { "Files at source" }
                        strong { "{r.stats.source_files}" }
                    }
                    div {
                        small { "Source size" }
                        strong { "{bytes(r.stats.source_bytes)}" }
                    }
                    div {
                        small { "Transferred" }
                        strong { "{bytes(r.stats.transferred)}" }
                    }
                }
            }
            div { class: "tabs",
                for (key , label) in [
                    (Tab::Runs, "Run history"),
                    (Tab::Plan, "Latest plan"),
                    (Tab::Versions, "Versions"),
                ]
                {
                    button {
                        class: if current == key { "tab current" } else { "tab" },
                        onclick: move |_| tab.set(key),
                        "{label}"
                    }
                }
            }
            match current {
                Tab::Runs => rsx! {
                    Runs { job: id }
                },
                Tab::Plan => rsx! {
                    Plan { id, busy }
                },
                Tab::Versions => rsx! {
                    Versions { job: j.clone(), busy }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn explorer_paths_drop_trailing_separators_but_keep_roots() {
        for (input, expected) in [
            (
                r"C:\Users\TestUser\Saved Games\\",
                r"C:\Users\TestUser\Saved Games",
            ),
            (
                r"C:\Users\TestUser\Saved Games\",
                r"C:\Users\TestUser\Saved Games",
            ),
            (r"C:\Users\TestUser\Desktop", r"C:\Users\TestUser\Desktop"),
            (r"C:\", r"C:\"),
            (r"\\server\share\My Games\\", r"\\server\share\My Games"),
        ] {
            assert_eq!(explorer_path(input.as_ref()).as_os_str(), expected);
        }
    }

    #[test]
    fn folder_click_resolves_only_the_selected_directory() {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("My backup");
        let job = Job {
            name: "My backup".into(),
            source: root.path().display().to_string(),
            destination: root.path().join("${job}").display().to_string(),
            ..Default::default()
        };
        assert_eq!(Folder::Source.resolve(&job).unwrap(), root.path());
        assert!(Folder::Destination.resolve(&job).is_err());
        std::fs::create_dir(&destination).unwrap();
        assert_eq!(Folder::Destination.resolve(&job).unwrap(), destination);
    }

    #[test]
    fn route_keeps_the_distinguishing_folders_and_original_spelling() {
        let source = r"C:\Users\Public\Projects\Invoices";
        let backup = r"C:\Users\Public\Copies\Invoices";
        assert_eq!(
            route_parts(source),
            (r"C:\Users\Public", r"\Projects\Invoices")
        );
        assert_eq!(
            route_parts(backup),
            (r"C:\Users\Public", r"\Copies\Invoices")
        );
        for path in [r"D:\", "C:/資料/1/", r"\\server\share\photos\2026", "A", ""] {
            let (prefix, tail) = route_parts(path);
            assert_eq!(format!("{prefix}{tail}"), path);
        }
    }

    #[test]
    fn file_count_uses_the_correct_noun() {
        assert_eq!(file_summary(0, 0), "0 files · 0 B");
        assert_eq!(file_summary(1, 17), "1 file · 17 B");
        assert_eq!(file_summary(2, 128), "2 files · 128 B");
    }
}
