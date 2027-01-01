//! Build a deterministic plan from complete scans. This module never performs
//! planned mutations. Both the preview and execution paths use this planner.
mod moves;
mod time;
use crate::{
    Action, Level, Mode, Phase, Step, Summary,
    config::Removal,
    context::Run,
    fsops::deletion_allowed,
    index::{Index, Item, Kind},
    paths::{checked, entry},
};
use anyhow::{Context, Result, ensure};
use harbor_platform as os;
use rusqlite::params;
use std::path::Path;

struct Planner<'a> {
    run: &'a Run<'a>,
    index: &'a Index,
    manifest: &'a Index,
    tolerance: u64,
}

impl Planner<'_> {
    fn same_time(&self, s: &Item, d: &Item) -> bool {
        time::equal(
            s.modified,
            d.modified,
            self.tolerance,
            self.run.job.options.plan.dst_hour_skew,
        )
    }

    fn changed_metadata(&self, s: &Item, d: &Item) -> bool {
        let o = &self.run.job.options;
        let attrs = o.transfer.attributes
            && !o.destination_device.samba
            && (s.attrs ^ d.attrs) & 0x2127 != 0;
        let timestamp_diff = |x: Option<i64>, y: Option<i64>| match (x, y) {
            (Some(a), Some(b)) => !time::equal(a, b, self.tolerance, o.plan.dst_hour_skew),
            _ => false,
        };
        !s.kind.link()
            && (attrs
                || (o.transfer.modified && !self.same_time(s, d))
                || timestamp_diff(s.created, d.created)
                || timestamp_diff(s.accessed, d.accessed)
                || s.permissions != d.permissions)
    }

    fn protected(&self, d: &Item) -> bool {
        let o = &self.run.job.options;
        (o.safety.protect_readonly && d.attrs & 1 != 0 && d.kind != Kind::Folder)
            || (!o.destination_device.marker.is_empty()
                && d.path
                    .eq_ignore_ascii_case(&o.destination_device.marker.replace('\\', "/")))
    }

    /// If the source exists on disk but was filtered or skipped, it is never
    /// treated as evidence of a deletion. Directory removals only use rmdir.
    fn removable(&self, k: &str, d: &Item) -> Result<bool> {
        let p = &self.run.job.options.plan;
        if p.removal == Removal::Keep || self.protected(d) || d.outside_limits {
            return Ok(false);
        }
        if d.kind == Kind::Folder {
            if !p.remove_empty_dirs
                || (self.run.job.options.safety.protect_readonly && d.attrs & 1 != 0)
            {
                return Ok(false);
            }
        } else if !p.remove_untracked && self.manifest.managed(k)?.is_none() {
            return Ok(false);
        }
        let src = checked(self.run.source, &d.path)?;
        Ok(entry(&src)?.is_none())
    }

    fn decision(&self, s: &Item, d: Option<&Item>) -> (Option<Action>, &'static str) {
        let o = &self.run.job.options;
        let p = &o.plan;
        let verify = self.run.mode == Mode::Verify;
        let Some(d) = d else {
            if verify {
                return (Some(Action::Missing), "Absent from destination");
            }
            return (
                Some(if s.kind == Kind::Folder {
                    Action::CreateDir
                } else {
                    Action::Copy
                }),
                "New at source",
            );
        };
        if s.kind != d.kind {
            return (
                Some(if verify {
                    Action::Different
                } else {
                    Action::Conflict
                }),
                "File, folder or link type conflict",
            );
        }
        if s.kind == Kind::Folder {
            if !verify
                && p.refresh_metadata
                && o.transfer.directory_metadata
                && self.changed_metadata(s, d)
            {
                return (Some(Action::Metadata), "Folder attributes or timestamp");
            }
            return (None, "Folder exists");
        }
        let same = s.bytes == d.bytes
            && if s.kind.link() {
                s.target == d.target
            } else if s.digest.is_some() && d.digest.is_some() {
                s.digest == d.digest
            } else {
                self.same_time(s, d)
            };
        if verify {
            return if same {
                (None, "Verified")
            } else {
                (
                    Some(Action::Different),
                    "File content or link target differs",
                )
            };
        }
        if same && !p.force {
            if p.refresh_metadata
                && self.changed_metadata(s, d)
                && !self.protected(d)
                && !(o.safety.preserve_newer && d.modified > s.modified && !self.same_time(s, d))
            {
                return (
                    Some(Action::Metadata),
                    "Content unchanged, metadata differs",
                );
            }
            return (None, "Unchanged");
        }
        if self.protected(d) {
            return (Some(Action::Preserve), "Protected file at destination");
        }
        if o.safety.preserve_newer && d.modified > s.modified && !self.same_time(s, d) {
            return (Some(Action::Preserve), "Newer at destination");
        }
        (
            Some(Action::Update),
            if same {
                "Forced refresh"
            } else {
                "Content differs"
            },
        )
    }

    fn plan_source(&self, stats: &mut Summary) -> Result<()> {
        let mut q = self.index.db.prepare(
            "SELECT s.k,s.data,d.data FROM entries s
            LEFT JOIN entries d ON d.side=1 AND s.k=d.k WHERE s.side=0 ORDER BY s.k",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            self.run.ctl.checkpoint()?;
            let k: String = r.get(0)?;
            let s = Item::decode(r.get(1)?)?;
            if s.kind != Kind::Folder {
                self.run.ctl.advance(1, 0);
            }
            let d = r
                .get::<_, Option<String>>(2)?
                .map(Item::decode)
                .transpose()?;
            if s.kind == Kind::Folder
                && !self.run.job.options.scan.empty_dirs
                && !self
                    .index
                    .db
                    .prepare_cached(
                        "SELECT 1 FROM entries WHERE side=0 AND kind!=0 AND k>=?1 AND k<?2",
                    )?
                    .exists(params![format!("{k}/"), format!("{k}0")])?
            {
                continue;
            }
            let (action, reason) = self.decision(&s, d.as_ref());
            let Some(action) = action else {
                if s.kind != Kind::Folder {
                    stats.unchanged += 1;
                    if self.run.mode == Mode::Verify {
                        stats.verified += 1;
                    }
                    if self.run.job.options.logging.log_unchanged {
                        self.run
                            .log
                            .add(Phase::Plan, Level::Info, &s.path, reason)?;
                    }
                }
                continue;
            };
            let mut step = Step {
                action,
                path: s.path.clone(),
                bytes: s.bytes,
                reason: reason.into(),
                from: None,
            };
            let mut old_key = None;
            if action == Action::Copy
                && let Some((id, from)) = self.find_move(&s)?
            {
                step.action = Action::Move;
                step.reason = "Identical contents at a vanished path".into();
                step.from = Some(from);
                old_key = Some(id);
            }
            match step.action {
                Action::CreateDir => stats.folders += 1,
                Action::Move => stats.moves += 1,
                Action::Copy => {
                    stats.copies += 1;
                    stats.planned_bytes += s.bytes;
                }
                Action::Update => {
                    stats.updates += 1;
                    stats.planned_bytes += s.bytes;
                }
                Action::Metadata => stats.metadata += 1,
                Action::Preserve => {
                    stats.preserved += 1;
                    self.run
                        .log
                        .add(Phase::Plan, Level::Warning, &s.path, reason)?;
                }
                Action::Conflict | Action::Missing | Action::Different => {
                    stats.differences += 1;
                    let level = if step.action == Action::Conflict
                        && !self.run.job.options.safety.reject_conflicts
                    {
                        Level::Warning
                    } else {
                        Level::Error
                    };
                    self.run.log.add(Phase::Plan, level, &s.path, reason)?;
                }
                _ => unreachable!(),
            }
            self.index.add(&k, &step, old_key.as_deref())?;
        }
        Ok(())
    }

    fn plan_extras(&self, stats: &mut Summary) -> Result<()> {
        let p = &self.run.job.options.plan;
        let verify = self.run.mode == Mode::Verify;
        if !verify && p.removal == Removal::Keep {
            return Ok(());
        }
        let mut q = self.index.db.prepare(
            "SELECT d.k,d.data FROM entries d WHERE d.side=1
            AND NOT EXISTS(SELECT 1 FROM entries s WHERE s.side=0 AND s.k=d.k)
            AND NOT EXISTS(SELECT 1 FROM plan p WHERE p.old_key=d.k) ORDER BY d.k DESC",
        )?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            self.run.ctl.checkpoint()?;
            let k: String = row.get(0)?;
            let d = Item::decode(row.get(1)?)?;
            if !self.removable(&k, &d)? {
                continue;
            }
            if !deletion_allowed(self.run, self.manifest, &d, Phase::Plan)? {
                stats.preserved += 1;
                let reason =
                    "Destination changed or has no matching backup evidence. Deletion blocked";
                self.run
                    .log
                    .add(Phase::Plan, Level::Warning, &d.path, reason)?;
                self.index.add(
                    &k,
                    &Step {
                        action: Action::Preserve,
                        path: d.path,
                        bytes: d.bytes,
                        from: None,
                        reason: reason.into(),
                    },
                    None,
                )?;
                continue;
            }
            let action = if verify {
                Action::Extra
            } else if d.kind == Kind::Folder {
                Action::RemoveDir
            } else if p.removal == Removal::Archive {
                Action::Archive
            } else {
                Action::Delete
            };
            if verify {
                stats.differences += 1;
                self.run.log.add(
                    Phase::Verify,
                    Level::Error,
                    &d.path,
                    "Unexpected file still present",
                )?;
            } else if d.kind != Kind::Folder {
                stats.removals += 1;
                stats.removal_bytes += d.bytes;
            } else {
                stats.removed_folders += 1;
            }
            self.index.add(
                &k,
                &Step {
                    action,
                    path: d.path,
                    bytes: d.bytes,
                    from: None,
                    reason: "No longer present at source".into(),
                },
                None,
            )?;
        }
        Ok(())
    }
}

