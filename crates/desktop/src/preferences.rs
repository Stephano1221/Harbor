use crate::{
    icons::Icon,
    state::{PreferenceSave, Ui, blocking},
    widgets::*,
};
use dioxus::{core::spawn_forever, prelude::*};
use harbor_core::config::{Preferences, Transport};
use std::{collections::BTreeMap, fmt::Display, str::FromStr};

struct PreferenceForm {
    original: Preferences,
    values: Preferences,
    // Retain only edits that cannot yet be represented in Preferences.
    incomplete: BTreeMap<(usize, &'static str), String>,
    error: Option<String>,
}

impl PreferenceForm {
    fn new(original: Preferences) -> Self {
        Self {
            values: original.clone(),
            original,
            incomplete: BTreeMap::new(),
            error: None,
        }
    }

    fn changed(&self) -> bool {
        !self.incomplete.is_empty() || self.values != self.original
    }

    fn can_save(&self, startup_changed: bool) -> bool {
        self.incomplete.is_empty() && (startup_changed || self.values != self.original)
    }

    fn incomplete_on(&self, tab: usize) -> bool {
        self.incomplete.keys().any(|&(index, _)| index == tab)
    }

    fn edit(&mut self) -> &mut Preferences {
        self.error = None;
        &mut self.values
    }

