use crate::icons::Icon;
use chrono::{DateTime, Local, Utc};
use dioxus::prelude::*;
use harbor_core::{
    Mode, Outcome,
    config::{Removal, Schedule, Trigger},
};
use std::fmt::Display;

pub fn bytes(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if v < 1024. {
            return if unit == "B" || v >= 100. {
                format!("{v:.0} {unit}")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1024.;
    }
    format!("{v:.1} EiB")
}
pub fn time(t: DateTime<Utc>) -> String {
    let t = t.with_timezone(&Local);
    if t.date_naive() == Local::now().date_naive() {
        t.format("Today, %H:%M").to_string()
    } else {
        t.format("%d %b %Y, %H:%M").to_string()
    }
}
pub fn elapsed(start: DateTime<Utc>, end: Option<DateTime<Utc>>) -> String {
    let d = (end.unwrap_or_else(Utc::now) - start)
        .num_milliseconds()
        .max(0);
    if d < 1000 {
        format!("{d} ms")
    } else if d < 60000 {
        format!("{:.1} s", d as f32 / 1000.)
    } else {
        format!("{}m {}s", d / 60000, d / 1000 % 60)
    }
}
pub fn schedule(s: &Schedule) -> String {
    match s.trigger {
        Trigger::Interval => {
            let t = s.interval_secs;
            if t.is_multiple_of(3600) {
                format!("Every {} h", t / 3600)
            } else if t.is_multiple_of(60) {
                format!("Every {} min", t / 60)
            } else {
                format!("Every {t} s")
            }
        }
        Trigger::Daily => s.times.join(", "),
        Trigger::Connect => "On connection".into(),
        Trigger::Realtime => "On change".into(),
        Trigger::Manual => "Manual".into(),
    }
}
pub fn removal(r: Removal) -> &'static str {
    match r {
        Removal::Keep => "Keep deleted files",
        Removal::Archive => "Archive deleted files",
        Removal::Delete => "Delete missing files",
    }
}
pub fn mode(m: Mode) -> &'static str {
    match m {
        Mode::Backup => "Backup",
        Mode::Verify => "Verification",
        Mode::Audit => "Copy check",
        Mode::Preview => "Preview",
    }
}
pub fn outcome(status: Outcome) -> (&'static str, &'static str) {
    match status {
        Outcome::Running => ("running", "Running"),
        Outcome::Success => ("good", "Successful"),
        Outcome::Failed => ("bad", "Failed"),
        Outcome::Warning => ("warn", "Warnings"),
        Outcome::Cancelled => ("muted", "Cancelled"),
        Outcome::Interrupted => ("warn", "Interrupted"),
    }
}

#[component]
pub fn Badge(status: Outcome) -> Element {
    let (class, text) = outcome(status);
    rsx! {
        span { class: "badge {class}",
            i {}
            "{text}"
        }
    }
}

#[component]
pub fn TextField(
    label: &'static str,
    value: String,
    #[props(default = false)] focus: bool,
    #[props(default = "")] hint: &'static str,
    #[props(default = "")] placeholder: &'static str,
    changed: EventHandler<String>,
) -> Element {
    rsx! {
        label { class: "field",
            span { class: "label", "{label}" }
            input {
                r#type: "text",
                value,
                placeholder,
                spellcheck: "false",
                onmounted: move |element| async move {
                    if focus {
                        let _ = element.set_focus(true).await;
                    }
                },
                oninput: move |e| changed.call(e.value()),
            }
            if !hint.is_empty() {
                small { "{hint}" }
            }
        }
    }
}

/// Keep a trailing newline while editing, but an empty field has no entries.
pub fn lines(text: String) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').map(str::to_owned).collect()
    }
}

#[component]
pub fn Lines(
    label: &'static str,
    value: String,
    #[props(default = "")] hint: &'static str,
    #[props(default = "")] placeholder: &'static str,
    changed: EventHandler<String>,
) -> Element {
    rsx! {
        label { class: "field",
            span { class: "label", "{label}" }
            textarea {
                rows: "4",
                value,
                placeholder,
                spellcheck: "false",
                oninput: move |e| changed.call(e.value()),
            }
            if !hint.is_empty() {
                small { "{hint}" }
            }
        }
    }
}

#[component]
pub fn Number(
    label: &'static str,
    value: u64,
    #[props(default = "")] hint: &'static str,
    #[props(default = false)] disabled: bool,
    changed: EventHandler<u64>,
) -> Element {
    rsx! {
        NumberInput {
            label,
            value: value.to_string(),
            hint,
            disabled,
            changed: move |text: String| {
                if let Ok(number) = text.parse() {
                    changed.call(number);
                }
            },
        }
    }
}

