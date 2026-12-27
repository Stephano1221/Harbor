mod advanced;
mod folders;
mod policy;

use crate::{
    history::Plan,
    widgets::{Badge, bytes},
};
use crate::{
    icons::Icon,
    state::{Page, Ui, blocking},
};
use dioxus::prelude::*;
use harbor_core::{Control, Job, Mode, Options, Report, Uuid};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Section {
    Folders,
    Schedule,
    Selection,
    Copy,
    History,
    Safety,
    Devices,
    Automation,
    Advanced,
}
const SECTIONS: &[(Section, &str, &str)] = &[
    (Section::Folders, "folder", "Folders"),
    (Section::Schedule, "time", "Schedule"),
    (Section::Selection, "filter", "File selection"),
    (Section::Copy, "sliders", "Copy settings"),
    (Section::History, "history", "Versions"),
    (Section::Safety, "verify", "Safeguards"),
    (Section::Devices, "drive", "Devices"),
    (Section::Automation, "bolt", "Automation"),
    (Section::Advanced, "code", "Advanced"),
];

#[derive(Clone, Copy)]
struct Draft {
    job: Signal<Job>,
    selected: Signal<Section>,
    initial_toml: Signal<Option<String>>,
    raw: Signal<AdvancedText>,
    error: Signal<String>,
    saving: Signal<bool>,
    original: Signal<Option<Job>>,
    previewing: Signal<Option<Control>>,
    preview: Signal<Option<Report>>,
}

/// Reset affects only the text edited since entering Advanced. The footer
/// saves the entire job, including unsaved changes from other sections.
#[derive(Default)]
struct AdvancedText {
    on_entry: String,
    text: String,
}

impl AdvancedText {
    fn new(options: &Options) -> Result<Self, toml::ser::Error> {
        let text = toml::to_string_pretty(options)?;
        Ok(Self {
            on_entry: text.clone(),
            text,
        })
    }

    fn changed(&self) -> bool {
        self.text != self.on_entry
    }

    fn reset(&mut self) {
        self.text.clone_from(&self.on_entry);
    }
}

fn use_draft(initial: &Job, original: Option<&Job>) -> Draft {
    Draft {
        original: use_signal(|| original.cloned()),
        previewing: use_signal(|| None),
        preview: use_signal(|| None),
        job: use_signal(|| initial.clone()),
        selected: use_signal(|| Section::Folders),
        initial_toml: use_signal(|| toml::to_string_pretty(&initial.options).ok()),
        raw: use_signal(AdvancedText::default),
        error: use_signal(String::new),
        saving: use_signal(|| false),
    }
}

impl Draft {
    fn changed(self, initial: &Job, imported: bool) -> bool {
        // Imports start with unsaved contents. A duplicate has a new ID.
        if imported {
            return true;
        }
        let job = self.job.read();
        if *self.selected.read() == Section::Advanced {
            let raw = self.raw.read();
            if raw.changed() {
                // The user can undo a change from a different tab in TOML.
                // Compare the text without parsing on every keystroke.
                if self.initial_toml.peek().as_ref() != Some(&raw.text) {
                    return true;
                }
                let mut restored = job.clone();
                restored.options.clone_from(&initial.options);
                return restored != *initial;
            }
        }
        *job != *initial
    }

    /// Preview and validation operate on a copy. Neither should silently
    /// accept edits or move the reset point in the Advanced editor.
    fn read_job(mut self) -> Option<Job> {
        self.error.set(String::new());
        let mut job = self.job.peek().clone();
        let section = *self.selected.peek();
        if section == Section::Advanced {
            let raw = self.raw.peek();
            if raw.changed() {
                match toml::from_str(&raw.text) {
                    Ok(options) => job.options = options,
                    Err(e) => {
                        self.error.set(e.to_string());
                        return None;
                    }
                }
            }
        } else {
            normalize(&mut job.options, section);
        }
        Some(job)
    }

