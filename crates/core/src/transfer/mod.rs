mod data;
mod profile;

use self::profile::Profile;
use crate::rate::Limit;
use crate::{
    Action, Level, Phase, Summary,
    context::Run,
    fsops::{deletion_allowed, digest, source_path, unchanged},
    index::{Index, Item, Kind, Work},
    paths::{checked, entry, make_dir},
    storage::{Evidence, Storage, remove_leaf},
};
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::bounded;
use harbor_platform as os;
use parking_lot::Mutex;
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

#[derive(Default)]
struct Totals {
    staged: u64,
    transferred: u64,
    reused: u64,
    resumed: u64,
    verified: u64,
    versions: u64,
}

struct Engine<'a> {
    run: &'a Run<'a>,
    store: Storage,
    profile: Profile,
    limit: Limit,
}

#[derive(Clone, Copy)]
enum Batch {
    Writes,
    Moves,
}

impl Engine<'_> {
    fn metadata(&self, from: &Path, to: &Path) -> Result<()> {
        let o = &self.run.job.options;
        let t = &o.transfer;
        let samba = o.destination_device.samba;
        os::copy_metadata(
            from,
            to,
            os::MetadataOptions {
                modified: t.modified,
                accessed: t.accessed,
                created: t.created && !samba,
                attributes: t.attributes && !samba,
                permissions: t.permissions,
            },
        )
    }

    fn log_step(&self, phase: Phase, work: &Work) -> Result<()> {
        let bytes = if phase == Phase::Cleanup {
            work.step.bytes
        } else {
            0
        };
        self.run.ctl.advance(1, bytes);
        if self.run.job.options.logging.log_files {
            self.run.log.add(
                phase,
                Level::Info,
                &work.step.path,
                format!(
                    "{} · {}",
                    work.step.action.label(),
                    work.step.from.as_ref().unwrap_or(&work.step.reason)
                ),
            )?;
        }
        Ok(())
    }

    fn input(&self, item: &Item) -> Result<PathBuf> {
        let p = source_path(self.run, &item.path)?;
        unchanged(&p, Some(item))?;
        Ok(p)
    }

    fn output(&self, rel: &str) -> Result<PathBuf> {
        let root = &self.run.roots.destination;
        if let Some((parent, _)) = rel.rsplit_once('/') {
            make_dir(root, parent)?;
        }
        checked(root, rel)
    }

    fn save_version(&self, path: &Path, old: &Item, verify: bool) -> Result<()> {
        let out = self.store.version_path(&old.path)?;
        let ctl = self.run.ctl;
        let proof = Evidence::record(self.run, &self.store.version_key(&old.path), path, old)?;
        if entry(&out)?.is_some() {
            // A retry may arrive after a completed archive but failed publish.
            return proof.verify(&out, ctl);
        }
        if old.kind.link() {
            os::create_link(&fs::read_link(path)?, &out, old.kind == Kind::FolderLink)?;
        } else {
            let tmp = tempfile::NamedTempFile::new_in(&self.store.stage)?.into_temp_path();
            let saved = fs::copy(path, &tmp)?;
            ensure!(saved == old.bytes, "Version size mismatch");
            if verify {
                proof
                    .verify(&tmp, ctl)
                    .context("Version verification failed")?;
            }
            unchanged(path, Some(old))?;
            os::publish(&tmp, &out, false)?;
        }
        Ok(())
    }

    fn publish(&self, tmp: &Path, dst: &Path, old: Option<&Item>, s: &Item) -> Result<()> {
        let o = &self.run.job.options;
        let mut reset = None;
        let mut retained = None;
        if let Some(d) = old {
            if d.attrs & 1 != 0 && !d.kind.link() {
                ensure!(!o.safety.protect_readonly, "Read-only destination");
                ensure!(
                    os::link_count(&File::open(dst)?)? == 1,
                    "Cannot change read-only hard link"
                );
                os::set_attributes(dst, d.attrs & !1)?;
                reset = Some(d.attrs);
            }
            let t = &o.transfer;
            if t.retain_basis
                && t.delta
                && !t.streams
                && s.kind == Kind::File
                && s.bytes >= t.delta_min_mib * 1_048_576
                && reset.is_none()
            {
                let base = tmp.with_extension("basis");
                if fs::hard_link(dst, &base).is_ok() {
                    retained = Some(base);
                }
            }
        }
        if let Err(e) = os::publish(tmp, dst, old.is_some()) {
            if let Some(bits) = reset {
                let _ = os::set_attributes(dst, bits);
            }
            if let Some(base) = retained {
                let _ = fs::remove_file(base);
            }
            return Err(e).context("Publish staged file");
        }
        Ok(())
    }

    fn transfer(&self, work: &Work, buffers: &mut data::Buffers) -> Result<Totals> {
        let mut counts = Totals::default();
        let s = work.source.as_ref().context("No source for copy")?;
        let old = work.destination.as_ref();
        let src = self.input(s)?;
        let dst = self.output(old.map_or(&s.path, |d| &d.path))?;
        unchanged(&dst, old)?;
        let o = &self.run.job.options;
        let temp = self.store.partial(&s.path)?;
        let result = (|| -> Result<()> {
            if s.kind.link() {
                if entry(&temp)?.is_some() {
                    remove_leaf(&temp, false)?;
                }
                let target = s.target.as_deref().context("Missing link target")?;
                os::create_link(Path::new(target), &temp, s.kind == Kind::FolderLink)?;
            } else {
                self.data(
                    s,
                    &src,
                    old.map(|_| dst.as_path()),
                    &temp,
                    &mut counts,
                    buffers,
                )?;
                self.metadata(&src, &temp)?;
            }
            unchanged(&src, Some(s))?;
            unchanged(&dst, old)?;
            if let Some(d) = old
                && o.plan.version_updates
            {
                self.save_version(&dst, d, o.transfer.verify_writes)?;
                counts.versions += 1;
            }
            self.run.ctl.checkpoint()?;
            unchanged(&src, Some(s))?;
            unchanged(&dst, old)?;
            ensure!(
                checked(
                    &self.run.roots.destination,
                    old.map_or(&s.path, |d| &d.path)
                )? == dst,
                "Destination redirected"
            );
            self.publish(&temp, &dst, old, s)?;
            Ok(())
        })();
        if let Err(e) = result {
            self.run.ctl.rollback_staged(counts.staged);
            if s.kind.link()
                || !o.transfer.resume
                || s.bytes < o.transfer.resume_min_mib * 1_048_576
            {
                let _ = remove_leaf(&temp, false);
            }
            return Err(e);
        }
        Ok(counts)
    }

    /// Join all writes before moves, and all moves before cleanup. Each
    /// planned move has a unique old key and a distinct, absent target.
    fn files(&self, index: &Index, stats: &mut Summary, batch: Batch) -> Result<()> {
        let (count, actions): (u64, &[Action]) = match batch {
            Batch::Writes => (
                stats.copies + stats.updates,
                &[Action::Copy, Action::Update],
            ),
            Batch::Moves => (stats.moves, &[Action::Move]),
        };
        if count == 0 {
            return Ok(());
        }
        let workers = count.min(self.profile.workers as u64) as usize;
        let stop = AtomicBool::new(false);
        let totals = Mutex::new(stats);
        let failed = AtomicBool::new(false);
        let x = &self.run.job.options.execution;
        let t = &self.run.job.options.transfer;
        thread::scope(|scope| -> Result<()> {
            let (tx, rx) = bounded::<Work>(workers * 2);
            let mut handles = Vec::new();
            for _ in 0..workers {
                let (stop, failed, totals, rx) = (&stop, &failed, &totals, rx.clone());
                handles.push(scope.spawn(move || -> Result<()> {
                    let _scope = os::worker_scope(&x.affinity, x.low_priority, false)?;
                    let mut buffers = data::Buffers::default();
                    for work in rx {
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        self.run.ctl.path(&work.step.path);
                        let result = match batch {
                            Batch::Writes => self
                                .run
                                .retry(Phase::Copy, &work.step.path, || {
                                    self.transfer(&work, &mut buffers)
                                })
                                .map(Some),
                            // Do not repeat a rename after the name may
                            // already have been published.
                            Batch::Moves => {
                                self.move_file(&work, buffers.move_buffer()).map(|_| None)
                            }
                        };
                        match result {
                            Ok(c) => {
                                self.log_step(Phase::Copy, &work)?;
                                if let Some(c) = c {
                                    let mut s = totals.lock();
                                    s.completed += 1;
                                    s.transferred += c.transferred;
                                    s.resumed += c.resumed;
                                    s.reused += c.reused;
                                    s.versions += c.versions;
                                    s.verified += c.verified;
                                }
                                if t.inter_file_ms != 0 {
                                    self.run.ctl.wait(Duration::from_millis(t.inter_file_ms))?;
                                }
                            }
                            Err(e) => {
                                self.run.ctl.checkpoint()?;
                                failed.store(true, Ordering::Release);
                                self.run.log.add(
                                    Phase::Copy,
                                    Level::Error,
                                    &work.step.path,
                                    format!("{e:#}"),
                                )?;
                                if t.fail_fast || matches!(batch, Batch::Moves) {
                                    stop.store(true, Ordering::Release);
                                    break;
                                }
                            }
                        }
                    }
                    Ok(())
                }));
            }
            drop(rx);
            let enqueue = (|| -> Result<()> {
                for &op in actions {
                    index.steps(op, false, |w| {
                        self.run.ctl.checkpoint()?;
                        ensure!(
                            !stop.load(Ordering::Acquire),
                            "Transfer stopped after failure"
                        );
                        tx.send(w)
                            .map_err(|_| anyhow::anyhow!("Copy workers stopped"))
                    })?;
                }
                Ok(())
            })();
            drop(tx);
            for handle in handles {
                handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("Copy worker panicked"))??;
            }
            enqueue?;
            ensure!(
                !failed.load(Ordering::Acquire),
                "File transfer failed. Skipped cleanup"
            );
            Ok(())
        })
    }

    fn move_file(&self, w: &Work, buf: &mut [u8]) -> Result<()> {
        let s = w.source.as_ref().context("Missing source in move")?;
        let d = w
            .destination
            .as_ref()
            .context("Missing previous path in move")?;
        let old = checked(&self.run.roots.destination, &d.path)?;
        let new = self.output(&s.path)?;
        let source = self.input(s)?;
        unchanged(&old, Some(d))?;
        unchanged(&new, None)?;
        let streams = self.run.job.options.transfer.streams;
        let ctl = self.run.ctl;
        let hash = digest(&source, streams, ctl, buf)?;
        ensure!(
            s.digest.as_ref().is_none_or(|v| *v == hash)
                && d.digest.as_ref().is_none_or(|v| *v == hash)
                && hash == digest(&old, streams, ctl, buf)?,
            "Move candidate changed: {}",
            d.path
        );
        self.confirm_absent(&d.path)?;
        unchanged(&source, Some(s))?;
        unchanged(&checked(&self.run.roots.destination, &d.path)?, Some(d))?;
        unchanged(&checked(&self.run.roots.destination, &s.path)?, None)?;
        os::publish(&old, &new, false)?;
        if os::link_count(&File::open(&new)?)? == 1 {
            self.metadata(&source, &new)?;
        }
        Ok(())
    }

    fn confirm_absent(&self, rel: &str) -> Result<()> {
        self.run.ctl.checkpoint()?;
        // Also inspect the live tree when the scan used a point-in-time image.
        let root = &self.run.roots.source;
        ensure!(
            root.is_dir() && entry(&checked(root, rel)?)?.is_none(),
            "Source reappeared or disconnected before removing {rel}"
        );
        Ok(())
    }

    fn remove(&self, index: &Index, w: Work) -> Result<()> {
        self.run.ctl.path(&w.step.path);
        let d = w.destination.as_ref().context("Missing entry in cleanup")?;
        self.confirm_absent(&d.path)?;
        let dst = checked(&self.run.roots.destination, &d.path)?;
        unchanged(&dst, Some(d))?;
        if matches!(w.step.action, Action::Delete | Action::RemoveDir) {
            ensure!(
                deletion_allowed(self.run, index, d, Phase::Cleanup)?,
                "Destination changed before deletion: {}",
                d.path
            );
            self.confirm_absent(&d.path)?;
            unchanged(&checked(&self.run.roots.destination, &d.path)?, Some(d))?;
        }
        match w.step.action {
            Action::Archive => {
                // A rename alone would leave the archived data writable
                // through the other names of the file. Detach and verify it
                // first, even if ordinary staged verification is disabled.
                if d.kind == Kind::File && os::link_count(&File::open(&dst)?)? != 1 {
                    self.save_version(&dst, d, true)?;
                    self.confirm_absent(&d.path)?;
                    unchanged(&dst, Some(d))?;
                    remove_leaf(&dst, self.run.job.options.safety.protect_readonly)?;
                } else {
                    Evidence::record(self.run, &self.store.version_key(&d.path), &dst, d)?;
                    self.confirm_absent(&d.path)?;
                    unchanged(&dst, Some(d))?;
                    os::publish(&dst, &self.store.version_path(&d.path)?, false)?;
                }
            }
            Action::Delete => remove_leaf(&dst, self.run.job.options.safety.protect_readonly)?,
            Action::RemoveDir => {
                match os::remove_empty_dir(&dst, self.run.job.options.safety.protect_readonly) {
                    Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => return Ok(()),
                    other => {
                        other.with_context(|| format!("Remove empty folder {}", dst.display()))?
                    }
                }
            }
            _ => bail!("Invalid cleanup operation"),
        }
        self.log_step(Phase::Cleanup, &w)
    }

    fn directory_metadata(&self, index: &Index) -> Result<()> {
        if !self.run.job.options.transfer.directory_metadata {
            return Ok(());
        }
        // Apply in post-order because adding a child changes its parent's time.
        let mut q=index.db.prepare("SELECT e.data FROM entries e WHERE e.side=0 AND e.kind=0
            AND (EXISTS(SELECT 1 FROM touched_dirs t WHERE t.k=e.k)
            OR EXISTS(SELECT 1 FROM plan p WHERE p.k=e.k AND p.action IN (?1,?2))) ORDER BY e.k DESC")?;
        let mut rows = q.query([Action::CreateDir.label(), Action::Metadata.label()])?;
        while let Some(row) = rows.next()? {
            self.run.ctl.checkpoint()?;
            let s = Item::decode(row.get(0)?)?;
            let p = checked(&self.run.roots.destination, &s.path)?;
            if let Some(m) = entry(&p)?
                && m.is_dir()
                && !os::is_redirect(&m)
            {
                let src = self.input(&s)?;
                self.metadata(&src, &p)
                    .with_context(|| format!("Folder metadata {}", s.path))?;
            }
        }
        Ok(())
    }
}

