use crate::{
    state::{Ui, blocking},
    widgets::*,
};
use dioxus::prelude::*;
use harbor_core::{
    Job,
    config::{Compare, Removal, Snapshot},
};

#[component]
pub(super) fn CopySettings(mut job: Signal<Job>) -> Element {
    let j = job.read();
    let (t, p) = (&j.options.transfer, &j.options.plan);
    rsx! {
        div { class: "form-stack",
            h3 { "Copy settings" }
            Select {
                label: "Compare files by",
                items: Compare::ALL,
                value: p.comparison,
                hint: "Indexed hashes reuse a digest only when the file identity, change time, size and modification time match.",
                changed: move |v| job.write().options.plan.comparison = v,
            }
            Check {
                label: "Verify writes",
                value: t.verify_writes,
                hint: "Read staged files back before replacing the destination.",
                changed: move |v| job.write().options.transfer.verify_writes = v,
            }
            Check {
                label: "Verify the full backup after each run",
                value: t.verify_after,
                changed: move |v| job.write().options.transfer.verify_after = v,
            }
            Check {
                label: "Resume interrupted transfers",
                value: t.resume,
                changed: move |v| job.write().options.transfer.resume = v,
            }
            Check {
                label: "Use delta copying for large files",
                value: t.delta,
                changed: move |v| job.write().options.transfer.delta = v,
            }
            if t.delta {
                div { class: "grid two",
                    Number {
                        label: "Start at (MiB)",
                        value: t.delta_min_mib,
                        changed: move |v| job.write().options.transfer.delta_min_mib = v,
                    }
                    Number {
                        label: "Block size (KiB)",
                        value: t.block_kib as u64,
                        changed: move |v| job.write().options.transfer.block_kib = v as usize,
                    }
                }
                Check {
                    label: "Retain a local copy for block updates",
                    value: t.retain_basis,
                    hint: "Can reduce writes on NTFS. Uses up to one extra copy per large updated file.",
                    changed: move |v| job.write().options.transfer.retain_basis = v,
                }
            }
            div { class: "grid two",
                Number {
                    label: "Write limit (KiB/s)",
                    value: t.limit_kib_s,
                    hint: "Staged writes. Zero allows full speed.",
                    changed: move |v| job.write().options.transfer.limit_kib_s = v,
                }
                Number {
                    label: "Read limit (KiB/s)",
                    value: t.read_limit_kib_s,
                    hint: "Includes scans and verification.",
                    changed: move |v| job.write().options.transfer.read_limit_kib_s = v,
                }
                Number {
                    label: "Retries per file",
                    value: t.retries as u64,
                    changed: move |v: u64| job.write().options.transfer.retries = v.min(u32::MAX.into()) as u32,
                }
            }
            Select {
                label: "Volume Shadow Copy (VSS)",
                items: Snapshot::ALL,
                value: t.snapshot,
                hint: "For open files on a local drive. Requires administrator privileges on first use.",
                changed: move |v| job.write().options.transfer.snapshot = v,
            }
            h3 { "Windows metadata" }
            Check {
                label: "Modification time",
                value: t.modified,
                changed: move |v| job.write().options.transfer.modified = v,
            }
            Check {
                label: "Creation time",
                value: t.created,
                changed: move |v| job.write().options.transfer.created = v,
            }
            Check {
                label: "File attributes",
                value: t.attributes,
                changed: move |v| job.write().options.transfer.attributes = v,
            }
            Check {
                label: "Folder attributes and timestamps",
                value: t.directory_metadata,
                changed: move |v| job.write().options.transfer.directory_metadata = v,
            }
            Check {
                label: "NTFS access control lists",
                value: t.permissions,
                changed: move |v| job.write().options.transfer.permissions = v,
            }
            Check {
                label: "NTFS alternate data streams",
                value: t.streams,
                changed: move |v| job.write().options.transfer.streams = v,
            }
            Check {
                label: "Force updates of unchanged files",
                value: p.force,
                changed: move |v| job.write().options.plan.force = v,
            }
        }
    }
}

#[component]
fn ExistingVersionLimits(job: Signal<Job>, mut edit_existing: Signal<bool>) -> Element {
    let ui = use_context::<Ui>();
    let latest = use_memo(move || ui.model.read().latest.get(&job.read().id).map(|r| r.id));
    let has_versions = use_resource(move || {
        let _ = latest();
        let home = ui.data();
        let job = job.peek().clone();
        async move {
            blocking(move || home.versions(&job, "", 1, 0))
                .await
                .is_ok_and(|versions| !versions.is_empty())
        }
    });
    rsx! {
        if has_versions() == Some(true) {
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| edit_existing.set(true),
                "Set limits for existing versions"
            }
        }
    }
}

