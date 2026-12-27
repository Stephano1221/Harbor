use crate::{icons::Icon, widgets::*};
use dioxus::prelude::*;
use harbor_core::{
    Job,
    config::{Links, Trigger},
};

#[component]
pub(super) fn Folders(mut job: Signal<Job>) -> Element {
    let j = job.read();
    let s = &j.options.schedule;
    let explanation = match s.trigger {
        Trigger::Realtime => "Runs once after saving, then when the source changes.",
        Trigger::Manual => "Only runs when you start it.",
        Trigger::Interval => "Runs periodically while Harbor or its service is active.",
        Trigger::Daily => "Uses local clock times. Adjust days and times in Schedule.",
        Trigger::Connect => "Starts when an offline disk or share becomes available.",
    };
    rsx! {
        div { class: "form-stack",
            TextField {
                label: "Backup name",
                focus: true,
                value: j.name.clone(),
                placeholder: "e.g. Family photos",
                changed: move |v| job.write().name = v,
            }
            Folder {
                label: "Source folder",
                value: j.source.clone(),
                placeholder: r"C:\Users\Me\Pictures",
                changed: move |v| job.write().source = v,
            }
            Folder {
                label: "Destination folder",
                value: j.destination.clone(),
                placeholder: r"E:\Backups\Pictures or \\server\share",
                changed: move |v| job.write().destination = v,
            }
            Select {
                label: "Run backup",
                value: s.trigger,
                items: Trigger::ALL,
                hint: explanation,
                changed: move |v| job.write().options.schedule.trigger = v,
            }
            div { class: "callout",
                Icon { name: "verify", size: 19 }
                div {
                    strong { "One-way backup" }
                    p { "Harbor copies files from source to destination. " }
                    p {
                        "{removal(j.options.plan.removal)}. "
                        if j.options.plan.version_updates {
                            "Previous file versions are saved."
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn SchedulePage(mut job: Signal<Job>) -> Element {
    let j = job.read();
    let s = &j.options.schedule;
    rsx! {
        div { class: "form-stack",
            h3 { "Schedule" }
            Select {
                label: "Run backup",
                value: s.trigger,
                items: Trigger::ALL,
                changed: move |v| job.write().options.schedule.trigger = v,
            }
            match s.trigger {
                Trigger::Daily => rsx! {
                    TextField {
                        label: "Local times",
                        value: s.times.join(","),
                        hint: "Separate 24-hour times with commas, for example 08:30, 18:00.",
                        changed: move |v: String| {
                            job.write().options.schedule.times = v.split(',').map(str::to_owned).collect();
                        },
                    }
                    Check {
                        label: "Catch up on missed runs today",
                        value: s.catch_up,
                        changed: move |v| job.write().options.schedule.catch_up = v,
                    }
                },
                Trigger::Interval => rsx! {
                    Number {
                        label: "Seconds between runs",
                        value: s.interval_secs,
                        changed: move |v| job.write().options.schedule.interval_secs = v,
                    }
                },
                Trigger::Realtime => rsx! {
                    div { class: "grid two",
                        Number {
                            label: "Settle changes for (s)",
                            value: s.debounce_secs,
                            changed: move |v| job.write().options.schedule.debounce_secs = v,
                        }
                        Number {
                            label: "Safety rescan every (s)",
                            value: s.rescan_secs,
                            changed: move |v| job.write().options.schedule.rescan_secs = v,
                        }
                    }
                },
                Trigger::Connect => rsx! {
                    Number {
                        label: "Wait after connection (s)",
                        value: s.settle_secs,
                        changed: move |v| job.write().options.schedule.settle_secs = v,
                    }
                },
                Trigger::Manual => rsx! {
                    small { "Manual jobs ignore automatic schedules and quiet hours." }
                },
            }
            if s.trigger != Trigger::Manual {
                div { class: "field",
                    span { class: "label", "Run on" }
                    div { class: "week",
                        for (i, label) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].into_iter().enumerate() {
                            {
                                let day = (i + 1) as u8;
                                let selected = s.weekdays.contains(&day);
                                rsx! {
                                    button {
                                        class: if selected { "day selected" } else { "day" },
                                        "aria-pressed": "{selected}",
                                        onclick: move |_| {
                                            let days = &mut job.write().options.schedule.weekdays;
                                            if selected {
                                                days.retain(|v| *v != day);
                                            } else {
                                                days.push(day);
                                                days.sort_unstable();
                                            }
                                        },
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "grid two",
                    TextField {
                        label: "Quiet from",
                        value: s.quiet_start.clone(),
                        placeholder: "22:00",
                        changed: move |v| job.write().options.schedule.quiet_start = v,
                    }
                    TextField {
                        label: "Until",
                        value: s.quiet_end.clone(),
                        placeholder: "06:00",
                        changed: move |v| job.write().options.schedule.quiet_end = v,
                    }
                    Number {
                        label: "Delay after boot (s)",
                        value: s.boot_delay_secs,
                        changed: move |v| job.write().options.schedule.boot_delay_secs = v,
                    }
                    Number {
                        label: "Delay after wake (s)",
                        value: s.resume_delay_secs,
                        changed: move |v| job.write().options.schedule.resume_delay_secs = v,
                    }
                }
                Check {
                    label: "Run when the scheduler starts",
                    value: s.run_at_start,
                    changed: move |v| job.write().options.schedule.run_at_start = v,
                }
                Check {
                    label: "Require AC power",
                    value: s.require_ac,
                    changed: move |v| job.write().options.schedule.require_ac = v,
                }
                if s.trigger != Trigger::Connect {
                    Check {
                        label: "Also run when a disk or share reconnects",
                        value: s.on_reconnect,
                        changed: move |v| job.write().options.schedule.on_reconnect = v,
                    }
                }
            }
            TextField {
                label: "Scheduling queue",
                hint: "Jobs in the same named queue run one at a time. Leave blank to allow concurrent runs.",
                value: s.queue.clone(),
                changed: move |v| job.write().options.schedule.queue = v,
            }
        }
    }
}

#[component]
pub(super) fn Selection(mut job: Signal<Job>) -> Element {
    let j = job.read();
    let s = &j.options.scan;
    rsx! {
        div { class: "form-stack",
            div {
                h3 { "File selection" }
                p { class: "subtitle",
                    "One pattern per line. Use * for names and ** for nested folders."
                }
            }
            Lines {
                label: "Include only",
                value: s.include.join("\n"),
                placeholder: "All files",
                hint: "Leave empty to include all files.",
                changed: move |v| job.write().options.scan.include = lines(v),
            }
            Lines {
                label: "Exclude",
                value: s.exclude.join("\n"),
                placeholder: "*.tmp\nDownloads/**",
                hint: "Exclusions take precedence and also protect matching destination files.",
                changed: move |v| job.write().options.scan.exclude = lines(v),
            }
            Select {
                label: "Symbolic links and junctions",
                value: s.links,
                items: Links::ALL,
                changed: move |v| job.write().options.scan.links = v,
            }
            Check {
                label: "Copy empty folders",
                value: s.empty_dirs,
                changed: move |v| job.write().options.scan.empty_dirs = v,
            }
            Check {
                label: "Skip hidden entries",
                value: s.skip_hidden,
                changed: move |v| job.write().options.scan.skip_hidden = v,
            }
            Check {
                label: "Skip offline files and placeholders",
                value: s.skip_offline,
                changed: move |v| job.write().options.scan.skip_offline = v,
            }
            Check {
                label: "Skip protected Windows folders",
                value: s.skip_system_folders,
                changed: move |v| job.write().options.scan.skip_system_folders = v,
            }
        }
    }
}