pub(crate) fn plan(
    run: &Run<'_>,
    index: &Index,
    manifest: &Index,
    stats: &mut Summary,
) -> Result<()> {
    if run.mode == Mode::Verify && stats.source_files == 0 {
        run.log.add(
            Phase::Verify,
            Level::Warning,
            "",
            "No source files selected. No file contents could be verified",
        )?;
    }
    let tolerance = time::resolution(run, index)?;
    run.log.add(
        Phase::Plan,
        Level::Info,
        "",
        format!("Timestamp resolution {tolerance} ns"),
    )?;
    let planner = Planner {
        run,
        index,
        manifest,
        tolerance,
    };
    let tx = index.db.unchecked_transaction()?;
    planner.prepare_moves()?;
    planner.plan_source(stats)?;
    planner.plan_extras(stats)?;
    tx.commit()?;
    run.log.add(
        Phase::Plan,
        Level::Info,
        "",
        format!(
            "{} new, {} updated, {} moved, {} removed, {} preserved",
            stats.copies, stats.updates, stats.moves, stats.removals, stats.preserved
        ),
    )?;
    Ok(())
}

pub(crate) fn safeguards(run: &Run<'_>, s: &Summary) -> Result<()> {
    let guard = &run.job.options.safety;
    ensure!(
        s.differences == 0 || !guard.reject_conflicts,
        "Resolve type conflicts before copying"
    );
    ensure!(
        (s.removals == 0 && s.removed_folders == 0) || !guard.protect_empty || s.source_files > 0,
        "No source files selected. Cleanup blocked"
    );
    ensure!(
        guard.max_delete_files == 0 || s.removals <= guard.max_delete_files,
        "Removal count exceeds the configured limit"
    );
    ensure!(
        guard.max_delete_bytes == 0 || s.removal_bytes <= guard.max_delete_bytes,
        "Removal size exceeds the configured limit"
    );
    ensure!(
        s.removals.saturating_mul(100)
            <= s.destination_files
                .saturating_mul(guard.max_delete_percent.into()),
        "Removal of {} of {} files exceeds the {}% safeguard",
        s.removals,
        s.destination_files,
        guard.max_delete_percent
    );
    ensure!(
        guard.max_updates == 0 || s.updates <= guard.max_updates,
        "Too many replacements"
    );
    ensure!(
        guard.max_copy_bytes == 0 || s.planned_bytes <= guard.max_copy_bytes,
        "Copy size exceeds the configured limit"
    );
    if guard.check_space && s.planned_bytes > 0 {
        let root = run
            .roots
            .destination
            .ancestors()
            .find(|p| p.is_dir())
            .context("Cannot find destination volume")?;
        let bytes = fs2::available_space(root)?;
        ensure!(
            bytes
                >= s.planned_bytes
                    .saturating_add(guard.reserve_mib * 1_048_576),
            "Destination needs {} bytes plus {} MiB free reserve, {} bytes available",
            s.planned_bytes,
            guard.reserve_mib,
            bytes
        );
    }
    Ok(())
}
