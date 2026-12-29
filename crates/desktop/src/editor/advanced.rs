use super::AdvancedText;
use crate::{icons::Icon, state::blocking, widgets::*};
use dioxus::prelude::*;
use harbor_core::{
    Job, Options,
    config::{Eject, Endpoint, IoProfile, MailWhen, REFERENCE},
};

#[component]
pub(super) fn Devices(job: Signal<Job>) -> Element {
    rsx! {
        div { class: "form-stack",
            Device { job, source: true }
            hr {}
            Device { job, source: false }
        }
    }
}

#[component]
fn Device(mut job: Signal<Job>, source: bool) -> Element {
    let j = job.read();
    let endpoint = if source {
        &j.options.source_device
    } else {
        &j.options.destination_device
    };
    let title = if source {
        "Source device"
    } else {
        "Destination device"
    };
    let change = move |o: &mut Options, f: &dyn Fn(&mut Endpoint)| {
        f(if source {
            &mut o.source_device
        } else {
            &mut o.destination_device
        });
    };
    let mut message = use_signal(String::new);
    rsx! {
        div { class: "form-stack",
            h3 { "{title}" }
            div { class: "grid two",
                TextField {
                    label: "Volume serial",
                    value: endpoint.volume.clone(),
                    placeholder: "Any volume",
                    changed: move |v: String| change(&mut job.write().options, &|d| d.volume = v.clone()),
                }
                button {
                    class: "btn align-field",
                    onclick: move |_| {
                        let j = job.peek().clone();
                        let folder = if source { &j.source } else { &j.destination };
                        if folder.trim().is_empty() {
                            let role = if source { "source" } else { "destination" };
                            message.set(format!("Select a {role} folder first."));
                            return;
                        }
                        spawn(async move {
                            let result = blocking(move || {
                                    let p = harbor_core::paths::expand(
                                        if source { &j.source } else { &j.destination },
                                        &j,
                                        chrono::Local::now(),
                                    )?;
                                    Ok(harbor_core::volume(&p)?.serial)
                                })
                                .await;
                            match result {
                                Ok(serial) => {
                                    change(&mut job.write().options, &|d| d.volume = serial.clone());
                                    message.set("Pinned to current drive".into());
                                }
                                Err(e) => message.set(e),
                            }
                        });
                    },
                    "Use current volume"
                }
            }
            if !message().is_empty() {
                small { "{message}" }
            }
            Check {
                label: "Track changes in drive letter",
                value: endpoint.track_letter,
                changed: move |v| change(&mut job.write().options, &|d| d.track_letter = v),
            }
            div { class: "grid two",
                Select {
                    label: "I/O profile",
                    value: endpoint.profile,
                    items: IoProfile::ALL,
                    changed: move |v| change(&mut job.write().options, &|d| d.profile = v),
                }
                Select {
                    label: "After a successful backup",
                    value: endpoint.eject,
                    items: Eject::ALL,
                    changed: move |v| change(&mut job.write().options, &|d| d.eject = v),
                }
            }
            TextField {
                label: "Share credential",
                value: endpoint.credential.clone(),
                placeholder: "Windows Credential Manager target",
                hint: "For UNC shares. Enter a generic credential name, never a password.",
                changed: move |v: String| change(&mut job.write().options, &|d| d.credential = v.clone()),
            }
            Check {
                label: "Samba compatibility",
                value: endpoint.samba,
                hint: "Tolerate rounded timestamps and unsupported Windows attributes.",
                changed: move |v| change(&mut job.write().options, &|d| d.samba = v),
            }
            if !source {
                super::Marker { job, source: false }
            }
        }
    }
}

