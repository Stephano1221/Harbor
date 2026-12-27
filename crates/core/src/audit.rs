//! Verify the latest completed copy without needing the source. A baseline is
//! local to the state directory and bound to the job and destination volume.
//! Neither the mutable scan cache nor the live file selection is consulted.
use crate::{
    Action, Control, Home, Job, Level, Phase, Report, Step, fsops,
    index::{Index, Kind},
    ledger::Journal,
    paths::{CopyRoot, checked, entry},
};
use anyhow::{Context, Result, ensure};
use harbor_platform as os;
use rusqlite::OptionalExtension;
use std::{fs, path::Path};

struct Expected {
    path: String,
    kind: u8,
    size: u64,
    digest: Option<String>,
    target: Option<String>,
}

impl Expected {
    fn check(
        &self,
        root: &Path,
        streams: bool,
        ctl: &Control,
        buffer: &mut [u8],
    ) -> Result<Option<(Action, &'static str)>> {
        let path = checked(root, &self.path)?;
        let Some(meta) = entry(&path)? else {
            return Ok(Some((Action::Missing, "Missing from backup")));
        };
        let different = |reason| Some((Action::Different, reason));
        if self.kind == Kind::File as u8 {
            if !meta.is_file() || os::is_redirect(&meta) {
                return Ok(different("File type changed"));
            }
            if meta.len() != self.size {
                return Ok(different("File size changed"));
            }
            let expected = self
                .digest
                .as_ref()
                .context("No content digest in baseline")?;
            let identity = os::identity(&path);
            let hash = fsops::digest(&path, streams, ctl, buffer)?;
            if hash != *expected {
                return Ok(different("File content differs from backup digest"));
            }
            let after = fs::symlink_metadata(&path)?;
            if os::is_redirect(&after)
                || after.len() != meta.len()
                || after.modified()? != meta.modified()?
                || identity.is_some() && os::identity(&path) != identity
            {
                return Ok(different("File changed during check"));
            }
        } else {
            ensure!(
                self.kind == Kind::FileLink as u8 || self.kind == Kind::FolderLink as u8,
                "Invalid baseline entry"
            );
            if !os::is_redirect(&meta)
                || os::is_directory_link(&meta) != (self.kind == Kind::FolderLink as u8)
                || fs::read_link(&path)?.to_str() != self.target.as_deref()
            {
                return Ok(different("Link type or target changed"));
            }
        }
        Ok(None)
    }
}

pub(crate) fn audit(
    home: &Home,
    job: &Job,
    root: &CopyRoot,
    ctl: &Control,
    log: &Journal,
    report: &mut Report,
) -> Result<()> {
    ctl.checkpoint()?;
    let scope = root.key();
    let index = Index::open(home, job.id, &scope)?;
    let (run,saved,streams,skipped,files):(String,i64,bool,i64,i64)=index.db.query_row(
        "SELECT run,saved,streams,skipped,files FROM baselines WHERE scope=?1",[&scope],
        |row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?))
    ).optional()?.context("No completed backup for this destination in this profile. Run a backup with indexed or full hashes first")?;
    let (files, skipped) = (u64::try_from(files)?, u64::try_from(skipped)?);
    let stamp = chrono::DateTime::from_timestamp(saved, 0).context("Invalid baseline time")?;
    log.add(
        Phase::Prepare,
        Level::Info,
        "",
        format!(
            "Checking {} against backup {run} from {stamp}",
            root.path.display()
        ),
    )?;
    ensure!(
        !index
            .db
            .prepare(
                "SELECT 1 FROM expected_files WHERE scope=?1 AND kind=1 AND digest IS NULL LIMIT 1"
            )?
            .exists([&scope])?,
        "The backup used metadata comparison. Run a backup with indexed or full hashes before checking this copy"
    );
    index.reset(report.id)?;
    if files == 0 {
        log.add(
            Phase::Verify,
            Level::Warning,
            "",
            "No file contents were recorded for this backup",
        )?;
    }
    if skipped != 0 {
        log.add(
            Phase::Verify,
            Level::Warning,
            "",
            format!("{skipped} preserved or conflicting files are outside the recorded backup"),
        )?;
    }
    ctl.phase(Phase::Verify, files, 0);
    let stats = &mut report.stats;
    stats.skipped = skipped;
    let tx = index.db.unchecked_transaction()?;
    let mut q = tx.prepare(
        "SELECT k,path,kind,bytes,digest,target FROM expected_files WHERE scope=?1 ORDER BY k",
    )?;
    let mut rows = q.query([&scope])?;
    let mut buffer = vec![0; 256 * 1024];
    while let Some(row) = rows.next()? {
        ctl.checkpoint()?;
        let key: String = row.get(0)?;
        let file = Expected {
            path: row.get(1)?,
            kind: row.get(2)?,
            size: u64::try_from(row.get::<_, i64>(3)?)?,
            digest: row.get(4)?,
            target: row.get(5)?,
        };
        ctl.path(&file.path);
        stats.source_files += 1;
        stats.source_bytes += file.size;
        let issue = match crate::context::retry(job, ctl, log, Phase::Verify, &file.path, || {
            file.check(&root.path, streams, ctl, &mut buffer)
        }) {
            Ok(None) => None,
            Ok(Some((action, reason))) => Some((action, reason.to_owned())),
            Err(e) => {
                ctl.checkpoint()?;
                Some((Action::Different, format!("Unable to verify file: {e:#}")))
            }
        };
        if let Some((action, reason)) = issue {
            stats.differences += 1;
            log.add(Phase::Verify, Level::Error, &file.path, &reason)?;
            index.add(
                &key,
                &Step {
                    action,
                    path: file.path,
                    bytes: file.size,
                    reason,
                    from: None,
                },
                None,
            )?;
        } else {
            stats.verified += 1;
            if job.options.logging.log_unchanged {
                log.add(
                    Phase::Verify,
                    Level::Info,
                    &file.path,
                    "Matches backup digest",
                )?;
            }
        }
        ctl.advance(1, file.size);
    }
    drop(rows);
    drop(q);
    ensure!(stats.source_files == files, "Incomplete integrity baseline");
    tx.commit()?;
    ctl.checkpoint()?;
    root.validate(job)
}
