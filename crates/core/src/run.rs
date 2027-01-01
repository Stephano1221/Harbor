use crate::{
    Control, Home, Job, Level, Mode, Outcome, Phase, Report, Roots, Summary,
    config::{Eject, Snapshot},
    context::Run,
    index::Index,
    integrations::{hook, report_mail},
    ledger::Journal,
    model::counted,
    planner, scan, transfer,
};
use anyhow::{Context, Result, ensure};
use chrono::{Local, Utc};
use harbor_platform as os;

enum Target {
    Both(Box<Roots>),
    Copy(crate::paths::CopyRoot),
}

impl Target {
    fn admission(&self) -> (&std::path::Path, &std::path::Path) {
        match self {
            Self::Both(r) => (&r.source, &r.destination),
            Self::Copy(r) => (&r.path, &r.path),
        }
    }
}

impl Home {
    /// Blocking interface. File-system and policy failures are persisted as
    /// reports. Errors starting a run (e.g. an occupied queue) are returned.
    pub fn run(&self, job: &Job, mode: Mode, ctl: Control) -> Result<Report> {
        self.execute(job, mode, ctl, false)
    }

    pub(crate) fn execute(
        &self,
        job: &Job,
        mode: Mode,
        ctl: Control,
        automatic: bool,
    ) -> Result<Report> {
        job.validate()?;
        let prefs = self.load()?.preferences;
        let o = &job.options;
        let ctl = ctl.configure(o.execution.timeout_minutes, o.transfer.read_limit_kib_s);
        let now = Local::now();
        let target = if mode == Mode::Audit {
            crate::paths::CopyRoot::resolve(job, self.path(), now).map(Target::Copy)
        } else {
            Roots::resolve(job, self.path(), now).map(|r| Target::Both(Box::new(r)))
        };
        if automatic {
            // Share authentication and drive discovery can take a while.
            // Recheck the settings before admitting potentially stale work.
            let config = self.load()?;
            if config.preferences.paused || !config.jobs.iter().any(|j| j == job && j.enabled) {
                return Err(crate::Busy("Schedule or job changed before admission".into()).into());
            }
        }
        let (mut report, _lease) = self.begin(
            job,
            mode,
            automatic,
            target.as_ref().ok().map(Target::admission),
            prefs.concurrent,
            ctl.clone(),
        )?;
        let log = Journal::new(self, &report, o.logging.max_events)?;
        let result = target.and_then(|target| {
            let exec = &job.options.execution;
            let _worker = os::worker_scope(&exec.affinity, exec.low_priority, exec.prevent_sleep)
                .context("Apply CPU or power settings")?;
            match target {
                Target::Both(roots) => {
                    let context = Run {
                        job,
                        roots: &roots,
                        source: &roots.source,
                        mode,
                        id: report.id,
                        ctl: &ctl,
                        log: &log,
                    };
                    self.guarded_run(&context, &mut report.stats)
                }
                Target::Copy(root) => {
                    crate::audit::audit(self, job, &root, &ctl, &log, &mut report)
                }
            }
        });
        if let Err(e) = &result {
            log.add(ctl.progress().phase, Level::Error, "", format!("{e:#}"))?;
        }
        report.stats.errors = log.errors();
        report.stats.warnings = log.warnings();
        report.outcome = if result.is_err() && ctl.cancelled() {
            Outcome::Cancelled
        } else if result.is_err() || log.errors() > 0 {
            Outcome::Failed
        } else if log.warnings() > 0 {
            Outcome::Warning
        } else {
            Outcome::Success
        };
        report.message = if let Err(e) = result {
            format!("{e:#}")
        } else {
            let s = &report.stats;
            match mode {
                Mode::Backup => format!(
                    "{} copied, {} moved, {} removed, {} preserved",
                    s.completed, s.moves, s.removals, s.preserved
                ),
                Mode::Preview => format!(
                    "{} new, {} changed, {} moved, {}",
                    s.copies,
                    s.updates,
                    s.moves,
                    counted(s.removals, "removal")
                ),
                Mode::Verify | Mode::Audit => {
                    format!(
                        "{} verified, {}",
                        s.verified,
                        counted(s.differences, "difference")
                    )
                }
            }
        };
        log.flush()?;
        if let Err(e) = report_mail(self, &prefs, job, &report) {
            log.add(
                Phase::Finish,
                Level::Warning,
                "",
                format!("Email delivery: {e:#}"),
            )?;
            if report.outcome == Outcome::Success {
                report.outcome = Outcome::Warning;
            }
        }
        report.stats.warnings = log.warnings();
        report.ended = Some(Utc::now());
        log.add(Phase::Finish, Level::Info, "", &report.message)?;
        log.flush()?;
        self.finish(&report, job)?;
        Ok(report)
    }