    fn section(mut self, key: Section) {
        if key == *self.selected.peek() {
            return;
        }
        let Some(job) = self.read_job() else { return };
        if key == Section::Advanced {
            match AdvancedText::new(&job.options) {
                Ok(text) => self.raw.set(text),
                Err(e) => {
                    self.error.set(e.to_string());
                    return;
                }
            }
        }
        self.job.set(job);
        self.selected.set(key);
    }

    fn save(mut self, ui: Ui, preview: bool) {
        if *self.saving.peek() || self.previewing.peek().is_some() {
            return;
        }
        let Some(mut j) = self.read_job() else { return };
        j.name = j.name.trim().to_owned();
        j.source = j.source.trim().to_owned();
        j.destination = j.destination.trim().to_owned();
        if j.name.is_empty()
            && let Some(name) = std::path::Path::new(&j.source).file_name()
        {
            j.name = name.to_string_lossy().into_owned();
        }
        if let Err(e) = j.validate() {
            self.error.set(format!("{e:#}"));
            return;
        }
        let home = ui.data();
        if preview {
            let ctl = Control::default();
            self.previewing.set(Some(ctl.clone()));
            // An unsaved change to log retention must never prune the existing
            // history. The preview creates just a report and a read-only plan.
            j.options.logging.keep_runs = 0;
            j.options.logging.keep_days = 0;
            spawn(async move {
                let result = blocking(move || home.run(&j, Mode::Preview, ctl)).await;
                self.previewing.set(None);
                match result {
                    Ok(report) => self.preview.set(Some(report)),
                    Err(e) => self.error.set(e),
                }
            });
            return;
        }
        self.saving.set(true);
        let original = self.original.peek().clone();
        spawn(async move {
            let saved = j.clone();
            match blocking(move || home.save_draft(original, saved)).await {
                Ok(()) => {
                    ui.refresh().await;
                    ui.go(Page::Detail(j.id));
                    ui.close();
                }
                Err(e) => {
                    self.saving.set(false);
                    self.error.set(e);
                }
            }
        });
    }
}