    fn number<T: FromStr>(&mut self, field: (usize, &'static str), text: String) -> Option<T> {
        self.error = None;
        match text.parse() {
            Ok(value) => {
                self.incomplete.remove(&field);
                Some(value)
            }
            Err(_) => {
                self.incomplete.insert(field, text);
                None
            }
        }
    }

    fn committed(&mut self, submitted: &Preferences, saved: &Preferences) {
        // Preserve edits made during the write. The save removes blank
        // recipient lines and incorporates the scheduler's current pause.
        if self.values.mail.recipients == submitted.mail.recipients {
            self.values
                .mail
                .recipients
                .clone_from(&saved.mail.recipients);
        }
        self.values.paused = saved.paused;
        self.original.clone_from(saved);
        self.error = None;
    }
}

#[component]
fn PreferenceNumber<T: Copy + PartialEq + Display + FromStr + 'static>(
    mut form: Signal<PreferenceForm>,
    tab: usize,
    label: &'static str,
    value: T,
    #[props(default = "")] hint: &'static str,
    changed: EventHandler<T>,
) -> Element {
    let state = form.read();
    let field = (tab, label);
    let incomplete = state.incomplete.get(&field);
    rsx! {
        NumberInput {
            label,
            value: incomplete.cloned().unwrap_or_else(|| value.to_string()),
            hint,
            invalid: incomplete.is_some(),
            changed: move |text| {
                let parsed = form.write().number(field, text);
                if let Some(value) = parsed {
                    changed.call(value);
                }
            },
        }
    }
}

#[component]
pub fn PreferencesPage() -> Element {
    let ui = use_context::<Ui>();
    let mut form = use_signal(|| PreferenceForm::new(ui.model.peek().config.preferences.clone()));
    #[cfg(windows)]
    let load_startup =
        move || harbor_platform::Startup::load(ui.data().path()).map_err(|e| format!("{e:#}"));
    #[cfg(windows)]
    let mut startup = use_signal(load_startup);
    #[cfg(windows)]
    let startup_changed = startup.read().as_ref().is_ok_and(|s| s.changed());
    #[cfg(not(windows))]
    let startup_changed = false;
    let mut save = ui.preference_save;
    let saving = *save.read() != PreferenceSave::Idle;
    // A page reopened during a save may have read the previous Run entry.
    #[cfg(windows)]
    use_effect(move || {
        if *save.read() == PreferenceSave::Idle
            && !startup.peek().as_ref().is_ok_and(|s| s.changed())
        {
            startup.set(load_startup());
        }
    });
    // An untouched form follows a save that finished while this page was
    // being reopened. Never overwrite a draft with a background refresh.
    use_effect(move || {
        let committed = &ui.model.read().config.preferences;
        let refresh = {
            let current = form.read();
            !current.changed() && current.original != *committed
        };
        if refresh && *save.read() == PreferenceSave::Idle {
            form.set(PreferenceForm::new(committed.clone()));
        }
    });
    let mut tab = use_signal(|| 0usize);
    let current = tab();
    let snapshot = form.read();
    let p = &snapshot.values;
    let mail = &p.mail;
    #[cfg(windows)]
    let sign_in = match &*startup.read() {
        Ok(entry) => rsx! {
            Check {
                label: "Launch Harbor when I sign in to Windows",
                hint: {
                    if entry.other_copy_or_profile() {
                        "Another copy or profile of Harbor is launching at sign-in. Click once to turn it off or twice to use this copy and profile."
                    } else {
                        "Use this copy of Harbor and this profile for your Windows account."
                    }
                },
                value: entry.enabled(),
                mixed: entry.other_copy_or_profile(),
                disabled: saving,
                changed: move |v| {
                    if let Ok(entry) = &mut *startup.write() {
                        entry.set_enabled(v);
                    }
                    form.write().error = None;
                },
            }
        },
        Err(error) => rsx! { small { class: "red", "{error}" } },
    };
    #[cfg(not(windows))]
    let sign_in: Element = rsx! {};
    let close_hint = match (snapshot.original.close_to_tray, p.close_to_tray) {
        (true, true) => "Closing hides Harbor. Reopen it from the notification area.",
        (false, false) => "Closing exits Harbor and stops its desktop scheduler.",
        (true, false) => "Click 'Save changes' to exit Harbor when you close the window.",
        (false, true) => "Click 'Save changes' to keep Harbor running when you close the window.",
    };
    let path = crate::paths::label(&ui.data().config_path());
    let version = harbor_core::HARBOR_VERSION;
    let mut message = use_signal(String::new);
    let mut release = use_signal(|| None::<harbor_core::Release>);
    let downloading = use_signal(|| false);
    rsx! {
        header { class: "page-head",
            h1 { "Preferences" }
            div { class: "actions",
                button {
                    class: "btn",
                    disabled: saving || !(snapshot.changed() || startup_changed),
                    onclick: move |_| {
                        #[cfg(windows)]
                        startup.set(load_startup());
                        form.set(PreferenceForm::new(ui.model.peek().config.preferences.clone()));
                    },
                    "Reset"
                }
                button {
                    class: "btn primary",
                    disabled: saving || !snapshot.can_save(startup_changed),
                    onclick: move |_| {
                        if *save.peek() != PreferenceSave::Idle || !form.peek().can_save(startup_changed) {
                            return;
                        }
                        let home = ui.data();
                        let before = form.peek().original.clone();
                        let submitted = form.peek().values.clone();
                        let mut draft = submitted.clone();
                        draft.mail.recipients.retain(|r| !r.trim().is_empty());
                        #[cfg(windows)]
                        let registration = startup.peek().clone().ok();
                        save.set(PreferenceSave::Saving);
                        spawn_forever(async move {
                            let result = blocking(move || {
                                let persist = || home.save_preferences(before, draft);
                                #[cfg(windows)]
                                if let Some(entry) = registration {
                                    return entry.save_with(persist);
                                }
                                persist()
                            }).await;
                            let close = *save.peek() == PreferenceSave::ClosePending;
                            save.set(PreferenceSave::Idle);
                            match result {
                                Ok(saved) => {
                                    #[cfg(windows)]
                                    if startup_changed && let Ok(mut state) = startup.try_write() {
                                        *state = load_startup();
                                    }
                                    let keep_running = saved.close_to_tray;
                                    if let Ok(mut current) = form.try_write() {
                                        current.committed(&submitted, &saved);
                                    }
                                    ui.preferences_saved(saved);
                                    if close && !keep_running {
                                        ui.quit_now();
                                    } else {
                                        ui.notify("Preferences saved", false, None);
                                    }
                                }
                                Err(e) => {
                                    if close {
                                        ui.show();
                                    }
                                    if let Ok(mut current) = form.try_write() {
                                        current.error = Some(e);
                                    } else {
                                        ui.notify(e, true, None);
                                    }
                                }
                            }
                        });
                    },
                    Icon { name: "check", size: 17 }
                    if saving { "Saving…" } else { "Save changes" }
                }
            }
        }
        if let Some(error) = &snapshot.error {
            div { class: "editor-error", role: "alert",
                Icon { name: "warning" }
                pre { "{error}" }
                button { class: "icon-btn", title: "Dismiss", onclick: move |_| form.write().error = None,
                    Icon { name: "x" }
                }
            }
        }
        div { class: "scroller",
            div { class: "tabs pref-tabs",
                for (index, label) in ["General", "Email reports", "Updates"].into_iter().enumerate() {
                    button {
                        class: if current == index { "tab current" } else { "tab" },
                        onclick: move |_| tab.set(index),
                        "{label}"
                        if snapshot.incomplete_on(index) {
                            span {
                                class: "red",
                                role: "img",
                                "aria-label": "Check numeric fields",
                                title: "Enter valid numbers on this tab to save changes.",
                                Icon { name: "warning", size: 15 }
                            }
                        }
                    }
                }
            }
            div { class: "form-stack settings-form",
                match current {
                    0 => rsx! {
                        h3 { "Desktop" }
                        {sign_in}
                        Check {
                            label: "Start Harbor in the tray",
                            hint: "Start without a window or taskbar button. Click the tray icon to open Harbor.",
                            value: p.start_in_tray,
                            changed: move |v| form.write().edit().start_in_tray = v,
                        }
                        Check {
                            label: "Keep Harbor running in the tray when the window closes",
                            value: p.close_to_tray,
                            hint: close_hint,
                            changed: move |v| form.write().edit().close_to_tray = v,
                        }
                        hr {}
                        h3 { "Scheduler" }
                        div { class: "grid two",
                            PreferenceNumber {
                                form,
                                tab: current,
                                label: "Concurrent jobs",
                                value: p.concurrent,
                                hint: "One to 32. Named queues still run serially.",
                                changed: move |v| form.write().edit().concurrent = v,
                            }
                            PreferenceNumber {
                                form,
                                tab: current,
                                label: "Check connections every (s)",
                                value: p.probe_secs,
                                changed: move |v| form.write().edit().probe_secs = v,
                            }
                        }
                        PreferenceNumber {
                            form,
                            tab: current,
                            label: "Scheduler tick (s)",
                            value: p.tick_secs,
                            changed: move |v| form.write().edit().tick_secs = v,
                        }
                        hr {}
                        div {
                            h3 { "Configuration" }
                            p { class: "subtitle path-value", "{path}" }
                        }
                        div { class: "actions",
                            button { class: "btn", onclick: move |_| crate::exchange::export(ui, None),
                                Icon { name: "export", size: 16 }
                                "Export settings and jobs"
                            }
                            div { class: "spacer" }
                            button { class: "btn", onclick: move |_| ui.quit(),
                                Icon { name: "quit", size: 16 }
                                "Quit Harbor"
                            }
                        }
                    },
                    1 => rsx! {
                        div {
                            h3 { "SMTP delivery" }
                            p { class: "subtitle",
                                "Enable reports per backup under Automation. Preview runs never send email."
                            }
                        }
                        div { class: "grid two",
                            TextField {
                                label: "Server",
                                value: mail.server.clone(),
                                placeholder: "smtp.example.com",
                                changed: move |v| form.write().edit().mail.server = v,
                            }
                            PreferenceNumber {
                                form,
                                tab: current,
                                label: "Port",
                                value: mail.port,
                                changed: move |v| form.write().edit().mail.port = v,
                            }
                            Select {
                                label: "Connection",
                                items: Transport::ALL,
                                value: mail.transport,
                                changed: move |v| form.write().edit().mail.transport = v,
                            }
                            PreferenceNumber {
                                form,
                                tab: current,
                                label: "Timeout (s)",
                                value: mail.timeout_secs,
                                changed: move |v| form.write().edit().mail.timeout_secs = v,
                            }
                        }
                        TextField {
                            label: "Generic credential name",
                            value: mail.credential.clone(),
                            hint: "Use a Windows Credential Manager entry. Leave blank for a relay without authentication.",
                            changed: move |v| form.write().edit().mail.credential = v,
                        }
                        TextField {
                            label: "From",
                            value: mail.from.clone(),
                            placeholder: "backup@example.com",
                            changed: move |v| form.write().edit().mail.from = v,
                        }
                        Lines {
                            label: "Recipients",
                            value: mail.recipients.join("\n"),
                            hint: "One email address per line.",
                            changed: move |v: String| {
                                form.write().edit().mail.recipients = lines(v);
                            },
                        }
                        TextField {
                            label: "Subject prefix",
                            value: mail.subject.clone(),
                            changed: move |v| form.write().edit().mail.subject = v,
                        }
                    },
                    _ => rsx! {
                        div {
                            h3 { "Harbor Backup {version}" }
                            p { class: "subtitle",
                                "Choose where to download updates from. Updates are never installed automatically."
                            }
                        }
                        TextField {
                            label: "Update URL or local manifest path",
                            value: p.update_manifest.clone(),
                            placeholder: harbor_core::DEFAULT_UPDATE_URL,
                            changed: move |v| form.write().edit().update_manifest = v,
                        }
                        TextField {
                            label: "Channel",
                            value: p.update_channel.clone(),
                            changed: move |v| form.write().edit().update_channel = v,
                        }
                        Check {
                            label: "Check for updates when Harbor opens",
                            value: p.check_updates,
                            changed: move |v| form.write().edit().check_updates = v,
                        }
                        div { class: "actions",
                            button {
                                class: "btn",
                                onclick: move |_| {
                                    let draft = form.peek().values.clone();
                                    message.set("Checking…".into());
                                    release.set(None);
                                    spawn(async move {
                                        match blocking(move || harbor_core::check_update(&draft)).await {
                                            Ok(None) => message.set("No newer release is available.".into()),
                                            Ok(Some(r)) => {
                                                message.set(format!("Version {} is available", r.version));
                                                release.set(Some(r));
                                            }
                                            Err(e) => message.set(e),
                                        }
                                    });
                                },
                                Icon { name: "refresh", size: 15 }
                                "Check now"
                            }
                        }
                        if !message().is_empty() {
                            p { class: "subtitle", "{message}" }
                        }
                        if let Some(r) = release() {
                            p { "{r.notes}" }
                            if r.can_download() {
                                p { class: "path-value", "{r.url}" }
                                div { class: "actions",
                                    button {
                                        class: "btn",
                                        disabled: downloading(),
                                        onclick: move |_| download(r.clone(), downloading, message),
                                        "Download and verify"
                                    }
                                }
                            } else {
                                a {
                                    class: "path-value",
                                    href: "{r.url}",
                                    target: "_blank",
                                    rel: "noopener noreferrer",
                                    "{r.url}"
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

fn download(
    package: harbor_core::Release,
    mut downloading: Signal<bool>,
    mut message: Signal<String>,
) {
    spawn(async move {
        downloading.set(true);
        loop {
            let mut picker = rfd::AsyncFileDialog::new().set_title("Save Harbor executable");
            if let Some(dir) = dirs::download_dir().filter(|dir| dir.is_dir()) {
                picker = picker.set_directory(dir);
            }
            let Some(folder) = picker.pick_folder().await else {
                break;
            };
            message.set("Downloading and checking Harbor…".into());
            let release = package.clone();
            let result = tokio::task::spawn_blocking(move || release.download(folder.path())).await;
            match result {
                Ok(Ok(path)) => message.set(format!(
                    "Verified executable saved to {}. Quit Harbor before copying the update into the installation folder.",
                    crate::paths::label(&path)
                )),
                Ok(Err(error)) if error.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) => {
                    message.set(error.to_string());
                    let response = rfd::AsyncMessageDialog::new()
                        .set_level(rfd::MessageLevel::Warning)
                        .set_title("Choose another download folder")
                        .set_description(error.to_string())
                        .set_buttons(rfd::MessageButtons::OkCancel)
                        .show().await;
                    if response == rfd::MessageDialogResult::Ok {
                        continue;
                    }
                }
                Ok(Err(error)) => message.set(format!("{error:#}")),
                Err(error) => message.set(error.to_string()),
            }
            break;
        }
        downloading.set(false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_overflowing_numbers_can_be_reset_but_cannot_be_saved() {
        let mut form = PreferenceForm::new(Preferences::default());
        assert!(form.can_save(true), "a sign-in change alone can be saved");
        let jobs = (0, "Concurrent jobs");
        let port = (1, "Port");
        assert_eq!(form.number::<usize>(jobs, String::new()), None);
        assert!(form.changed());
        assert!(!form.can_save(false));
        assert!(!form.can_save(true));
        assert!(form.incomplete_on(0));
        assert!(!form.incomplete_on(1));
        assert_eq!(form.number::<u16>(port, "65536".into()), None);
        assert_eq!(form.number::<usize>(jobs, "2".into()), Some(2));
        assert!(!form.incomplete_on(0));
        assert!(form.incomplete_on(1));
        assert!(!form.can_save(false));
        assert_eq!(form.number::<u16>(port, "587".into()), Some(587));
        assert!(!form.changed());
        form.error = Some("Rejected draft".into());
        form.edit().concurrent = 3;
        assert!(form.error.is_none());
        assert!(form.can_save(false));
        assert_eq!(form.number::<usize>(jobs, String::new()), None);
        assert!(!form.can_save(false));
        let reset = PreferenceForm::new(form.original);
        assert!(!reset.changed());
        assert_eq!(reset.values.concurrent, 2);
    }

    #[test]
    fn changing_and_reverting_preferences_across_tabs_returns_to_clean() {
        let defaults = Preferences::default();
        let mut form = PreferenceForm::new(defaults.clone());
        assert!(!form.changed());
        form.values.close_to_tray = !defaults.close_to_tray;
        assert!(form.changed());
        form.values.update_channel = "beta".into();
        form.values.close_to_tray = defaults.close_to_tray;
        assert!(form.changed());
        form.values.update_channel = defaults.update_channel;
        assert!(!form.changed());
        form.values.mail.recipients = lines("one@example.org".into());
        assert!(form.changed());
        form.values.mail.recipients = lines(String::new());
        assert!(!form.changed());
    }

    #[test]
    fn saved_form_tracks_normalized_recipients_and_external_pause() {
        let mut form = PreferenceForm::new(Preferences::default());
        form.values.mail.recipients = lines("one@example.org\n".into());
        let submitted = form.values.clone();
        let mut saved = submitted.clone();
        saved.mail.recipients.pop();
        saved.paused = true;
        form.committed(&submitted, &saved);
        assert!(!form.changed());
        assert_eq!(form.values, saved);
    }

    #[test]
    fn edits_during_save_survive_the_commit_and_remain_unsaved() {
        let mut form = PreferenceForm::new(Preferences::default());
        form.values.concurrent = 3;
        let submitted = form.values.clone();
        form.values.concurrent = 4;
        form.values.mail.recipients = lines("late@example.org".into());
        form.committed(&submitted, &submitted);
        assert!(form.changed());
        assert_eq!(form.values.concurrent, 4);
        assert_eq!(form.values.mail.recipients, ["late@example.org"]);
        assert_eq!(form.original.concurrent, 3);
    }
}