#[component]
pub(super) fn Automation(mut job: Signal<Job>) -> Element {
    let j = job.read();
    let x = &j.options.execution;
    let log = &j.options.logging;
    rsx! {
        div { class: "form-stack",
            h3 { "Automation" }
            Check {
                label: "Keep the computer awake",
                value: x.prevent_sleep,
                changed: move |v| job.write().options.execution.prevent_sleep = v,
            }
            Check {
                label: "Ask Windows to defer shutdown",
                value: x.prevent_reboot,
                changed: move |v| job.write().options.execution.prevent_reboot = v,
            }
            Check {
                label: "Use lower worker priority",
                value: x.low_priority,
                changed: move |v| job.write().options.execution.low_priority = v,
            }
            TextField {
                label: "CPU affinity mask",
                value: x.affinity.clone(),
                placeholder: "All available processors",
                hint: "Hexadecimal mask, e.g. 0x3 for the first two processors.",
                changed: move |v| job.write().options.execution.affinity = v,
            }
            h3 { "Commands" }
            small {
                "Only use trusted programs. Enter an executable on the first line, then one argument per line. These run with the backup account’s permissions."
            }
            Lines {
                label: "Before backup",
                value: x.before.join("\n"),
                changed: move |v| job.write().options.execution.before = lines(v),
            }
            Lines {
                label: "After backup",
                value: x.after.join("\n"),
                changed: move |v| job.write().options.execution.after = lines(v),
            }
            Check {
                label: "Run the after command on failure",
                value: x.after_failure,
                changed: move |v| job.write().options.execution.after_failure = v,
            }
            h3 { "Logs and reports" }
            Select {
                label: "Email reports",
                items: MailWhen::ALL,
                value: log.email,
                hint: "Configure SMTP in Preferences.",
                changed: move |v| job.write().options.logging.email = v,
            }
            div { class: "grid two",
                Number {
                    label: "Keep recent runs",
                    value: log.keep_runs.into(),
                    changed: move |v: u64| job.write().options.logging.keep_runs = v.min(u32::MAX.into()) as u32,
                }
                Number {
                    label: "Keep logs for (days)",
                    value: log.keep_days.into(),
                    changed: move |v: u64| job.write().options.logging.keep_days = v.min(u32::MAX.into()) as u32,
                }
            }
            Check {
                label: "Log individual transfers",
                value: log.log_files,
                changed: move |v| job.write().options.logging.log_files = v,
            }
        }
    }
}

#[component]
pub(super) fn Advanced(
    mut raw: Signal<AdvancedText>,
    mut error: Signal<String>,
    saving: bool,
) -> Element {
    let mut search = use_signal(String::new);
    let term = search().trim().to_lowercase();
    let input = raw.read();
    rsx! {
        div { class: "form-stack",
            div { class: "row-head",
                h3 { "Advanced options" }
                div { class: "spacer" }
                button {
                    class: "btn tiny",
                    disabled: saving || !input.changed(),
                    onclick: move |_| {
                        raw.write().reset();
                        error.set(String::new());
                    },
                    "Reset edits"
                }
            }
            small {
                "Edit this job’s options in TOML. Harbor validates them when you switch tabs or save."
            }
            textarea {
                class: "code",
                "aria-label": "Advanced options in TOML",
                rows: "13",
                spellcheck: "false",
                value: "{input.text}",
                oninput: move |e| {
                    raw.write().text = e.value();
                    if !error.peek().is_empty() {
                        error.set(String::new());
                    }
                },
            }
            div { class: "search wide",
                Icon { name: "search", size: 16 }
                input {
                    placeholder: "Find an option or description",
                    value: "{search}",
                    oninput: move |e| search.set(e.value()),
                }
            }
            div { class: "options-help",
                for (section, values) in REFERENCE.iter().take_while(|(k, _)| *k != "preferences") {
                    for (key, help) in values
                        .iter()
                        .filter(|(k, h)| format!("{section}.{k} {h}").to_lowercase().contains(&term))
                    {
                        div {
                            code { "{section}.{key}" }
                            p { "{help}" }
                        }
                    }
                }
            }
        }
    }
}