#[component]
pub fn Editor(initial: Job, imported: bool) -> Element {
    let ui = use_context::<Ui>();
    let mut draft = use_draft(&initial, ui.model.peek().job(initial.id));
    let existing = draft.original.read().is_some();
    use_drop(move || {
        if let Some(c) = draft.previewing.peek().as_ref() {
            c.cancel();
        }
    });
    let section = *draft.selected.read();
    let saving = *draft.saving.read();
    let problem = draft.error.read().clone();
    let mut job = draft.job;
    let enabled = job.read().enabled;
    let changed = draft.changed(&initial, imported);
    let save_disabled = saving || !changed;
    if let Some(control) = draft.previewing.read().clone() {
        let model = ui.model.read();
        let active = model.active(job.read().id);
        return rsx! {
            div { class: "overlay",
                div {
                    class: "dialog confirm",
                    role: "dialog",
                    "aria-modal": "true",
                    h2 { "Previewing backup" }
                    p { "Reading the selected folders. No backup files will be changed." }
                    if let Some(run) = active {
                        small { class: "truncate",
                            "{run.progress.phase:?} · {run.progress.processed} entries"
                        }
                    }
                    div { class: "track",
                        div { class: "bar pulse" }
                    }
                    div { class: "actions end",
                        button { class: "btn", onclick: move |_| control.cancel(), "Stop preview" }
                    }
                }
            }
        };
    }
    if let Some(report) = draft.preview.read().clone() {
        let s = &report.stats;
        return rsx! {
            div { class: "overlay",
                div {
                    class: "dialog editor",
                    role: "dialog",
                    "aria-modal": "true",
                    header { class: "dialog-head",
                        h2 { "Backup preview" }
                        div { class: "spacer" }
                        Badge { status: report.outcome }
                    }
                    div { class: "preview-content",
                        h3 { "{report.name}" }
                        p { class: "subtitle",
                            if changed { "Your edits are still unsaved. " }
                            "The plan will be checked again when the backup runs."
                        }
                        div { class: if report.successful() { "callout" } else { "callout warning" },
                            strong { "{report.message}" }
                            div { class: "spacer" }
                            span { "{bytes(s.planned_bytes)} planned" }
                        }
                        Plan {
                            id: report.job,
                            busy: false,
                            expected: report.id,
                        }
                    }
                    footer { class: "dialog-foot",
                        button {
                            class: "btn",
                            disabled: saving,
                            onclick: move |_| draft.preview.set(None),
                            Icon { name: "back", size: 15 }
                            "Back to editor"
                        }
                        div { class: "spacer" }
                        if report.successful() {
                            button {
                                class: "btn primary",
                                disabled: save_disabled,
                                onclick: move |_| {
                                    draft.preview.set(None);
                                    draft.save(ui, false);
                                },
                                if existing {
                                    "Save changes"
                                } else {
                                    "Save backup"
                                }
                            }
                        }
                    }
                }
            }
        };
    }
    rsx! {
        div { class: "overlay",
            div {
                class: "dialog editor",
                role: "dialog",
                "aria-modal": "true",
                header { class: "dialog-head",
                    h2 {
                        if existing {
                            "Edit backup"
                        } else if imported {
                            "Import backup"
                        } else {
                            "New backup"
                        }
                    }
                    div { class: "spacer" }
                    label { class: "toggle",
                        input {
                            r#type: "checkbox",
                            checked: enabled,
                            onchange: move |e| job.write().enabled = e.checked(),
                        }
                        span {}
                        "Enabled"
                    }
                    button {
                        class: "icon-btn",
                        title: "Close",
                        disabled: saving,
                        onclick: move |_| ui.close(),
                        Icon { name: "x", size: 21 }
                    }
                }
                div { class: "editor-body",
                    nav { class: "editor-nav",
                        for &(key, icon, label) in SECTIONS {
                            button {
                                class: if section == key { "editor-tab active" } else { "editor-tab" },
                                onclick: move |_| draft.section(key),
                                Icon { name: icon, size: 17 }
                                "{label}"
                            }
                        }
                    }
                    div { class: "editor-content", key: "{section:?}",
                        if imported && section == Section::Folders {
                            div { class: "callout warning",
                                "Imported jobs start disabled. Review hooks, folders and removal settings before running or enabling this backup."
                            }
                        }
                        match section {
                            Section::Folders => rsx! {
                                folders::Folders { job }
                            },
                            Section::Schedule => rsx! {
                                folders::SchedulePage { job }
                            },
                            Section::Selection => rsx! {
                                folders::Selection { job }
                            },
                            Section::Copy => rsx! {
                                policy::CopySettings { job }
                            },
                            Section::History => rsx! {
                                policy::HistorySettings { job }
                            },
                            Section::Safety => rsx! {
                                policy::SafetySettings { job }
                            },
                            Section::Devices => rsx! {
                                advanced::Devices { job }
                            },
                            Section::Automation => rsx! {
                                advanced::Automation { job }
                            },
                            Section::Advanced => rsx! {
                                advanced::Advanced { raw: draft.raw, error: draft.error, saving }
                            },
                        }
                    }
                }
                if !problem.is_empty() {
                    div { class: "editor-error", role: "alert",
                        Icon { name: "warning" }
                        pre { "{problem}" }
                        button {
                            class: "icon-btn",
                            onclick: move |_| draft.error.set(String::new()),
                            Icon { name: "x" }
                        }
                    }
                }
                footer { class: "dialog-foot",
                    if existing {
                        button {
                            class: "text-btn",
                            disabled: saving,
                            onclick: move |_| {
                                let Some(mut j) = draft.read_job() else { return };
                                j.id = Uuid::new_v4();
                                j.name = format!("{} copy", j.name);
                                j.enabled = false;
                                job.set(j);
                                draft.original.set(None);
                                draft.selected.set(Section::Folders);
                            },
                            Icon { name: "folders", size: 16 }
                            "Duplicate"
                        }
                    }
                    div { class: "spacer" }
                    button {
                        class: "btn",
                        disabled: saving,
                        onclick: move |_| ui.close(),
                        "Cancel"
                    }
                    button {
                        class: "btn",
                        disabled: saving,
                        onclick: move |_| draft.save(ui, true),
                        Icon { name: "preview", size: 16 }
                        "Preview"
                    }
                    button {
                        class: "btn primary",
                        disabled: save_disabled,
                        onclick: move |_| draft.save(ui, false),
                        if saving {
                            "Saving…"
                        } else if existing {
                            "Save changes"
                        } else {
                            "Save backup"
                        }
                    }
                }
            }
        }
    }
}

