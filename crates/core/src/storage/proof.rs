//! Version integrity evidence lives in the local profile so damage to the
//! archive cannot silently change the expected contents of a restore.
use crate::{
    Control, Uuid,
    context::Run,
    fsops::digest,
    index::{Item, Kind},
};
use anyhow::{Context, Result, ensure};
use harbor_platform as os;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

/// Presence of an integrity record is distinct from successful verification.
/// Verification always reads the version again when restoring it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VersionRecord {
    Stored,
    /// The original profile or its history may be unavailable.
    Unavailable,
    /// The profile knows this run but did not record this path.
    Unexpected,
}

impl VersionRecord {
    pub(super) fn lookup(db: &Connection, job: Uuid, key: &str) -> Result<Self> {
        let (stamp, _) = key.split_once('/').context("Missing version path")?;
        let (_, run) = stamp.split_once('-').context("Missing version run ID")?;
        // Use an exact key. The prefix range catches alternate case, short
        // names and renamed files even after the original run log rotates.
        let job = job.to_string();
        if db
            .prepare_cached("SELECT 1 FROM version_digests WHERE job=?1 AND version=?2")?
            .exists(params![&job, key])?
        {
            return Ok(Self::Stored);
        }
        let known = db
            .prepare_cached(
                "SELECT 1 FROM version_digests WHERE job=?1 AND version>=?2 AND version<?3
             UNION ALL SELECT 1 FROM runs WHERE id=?4 LIMIT 1",
            )?
            .exists(params![job, format!("{stamp}/"), format!("{stamp}0"), run])?;
        Ok(if known {
            Self::Unexpected
        } else {
            Self::Unavailable
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Evidence {
    File { hash: String, streams: bool },
    Link { target: String, directory: bool },
}

impl Evidence {
    pub fn record(run: &Run<'_>, key: &str, path: &Path, item: &Item) -> Result<Self> {
        let evidence = if item.kind.link() {
            Self::Link {
                target: item.target.clone().context("Missing link target")?,
                directory: item.kind == Kind::FolderLink,
            }
        } else {
            ensure!(item.kind == Kind::File, "A version must be a file or link");
            let streams = run.job.options.transfer.streams;
            let hash = match &item.digest {
                Some(hash) => hash.clone(),
                None => digest(path, streams, run.ctl, &mut vec![0; 256 * 1024])?,
            };
            Self::File { hash, streams }
        };
        // Commit first. A crash may leave a record without a file, but a
        // visible, successfully written version will have its expected hash.
        run.log.record_version(run.job.id, key, &evidence)?;
        Ok(evidence)
    }

    pub fn verify(&self, path: &Path, ctl: &Control) -> Result<()> {
        let m = fs::symlink_metadata(path)?;
        let matches = match self {
            Self::File { hash, streams } => {
                m.is_file()
                    && !os::is_redirect(&m)
                    && digest(path, *streams, ctl, &mut vec![0; 256 * 1024])? == *hash
            }
            Self::Link { target, directory } => {
                os::is_redirect(&m)
                    && os::is_directory_link(&m) == *directory
                    && fs::read_link(path)?.to_str() == Some(target)
            }
        };
        ensure!(
            matches,
            "Archived version does not match the contents recorded when it was saved"
        );
        Ok(())
    }
}