/// A numeric field can be temporarily empty while its value is being edited.
#[component]
pub fn NumberInput(
    label: &'static str,
    value: String,
    #[props(default = "")] hint: &'static str,
    #[props(default = false)] disabled: bool,
    #[props(default = false)] invalid: bool,
    changed: EventHandler<String>,
) -> Element {
    rsx! {
        label { class: "field",
            span { class: "label", "{label}" }
            input {
                r#type: "number",
                disabled,
                min: "0",
                step: "1",
                value,
                "aria-invalid": if invalid { "true" },
                oninput: move |e| changed.call(e.value()),
            }
            if invalid {
                small { class: "red", "Enter a whole number in range." }
            }
            if !hint.is_empty() {
                small { "{hint}" }
            }
        }
    }
}

#[component]
pub fn Check(
    #[props(default = false)] disabled: bool,
    #[props(default = false)] mixed: bool,
    label: &'static str,
    value: bool,
    #[props(default = "")] hint: &'static str,
    changed: EventHandler<bool>,
) -> Element {
    rsx! {
        label { class: "check",
            input {
                r#type: "checkbox",
                disabled,
                "aria-checked": if mixed { "mixed" },
                checked: value,
                onchange: move |e| changed.call(e.checked()),
            }
            span {
                span { class: "label", "{label}" }
                if !hint.is_empty() {
                    small { "{hint}" }
                }
            }
        }
    }
}

#[component]
pub fn Select<T: Copy + PartialEq + Display + 'static>(
    label: &'static str,
    value: T,
    items: &'static [T],
    #[props(default = "")] hint: &'static str,
    changed: EventHandler<T>,
) -> Element {
    let index = items.iter().position(|v| *v == value).unwrap_or(0);
    rsx! {
        label { class: "field",
            span { class: "label", "{label}" }
            select {
                value: "{index}",
                onchange: move |e| {
                    if let Ok(index) = e.value().parse::<usize>() && let Some(v) = items.get(index) {
                        changed.call(*v);
                    }
                },
                for (i, item) in items.iter().enumerate() {
                    option { value: "{i}", selected: i == index, "{item}" }
                }
            }
            if !hint.is_empty() {
                small { "{hint}" }
            }
        }
    }
}

#[component]
pub fn Folder(
    label: &'static str,
    value: String,
    placeholder: &'static str,
    changed: EventHandler<String>,
) -> Element {
    rsx! {
        label { class: "field",
            span { class: "label", "{label}" }
            div { class: "folder-select",
                input {
                    r#type: "text",
                    value: "{value}",
                    placeholder,
                    spellcheck: "false",
                    oninput: move |e| changed.call(e.value()),
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |e| {
                        e.prevent_default();
                        let start = value.clone();
                        spawn(async move {
                            let mut picker = rfd::AsyncFileDialog::new().set_title(label);
                            if !start.is_empty() {
                                picker = picker.set_directory(start);
                            }
                            if let Some(p) = picker.pick_folder().await {
                                changed.call(p.path().to_string_lossy().into_owned());
                            }
                        });
                    },
                    Icon { name: "folder", size: 16 }
                    "Browse"
                }
            }
        }
    }
}

#[component]
pub fn Empty(title: &'static str, text: &'static str, icon: &'static str) -> Element {
    rsx! {
        div { class: "empty-small",
            div { class: "soft-icon",
                Icon { name: icon, size: 23 }
            }
            h3 { "{title}" }
            p { "{text}" }
        }
    }
}
fn page_bounds(total: usize, size: usize) -> (usize, usize) {
    let pages = total.div_ceil(size);
    (pages, pages.saturating_sub(1) * size)
}

#[component]
pub fn Pager(offset: Signal<usize>, total: usize, #[props(default = 50)] size: usize) -> Element {
    let (pages, last) = page_bounds(total, size);
    let current = offset().min(last);
    rsx! {
        if pages > 1 {
            div { class: "pager",
                button {
                    class: "btn tiny",
                    title: "First page",
                    "aria-label": "First page",
                    disabled: current == 0,
                    onclick: move |_| offset.set(0),
                    Icon { name: "first", size: 16 }
                }
                button {
                    class: "btn tiny",
                    title: "Previous page",
                    "aria-label": "Previous page",
                    disabled: current == 0,
                    onclick: move |_| offset.set(current.saturating_sub(size)),
                    Icon { name: "back", size: 16 }
                }
                span { "Page {current / size + 1} of {pages}" }
                button {
                    class: "btn tiny",
                    title: "Next page",
                    "aria-label": "Next page",
                    disabled: current == last,
                    onclick: move |_| offset.set(current.saturating_add(size)),
                    Icon { name: "next", size: 16 }
                }
                button {
                    class: "btn tiny",
                    title: "Last page",
                    "aria-label": "Last page",
                    disabled: current == last,
                    onclick: move |_| offset.set(last),
                    Icon { name: "last", size: 16 }
                }
            }
        }
    }
}

#[test]
fn last_page_starts_at_the_final_nonempty_chunk() {
    assert_eq!(page_bounds(0, 50), (0, 0));
    assert_eq!(page_bounds(50, 50), (1, 0));
    assert_eq!(page_bounds(51, 50), (2, 50));
    assert_eq!(page_bounds(150, 50), (3, 100));
    assert_eq!(page_bounds(201, 100), (3, 200));
}