#[component]
pub(super) fn HistorySettings(mut job: Signal<Job>) -> Element {
    let j = job.read();
    let p = &j.options.plan;
    let mut edit_existing = use_signal(|| false);
    let saves_versions = p.removal == Removal::Archive || p.version_updates;
    let limits_active = p.versions_per_file != 0 || p.version_days != 0;
    let disabled = !saves_versions && !limits_active && !edit_existing();
    rsx! {
        div { class: "form-stack",
            h3 { "Versions and removal" }
            Select {
                label: "When a source file disappears",
                items: Removal::ALL,
                value: p.removal,
                hint: "Keep leaves the destination copy in place. Archive moves it to the Versions tab.",
                changed: move |v| {
                    edit_existing.set(false);
                    job.write().options.plan.removal = v;
                },
            }
            if p.removal == Removal::Delete {
                div { class: "callout warning",
                    "Delete permanently removes affected destination files after the copy phase. Preview before enabling this policy."
                }
            }
            if p.removal != Removal::Keep {
                Check {
                    label: "Detect moves and renames",
                    value: p.detect_moves,
                    hint: "Moves an existing copy only after matching the contents.",
                    changed: move |v| job.write().options.plan.detect_moves = v,
                }
                Check {
                    label: "Remove empty destination folders absent from the source",
                    value: p.remove_empty_dirs,
                    hint: "Use only on a dedicated destination.",
                    changed: move |v| job.write().options.plan.remove_empty_dirs = v,
                }
                Check {
                    label: "Remove destination files absent from the source",
                    value: p.remove_untracked,
                    hint: "Use only on a dedicated destination.",
                    changed: move |v| job.write().options.plan.remove_untracked = v,
                }
            }
            Check {
                label: "Save a version before replacing a file",
                value: p.version_updates,
                changed: move |v| {
                    edit_existing.set(false);
                    job.write().options.plan.version_updates = v;
                },
            }
            if disabled {
                ExistingVersionLimits { job, edit_existing }
            } else if !saves_versions {
                div { class: "callout warning",
                    "No new versions are being saved. These limits can still permanently delete existing versions after a backup."
                }
            }
            div { class: "grid two",
                Number {
                    label: "Versions per file",
                    disabled,
                    value: p.versions_per_file as u64,
                    hint: "Zero disables the maximum version limit.",
                    changed: move |v: u64| {
                        job.write().options.plan.versions_per_file = v.min(u32::MAX.into()) as u32;
                    },
                }
                Number {
                    label: "Expire after (days)",
                    disabled,
                    value: p.version_days as u64,
                    hint: "Expired files are deleted during the next run of this backup job. Zero disables expiration.",
                    changed: move |v: u64| job.write().options.plan.version_days = v.min(u32::MAX.into()) as u32,
                }
            }
            Number {
                label: "Always keep at least",
                hint: "Zero disables the minimum version limit.",
                disabled,
                value: p.minimum_versions as u64,
                changed: move |v: u64| {
                    job.write().options.plan.minimum_versions = v.min(u32::MAX.into()) as u32;
                },
            }
            div { class: "callout",
                "Saved versions live in .harbor-data on your destination. You can restore them from the Versions tab."
            }
        }
    }
}

#[component]
pub(super) fn SafetySettings(mut job: Signal<Job>) -> Element {
    let j = job.read();
    let s = &j.options.safety;
    rsx! {
        div { class: "form-stack",
            h3 { "Safeguards" }
            Check {
                label: "Block cleanup if the source is empty",
                value: s.protect_empty,
                changed: move |v| job.write().options.safety.protect_empty = v,
            }
            Check {
                label: "Protect externally changed files from deletion",
                hint: "Checks the previous backup hash, when available.",
                value: s.protect_modified,
                changed: move |v| job.write().options.safety.protect_modified = v,
            }
            Check {
                label: "Protect read-only destination files",
                value: s.protect_readonly,
                changed: move |v| job.write().options.safety.protect_readonly = v,
            }
            Check {
                label: "Preserve newer destination files",
                value: s.preserve_newer,
                changed: move |v| job.write().options.safety.preserve_newer = v,
            }
            Check {
                label: "Require the destination folder to exist",
                value: s.require_destination,
                changed: move |v| job.write().options.safety.require_destination = v,
            }
            div { class: "grid two",
                Number {
                    label: "Maximum removal (%)",
                    value: s.max_delete_percent.into(),
                    changed: move |v: u64| job.write().options.safety.max_delete_percent = v.min(255) as u8,
                }
                Number {
                    label: "Maximum files removed",
                    value: s.max_delete_files,
                    changed: move |v| job.write().options.safety.max_delete_files = v,
                }
                Number {
                    label: "Free space reserve (MiB)",
                    value: s.reserve_mib,
                    changed: move |v| job.write().options.safety.reserve_mib = v,
                }
                Number {
                    label: "Maximum updates",
                    hint: "Zero allows any count.",
                    value: s.max_updates,
                    changed: move |v| job.write().options.safety.max_updates = v,
                }
            }
            super::Marker { job, source: true }
            Lines {
                label: "Block if these patterns appear",
                value: s.blocked_patterns.join("\n"),
                placeholder: "*.locked\n*.encrypted",
                changed: move |v| job.write().options.safety.blocked_patterns = lines(v),
            }
        }
    }
}
