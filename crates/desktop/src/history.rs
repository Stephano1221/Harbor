use crate::{
    icons::Icon,
    state::{Ui, blocking},
    widgets::*,
};
use dioxus::prelude::*;
use harbor_core::{
    HistoryFilter, Job, Level, Report, RestorePolicy, Step, Uuid, Version, VersionRecord,
};

#[component]
pub fn Activity() -> Element {
    rsx! {
        header { class: "page-head",
            div {
                h1 { "Activity" }
                p { class: "subtitle", "Backups, previews and verification runs" }
            }
        }
        div { class: "scroller", Runs {} }
    }
}

#[component]
pub fn Runs(#[props(default)] job: Option<Uuid>) -> Element {
    let ui = use_context::<Ui>();
    let mut offset = use_signal(|| 0usize);
    let mut filter = use_signal(|| 0usize);
    let mut query = use_signal(String::new);
    let mut page = use_signal(Vec::<Report>::new);
    let mut selected_job = use_reactive((&job,), |(id,)| id);
    let mut total = use_signal(|| 0usize);
    let mut error = use_signal(String::new);
    let mut loading = use_signal(|| true);
    let mut version = use_signal(|| 0u64);
    let runs_changed = use_memo(move || {
        let model = ui.model.read();
        (
            model.history.first().map(|r| (r.id, r.outcome)),
            model.active.iter().map(|a| a.run).collect::<Vec<_>>(),
        )
    });
    use_effect(move || {
        let _ = runs_changed.read();
        let ticket = *version.peek() + 1;
        version.set(ticket);
        let job = selected_job();
        let (key, start) = (query(), offset());
        let kind = match filter() {
            1 => HistoryFilter::Backups,
            2 => HistoryFilter::Previews,
            3 => HistoryFilter::Verifications,
            4 => HistoryFilter::Issues,
            _ => HistoryFilter::All,
        };
        let home = ui.data();
        spawn(async move {
            let result =
                blocking(move || home.filtered_history_with_total(job, kind, &key, 50, start))
                    .await;
            if ticket == *version.peek() {
                loading.set(false);
                match result {
                    Ok((list, count)) => {
                        error.set(String::new());
                        total.set(count);
                        if start > 0 && start >= count {
                            offset.set(0);
                        }
                        page.set(list);
                    }
                    Err(e) => error.set(e),
                }
            }
        });
    });
    rsx! {
        div { class: "list-tools",
            if job.is_none() {
                div { class: "search",
                    Icon { name: "search", size: 16 }
                    input {
                        placeholder: "Filter by job",
                        value: "{query}",
                        oninput: move |e| {
                            offset.set(0);
                            query.set(e.value());
                        },
                    }
                }
            }
            div { class: "spacer" }
            select {
                class: "small-select",
                "aria-label": "Filter activity",
                value: "{filter}",
                onchange: move |e| {
                    filter.set(e.value().parse().unwrap_or(0));
                    offset.set(0);
                },
                for (i , label) in ["All runs", "Backups", "Previews", "Verifications", "Issues"].iter().enumerate() {
                    option { value: "{i}", "{label}" }
                }
            }
        }
        if !error().is_empty() {
            p { class: "error-line", "{error}" }
        } else if loading() {
            p { class: "muted", "Loading activity…" }
        } else if page.read().is_empty() {
            Empty {
                icon: "activity",
                title: "No runs to show",
                text: "Completed runs and previews will appear here.",
            }
        } else {
            div { class: "table-wrap",
                table { class: "list",
                    thead {
                        tr {
                            th { "Started" }
                            if job.is_none() {
                                th { "Job" }
                            }
                            th { "Type" }
                            th { "Result" }
                            th { "Duration" }
                            th {}
                        }
                    }
                    tbody {
                        for r in page.read().iter().cloned() {
                            {
                                let row = r.clone();
                                rsx! {
                                    tr {
                                        key: "{r.id}",
                                        class: "click-row",
                                        onclick: move |_| ui.log(row.clone()),
                                        td { "{time(r.started)}" }
                                        if job.is_none() {
                                            td { class: "job-cell", title: "{r.name}", "{r.name}" }
                                        }
                                        td { "{mode(r.mode)}" }
                                        td {
                                            Badge { status: r.outcome }
                                        }
                                        td { class: "numeric", "{elapsed(r.started,r.ended)}" }
                                        td {
                                            button { class: "icon-btn", title: "View run log",
                                                Icon { name: "next", size: 15 }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Pager { offset, total: total() }
        }
    }
}

#[component]
pub fn Plan(id: Uuid, busy: bool, #[props(default)] expected: Option<Uuid>) -> Element {
    let ui = use_context::<Ui>();
    let mut offset = use_signal(|| 0usize);
    let mut rows = use_signal(Vec::<Step>::new);
    let mut run = use_signal(|| None);
    let mut error = use_signal(String::new);
    let mut total = use_signal(|| 0usize);
    let mut selection = use_reactive((&id, &busy, &expected), |props| props);
    let mut version = use_signal(|| 0u64);
    // Short background runs can start and finish entirely between two
    // desktop refreshes. A new result also invalidates the plan.
    let latest = use_memo(move || ui.model.read().history.first().map(|r| (r.id, r.outcome)));
    let mut loaded = use_signal(|| false);
    use_effect(move || {
        let ticket = *version.peek() + 1;
        version.set(ticket);
        let (id, busy, _) = selection();
        let _ = latest.read();
        if busy {
            offset.set(0);
            loaded.set(false);
            return;
        }
        let home = ui.data();
        let start = offset();
        spawn(async move {
            let result = blocking(move || home.latest_plan_with_total(id, 50, start as u64)).await;
            if *version.peek() != ticket {
                return;
            }
            loaded.set(true);
            match result {
                Ok((r, items, count)) => {
                    error.set(String::new());
                    run.set(r);
                    total.set(count);
                    if start > 0 && start >= count {
                        offset.set(0);
                    }
                    rows.set(items);
                }
                Err(e) => error.set(e),
            }
        });
    });
    rsx! {
        if busy || !loaded() {
            div { class: "empty-small", "Preparing the latest plan…" }
        } else if !error().is_empty() {
            p { class: "error-line", "{error}" }
        } else if expected.is_some() && expected != run() {
            p { class: "muted", "This plan is unavailable. Run another preview to refresh it." }
        } else if run().is_none() {
            Empty {
                title: "No plan yet",
                text: "Preview this backup to see the proposed changes.",
                icon: "preview",
            }
        } else if rows.read().is_empty() {
            Empty {
                title: "No changes listed",
                text: "The most recent scan has no planned operations. Check the log for any scan errors.",
                icon: "check",
            }
        } else {
            div { class: "table-wrap top-gap",
                table { class: "list",
                    thead {
                        tr {
                            th { "Action" }
                            th { "Path" }
                            th { "Size" }
                            th { "Reason" }
                        }
                    }
                    tbody {
                        for s in rows.read().iter() {
                            tr {
                                td {
                                    strong { "{s.action.label()}" }
                                }
                                td { class: "path-cell", "{s.path}" }
                                td { class: "numeric", "{bytes(s.bytes)}" }
                                td { class: "path-cell",
                                    if let Some(old) = &s.from {
                                        "From {old}"
                                    } else {
                                        "{s.reason}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Pager { offset, total: total() }
        }
    }
}

#[component]
pub fn Versions(job: Job, busy: bool) -> Element {
    let ui = use_context::<Ui>();
    let mut offset = use_signal(|| 0usize);
    let mut query = use_signal(String::new);
    let mut rows = use_signal(Vec::<Version>::new);
    let mut error = use_signal(String::new);
    let mut total = use_signal(|| 0usize);
    let mut loading = use_signal(|| true);
    let restoring = use_signal(|| false);
    let mut version = use_signal(|| 0usize);
    let mut selection = use_reactive((&job, &busy), |props| props);
    let id = job.id;
    let latest = use_memo(move || ui.model.read().latest.get(&id).map(|r| r.id));
    use_effect(move || {
        let (job, busy) = selection();
        let _ = latest.read();
        let ticket = *version.peek() + 1;
        version.set(ticket);
        if busy {
            return;
        }
        let home = ui.data();
        let (key, start) = (query(), offset());
        loading.set(true);
        spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(160)).await;
            if *version.peek() != ticket {
                return;
            }
            let result = blocking(move || home.versions_with_total(&job, &key, 50, start)).await;
            if *version.peek() != ticket {
                return;
            }
            loading.set(false);
            match result {
                Ok((list, count)) => {
                    error.set(String::new());
                    total.set(count);
                    if start > 0 && start >= count {
                        offset.set(0);
                    }
                    rows.set(list);
                }
                Err(e) => error.set(e),
            }
        });
    });
    rsx! {
        div { class: "list-tools",
            div { class: "search",
                Icon { name: "search", size: 16 }
                input {
                    placeholder: "Find a file",
                    value: "{query}",
                    oninput: move |e| {
                        offset.set(0);
                        query.set(e.value());
                    },
                }
            }
            div { class: "spacer" }
            small { "Restore to a separate folder. Existing files are protected." }
        }
        if busy || loading() {
            p { class: "muted", "Reading versions…" }
        } else if !error().is_empty() {
            p { class: "error-line", "{error}" }
        } else if rows.read().is_empty() {
            Empty {
                title: "No versions found",
                text: "Archived and replaced files appear here when version history is enabled.",
                icon: "history",
            }
        } else {
            div { class: "table-wrap",
                table { class: "list",
                    thead {
                        tr {
                            th { "Saved" }
                            th { "Path" }
                            th { "Size" }
                            th {}
                        }
                    }
                    tbody {
                        for v in rows.read().iter().cloned() {
                            {
                                let j = job.clone();
                                rsx! {
                                    tr { key: "{v.key}",
                                        td { "{time(v.saved)}" }
                                        td { class: "path-cell",
                                            "{v.path}"
                                            if v.record == VersionRecord::Unavailable {
                                                br {}
                                                small { "No integrity record" }
                                            } else if v.record == VersionRecord::Unexpected {
                                                br {}
                                                small { class: "error-line", "Path does not match the archive record" }
                                            }
                                        }
                                        td { "{bytes(v.bytes)}" }
                                        td {
                                            button {
                                                class: "btn tiny",
                                                disabled: restoring() || v.record == VersionRecord::Unexpected,
                                                onclick: move |_| restore(ui, j.clone(), v.key.clone(), v.record, restoring),
                                                Icon { name: "import", size: 15 }
                                                "Restore"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Pager { offset, total: total() }
        }
    }
}

#[component]
pub fn RunLog(report: Report) -> Element {
    let ui = use_context::<Ui>();
    let mut offset = use_signal(|| 0usize);
    let mut errors = use_signal(|| false);
    let mut total = use_signal(|| 0usize);
    let mut events = use_signal(Vec::<harbor_core::Event>::new);
    let id = report.id;
    let mut version = use_signal(|| 0u64);
    let mut latest = use_signal(|| report.clone());
    use_effect(move || {
        let ticket = *version.peek() + 1;
        version.set(ticket);
        let (home, only, start) = (ui.data(), errors(), offset());
        if latest.peek().ended.is_none() {
            let _ = ui.model.read().active.len();
        }
        spawn(async move {
            let result = blocking(move || {
                Ok((
                    home.report(id)?,
                    home.events_with_total(id, only.then_some(Level::Error), 100, start)?,
                ))
            })
            .await;
            if *version.peek() != ticket {
                return;
            }
            match result {
                Ok((r, (items, count))) => {
                    if let Some(r) = r {
                        latest.set(r);
                    }
                    total.set(count);
                    if start > 0 && start >= count {
                        offset.set(0);
                    }
                    events.set(items);
                }
                Err(e) => ui.notify(e, true, None),
            }
        });
    });
    let current = latest.read();
    let s = &current.stats;
    rsx! {
        div { class: "overlay",
            div {
                class: "dialog log-dialog",
                role: "dialog",
                "aria-modal": "true",
                header { class: "dialog-head",
                    div {
                        h2 { "{report.name}" }
                        small {
                            "{mode(report.mode)} · {time(report.started)} · {elapsed(report.started,current.ended)}"
                        }
                    }
                    div { class: "spacer" }
                    Badge { status: current.outcome }
                    button {
                        class: "icon-btn",
                        title: "Close",
                        onclick: move |_| ui.close(),
                        Icon { name: "x", size: 21 }
                    }
                }
                div { class: "facts log-facts",
                    div {
                        small { "Files" }
                        strong { "{s.source_files}" }
                    }
                    div {
                        small { "Transferred" }
                        strong { "{bytes(s.transferred)}" }
                    }
                    div {
                        small { "Verified" }
                        strong { "{s.verified}" }
                    }
                    div {
                        small { "Errors" }
                        strong { "{s.errors}" }
                    }
                }
                div { class: "log-toolbar",
                    p { "{current.message}" }
                    label {
                        input {
                            r#type: "checkbox",
                            checked: errors(),
                            onchange: move |e| {
                                errors.set(e.checked());
                                offset.set(0);
                            },
                        }
                        "Errors only"
                    }
                }
                div { class: "events", key: "{offset}",
                    if events.read().is_empty() {
                        p { class: "no-events", "No events to display." }
                    }
                    for (i , e) in events.read().iter().enumerate() {
                        if i == 0 || events.read()[i - 1].phase != e.phase {
                            h4 { "{e.phase:?}" }
                        }
                        div {
                            class: match e.level {
                                Level::Info => "event",
                                Level::Warning => "event yellow",
                                Level::Error => "event red",
                            },
                            time { {e.at.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()} }
                            div {
                                if !e.path.is_empty() {
                                    strong { "{e.path}" }
                                }
                                span { "{e.message}" }
                            }
                        }
                    }
                }
                footer { class: "dialog-foot",
                    Pager { offset, total: total(), size: 100 }
                    div { class: "spacer" }
                    button { class: "btn", onclick: move |_| ui.close(), "Close" }
                }
            }
        }
    }
}

fn restore(ui: Ui, job: Job, key: String, record: VersionRecord, mut restoring: Signal<bool>) {
    let home = ui.data();
    restoring.set(true);
    spawn(async move {
        let policy = if record == VersionRecord::Unavailable {
            let response = rfd::AsyncMessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title("Restore without an integrity record?")
                .set_description("This profile has no record of the archived version. Harbor can compare the recovered file with the archive, but cannot tell if the archive was damaged. Continue only if you trust this copy.")
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show().await;
            if response != rfd::MessageDialogResult::Ok {
                restoring.set(false);
                return;
            }
            RestorePolicy::AllowUnrecorded
        } else {
            RestorePolicy::RequireRecord
        };
        let Some(dir) = rfd::AsyncFileDialog::new()
            .set_title("Restore into folder")
            .pick_folder()
            .await
        else {
            restoring.set(false);
            return;
        };
        let result =
            blocking(move || home.restore_with_policy(&job, &key, dir.path(), policy)).await;
        restoring.set(false);
        match result {
            Ok(p) => ui.notify(format!("Restored {}", crate::paths::label(&p)), false, None),
            Err(e) => ui.notify(e, true, None),
        }
    });
}