fn normalize(options: &mut Options, section: Section) {
    let rules = |values: &mut Vec<String>| {
        values.retain(|v| !v.trim().is_empty());
    };
    match section {
        Section::Selection => {
            rules(&mut options.scan.include);
            rules(&mut options.scan.exclude);
        }
        Section::Safety => rules(&mut options.safety.blocked_patterns),
        Section::Schedule => {
            let times = &mut options.schedule.times;
            for time in times.iter_mut() {
                *time = time.trim().to_owned();
            }
            rules(times);
        }
        Section::Automation => {
            let x = &mut options.execution;
            for args in [&mut x.before, &mut x.after] {
                if args.last().is_some_and(String::is_empty) {
                    args.pop();
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::lines;

    fn with_draft(check: impl FnOnce(&Job, Draft)) {
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::ROOT, || {
            let mut initial = Job::default();
            initial.options.schedule.trigger = harbor_core::config::Trigger::Realtime;
            check(&initial, use_draft(&initial, None));
        });
    }

    #[test]
    fn advanced_text_undo_reset_and_failed_parse_are_not_commits() {
        with_draft(|initial, mut draft| {
            assert!(!draft.changed(initial, false));
            draft.section(Section::Advanced);
            assert!(!draft.raw.peek().changed());
            assert!(!draft.changed(initial, false));
            draft.raw.write().text.push('[');
            assert!(draft.changed(initial, false));
            assert!(draft.read_job().is_none());
            assert!(!draft.error.peek().is_empty());
            draft.raw.write().text.pop();
            assert!(!draft.changed(initial, false));
            draft.raw.write().text = "[schedule]\ntrigger = 'manual'".into();
            let preview = draft.read_job().unwrap();
            assert_ne!(preview.options.schedule, initial.options.schedule);
            assert_eq!(*draft.job.peek(), *initial);
            assert!(draft.raw.peek().changed());
            draft.raw.write().reset();
            assert!(!draft.raw.peek().changed());
            assert!(!draft.changed(initial, false));
        });
    }

    #[test]
    fn advanced_can_undo_an_option_from_another_tab() {
        with_draft(|initial, mut draft| {
            draft.job.write().options.source_device.track_letter = false;
            draft.section(Section::Advanced);
            assert!(draft.changed(initial, false));
            assert!(!draft.raw.peek().changed());

            draft.raw.write().text = toml::to_string_pretty(&initial.options).unwrap();
            assert!(draft.raw.peek().changed());
            assert!(!draft.changed(initial, false));
            assert_eq!(draft.read_job().unwrap(), *initial);
            draft.job.write().enabled = !initial.enabled;
            assert!(draft.changed(initial, false));
            draft.job.write().enabled = initial.enabled;
            draft.raw.write().reset();
            assert!(draft.changed(initial, false));
        });
    }

    #[test]
    fn resetting_advanced_edits_keeps_the_rest_of_the_job() {
        with_draft(|initial, mut draft| {
            draft.job.write().name = "First draft".into();
            draft.job.write().options.scan.exclude = vec!["*.tmp".into()];
            draft.section(Section::Advanced);
            assert!(draft.changed(initial, false));
            assert!(!draft.raw.peek().changed());
            draft.raw.write().text.clear();
            draft.raw.write().reset();
            draft.section(Section::Folders);
            assert!(draft.changed(initial, false));
            assert_eq!(draft.job.peek().name, "First draft");
            assert_eq!(draft.job.peek().options.scan.exclude, ["*.tmp"]);
            draft.job.set(initial.clone());
            assert!(!draft.changed(initial, false));
        });
    }

    #[test]
    fn switching_sections_keeps_options_and_imports_and_copies_can_be_saved() {
        with_draft(|initial, mut draft| {
            assert!(draft.changed(initial, true));
            draft.section(Section::Advanced);
            draft.raw.write().text = "[schedule]\ntrigger = 'manual'".into();
            draft.section(Section::Advanced);
            assert!(draft.raw.peek().changed());
            draft.section(Section::Schedule);
            assert!(draft.changed(initial, false));
            assert_ne!(draft.job.peek().options.schedule, initial.options.schedule);
            draft.job.set(initial.clone());
            assert!(!draft.changed(initial, false));
            draft.job.write().id = Uuid::new_v4();
            assert!(draft.changed(initial, false));
        });
    }

    #[test]
    fn multiline_fields_survive_editing() {
        let mut options = Options::default();
        options.scan.include = lines("*.txt\n".into());
        assert_eq!(options.scan.include.join("\n"), "*.txt\n");
        options.scan.include = lines("*.txt\n\n*.docx\n".into());
        normalize(&mut options, Section::Selection);
        assert_eq!(options.scan.include, ["*.txt", "*.docx"]);
        options.execution.before = lines("program.exe\n first \n\nfinal\n".into());
        normalize(&mut options, Section::Automation);
        assert_eq!(
            options.execution.before,
            ["program.exe", " first ", "", "final"]
        );
    }
}

#[component]
fn Marker(mut job: Signal<Job>, source: bool) -> Element {
    use crate::widgets::TextField;
    let j = job.read();
    let device = if source {
        &j.options.source_device
    } else {
        &j.options.destination_device
    };
    let label = if source {
        "Source canary file"
    } else {
        "Required destination marker"
    };
    let mut message = use_signal(String::new);
    let mut busy = use_signal(|| false);
    rsx! {
        TextField {
            label,
            value: device.marker.clone(),
            placeholder: "Relative path, e.g. sentinel.txt",
            changed: move |v| {
                let options = &mut job.write().options;
                let d = if source {
                    &mut options.source_device
                } else {
                    &mut options.destination_device
                };
                d.marker = v;
                if d.marker.is_empty() {
                    d.marker_hash.clear();
                }
                message.set(String::new());
            },
        }
        if !device.marker.is_empty() {
            TextField {
                label: "Expected BLAKE3 hash",
                value: device.marker_hash.clone(),
                placeholder: "Optional, 64 hexadecimal characters",
                changed: move |v| {
                    let options = &mut job.write().options;
                    let d = if source {
                        &mut options.source_device
                    } else {
                        &mut options.destination_device
                    };
                    d.marker_hash = v;
                },
            }
            div { class: "actions",
                button {
                    class: "btn tiny",
                    disabled: busy(),
                    onclick: move |_| {
                        let snapshot = job.peek().clone();
                        let input = snapshot.clone();
                        busy.set(true);
                        spawn(async move {
                            let result = blocking(move || harbor_core::paths::marker_digest(
                                    &input,
                                    source,
                                ))
                                .await;
                            busy.set(false);
                            if *job.peek() != snapshot {
                                message.set("Job changed. Read the marker again.".into());
                                return;
                            }
                            match result {
                                Ok(hash) => {
                                    let options = &mut job.write().options;
                                    let d = if source {
                                        &mut options.source_device
                                    } else {
                                        &mut options.destination_device
                                    };
                                    d.marker_hash = hash;
                                    message.set("Current content recorded".into());
                                }
                                Err(e) => message.set(e),
                            }
                        });
                    },
                    if busy() {
                        "Reading…"
                    } else {
                        "Use current hash"
                    }
                }
                small { "{message}" }
            }
        }
    }
}