    fn guarded_run(&self, run: &Run<'_>, stats: &mut Summary) -> Result<()> {
        let o = &run.job.options;
        let exec = &o.execution;
        run.ctl.checkpoint()?;
        run.log.add(
            Phase::Prepare,
            Level::Info,
            "",
            format!(
                "{:?}: {} → {}",
                run.mode,
                run.source.display(),
                run.roots.destination.display()
            ),
        )?;
        let _shutdown = if exec.prevent_reboot && cfg!(windows) && run.mode == Mode::Backup {
            match os::ShutdownGuard::start() {
                Ok(guard) => Some(guard),
                Err(e) => {
                    run.log.add(
                        Phase::Prepare,
                        Level::Warning,
                        "",
                        format!("Shutdown prevention unavailable: {e:#}"),
                    )?;
                    None
                }
            }
        } else {
            None
        };
        let apply_hook = |stage: &str, args: &[String]| -> Result<()> {
            if let Err(e) = hook(run.job, run.roots, stage, args, run.ctl, run.log) {
                if exec.require_hook_success {
                    return Err(e);
                }
                run.log
                    .add(Phase::Prepare, Level::Warning, "", format!("{e:#}"))?;
            }
            Ok(())
        };
        let result = (|| -> Result<()> {
            if run.mode == Mode::Backup {
                apply_hook("before", &exec.before)?;
            }
            let mut shadow = if run.mode != Mode::Preview && o.transfer.snapshot != Snapshot::Off {
                match os::Shadow::create(run.source) {
                    Ok(image) => {
                        run.log
                            .add(Phase::Prepare, Level::Info, "", "Using VSS shadow copy")?;
                        Some(image)
                    }
                    Err(e) if o.transfer.snapshot == Snapshot::Prefer => {
                        run.log.add(
                            Phase::Prepare,
                            Level::Warning,
                            "",
                            format!("VSS unavailable. Reading live files without a shadow copy. {e}"),
                        )?;
                        None
                    }
                    Err(e) => return Err(e),
                }
            } else {
                None
            };
            let source = shadow.as_ref().map_or(run.source, |s| s.path.as_path());
            let snapshot_run = Run { source, ..*run };
            let result = self.work(&snapshot_run, stats);
            if let Some(image) = &mut shadow
                && let Err(e) = image.release()
            {
                run.log
                    .add(Phase::Finish, Level::Warning, "", e.to_string())?;
            }
            result
        })();
        if run.mode == Mode::Backup
            && (result.is_ok() || exec.after_failure)
            && !run.ctl.cancelled()
            && let Err(e) = apply_hook(if result.is_ok() { "after" } else { "failed" }, &exec.after)
        {
            if result.is_ok() {
                return Err(e);
            }
            run.log
                .add(Phase::Finish, Level::Error, "", format!("{e:#}"))?;
        }
        result?;
        if run.mode == Mode::Backup && run.log.errors() == 0 {
            for (path, dev) in [
                (&run.roots.source, &o.source_device),
                (&run.roots.destination, &o.destination_device),
            ] {
                if dev.eject != Eject::Never
                    && let Err(e) = os::eject(path, &dev.volume, dev.eject == Eject::Media)
                {
                    run.log.add(
                        Phase::Finish,
                        Level::Warning,
                        "",
                        format!("Drive was not ejected: {e:#}"),
                    )?;
                }
            }
        }
        Ok(())
    }

    fn work(&self, run: &Run<'_>, stats: &mut Summary) -> Result<()> {
        run.roots.check_before_write(run.job)?;
        let index = Index::open(self, run.job.id, &run.roots.namespace)?;
        index.reset(run.id)?;
        if run.mode != Mode::Verify {
            crate::storage::Storage::preflight(&run.roots.destination)?;
        }
        run.ctl.phase(Phase::Scan, 0, 0);
        scan::scan(run, &index, stats)?;
        let phase = if run.mode == Mode::Verify {
            Phase::Verify
        } else {
            Phase::Plan
        };
        run.ctl.phase(phase, stats.source_files, 0);
        planner::plan(run, &index, &index, stats)?;
        run.log.flush()?;
        run.ctl.checkpoint()?;
        if run.mode == Mode::Verify {
            return Ok(());
        }
        planner::safeguards(run, stats)?;
        if run.mode == Mode::Preview {
            return Ok(());
        }
        let storage = transfer::apply(run, &index, stats)?;
        if run.job.options.transfer.verify_after {
            // The independent scan visits two trees and can discover new
            // entries. Only the comparison has a known source count.
            run.ctl.phase(Phase::Verify, 0, 0);
            // Use a separate spool to keep the original execution plan available.
            let verification = Run {
                mode: Mode::Verify,
                ..*run
            };
            let mut verify_stats = Summary::default();
            let verify = Index::temporary(self, &run.roots.namespace)?;
            scan::scan(&verification, &verify, &mut verify_stats)?;
            run.ctl.phase(Phase::Verify, verify_stats.source_files, 0);
            planner::plan(&verification, &verify, &index, &mut verify_stats)?;
            stats.differences = verify_stats.differences;
            stats.verified = verify_stats.verified;
            ensure!(
                stats.differences == 0,
                "{} during final verification",
                counted(stats.differences, "difference")
            );
        }
        run.ctl.checkpoint()?;
        run.roots.check_live(run.job)?;
        index.commit_manifest(run)?;
        storage.trim(self, run)?;
        Ok(())
    }
}