pub(crate) fn apply(run: &Run<'_>, index: &Index, stats: &mut Summary) -> Result<Storage> {
    let store = Storage::prepare(run)?;
    let profile = Profile::new(run);
    run.log
        .add(Phase::Copy, Level::Info, "", &profile.description)?;
    let limit = Limit::new(run.job.options.transfer.limit_kib_s);
    let engine = Engine {
        run,
        store,
        profile,
        limit,
    };
    run.ctl.phase(
        Phase::Copy,
        stats.copies + stats.updates + stats.folders + stats.metadata + stats.moves,
        stats.planned_bytes,
    );
    index.steps(Action::CreateDir, false, |work| {
        run.ctl.checkpoint()?;
        make_dir(&run.roots.destination, &work.step.path)?;
        engine.log_step(Phase::Copy, &work)
    })?;
    engine.files(index, stats, Batch::Writes)?;
    index.steps(Action::Metadata, false, |work| {
        run.ctl.checkpoint()?;
        let src = work.source.as_ref().context("Missing metadata source")?;
        if src.kind == Kind::File {
            let d = work
                .destination
                .as_ref()
                .context("Missing metadata destination")?;
            let to = checked(&run.roots.destination, &d.path)?;
            unchanged(&to, Some(d))?;
            ensure!(
                os::link_count(&File::open(&to)?)? == 1,
                "Cannot change metadata of a shared hard link: {}",
                d.path
            );
            engine.metadata(&engine.input(src)?, &to)?;
        }
        engine.log_step(Phase::Copy, &work)
    })?;
    run.roots.check_live(run.job)?;
    engine.files(index, stats, Batch::Moves)?;
    run.ctl.phase(
        Phase::Cleanup,
        stats.removals + stats.removed_folders,
        stats.removal_bytes,
    );
    for action in [Action::Archive, Action::Delete, Action::RemoveDir] {
        run.roots.check_live(run.job)?;
        index.steps(action, true, |w| {
            engine.remove(index, w)?;
            if action == Action::Archive {
                stats.versions += 1;
            }
            Ok(())
        })?;
    }
    engine.directory_metadata(index)?;
    run.ctl.checkpoint()?;
    run.roots.check_live(run.job)?;
    run.log.add(
        Phase::Copy,
        Level::Info,
        "",
        format!(
            "{} bytes transferred, {} reused, {} resumed, {} versions saved",
            stats.transferred, stats.reused, stats.resumed, stats.versions
        ),
    )?;
    Ok(engine.store)
}
