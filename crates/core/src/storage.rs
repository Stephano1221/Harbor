//! Destination-private staging and immutable-by-convention history. A folder
//! with the reserved name alone is not authority to touch its contents.
mod proof;
use crate::{
    Home, Job, Level, Phase, Uuid,
    context::Run,
    fsops,
    paths::{self, PRIVATE, checked, entry, make_dir, relative},
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, Utc};
use harbor_platform as os;
pub(crate) use proof::Evidence;
pub use proof::VersionRecord;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

const MAGIC: &[u8] = b"Harbor private backup data v1\n";
const SIGNATURE: &str = "format.txt";

fn check_private(root: &Path) -> Result<()> {
    let m = fs::symlink_metadata(root)?;
    ensure!(
        m.is_dir() && !os::is_redirect(&m),
        "Unsafe private directory {}",
        root.display()
    );
    let p = root.join(SIGNATURE);
    let valid = entry(&p)?
        .is_some_and(|m| m.is_file() && !os::is_redirect(&m) && m.len() == MAGIC.len() as u64)
        && fs::read(p)? == MAGIC;
    ensure!(
        valid,
        "{} already exists without a valid Harbor marker. Use a different destination",
        root.display()
    );
    Ok(())
}

#[derive(Clone)]
pub(crate) struct Storage {
    destination: PathBuf,
    pub root: PathBuf,
    pub stage: PathBuf,
    pub stamp: String,
}

impl Storage {
    pub fn preflight(destination: &Path) -> Result<()> {
        let private = checked(destination, PRIVATE)?;
        if entry(&private)?.is_some() {
            check_private(&private)?;
        }
        Ok(())
    }

    pub fn prepare(run: &Run<'_>) -> Result<Self> {
        let destination = &run.roots.destination;
        run.roots.prepare_destination(run.job)?;
        let private = checked(destination, PRIVATE)?;
        match fs::create_dir(&private) {
            Ok(()) => {
                let mut marker = File::create_new(private.join(SIGNATURE))?;
                marker.write_all(MAGIC)?;
                marker.sync_all()?;
                #[cfg(windows)]
                let _ = os::set_attributes(&private, 2);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        check_private(&private)?;
        let root = make_dir(&private, &run.job.id.to_string())?;
        let stage = make_dir(&root, "staging")?;
        let stamp = format!("{}-{}", Utc::now().timestamp_millis(), run.id);
        Ok(Self {
            root,
            stage,
            stamp,
            destination: destination.clone(),
        })
    }

    fn validate(&self) -> Result<()> {
        let rel = self
            .stage
            .strip_prefix(&self.destination)?
            .to_str()
            .context("Invalid staging folder")?;
        let stage = checked(&self.destination, rel)?;
        ensure!(stage == self.stage, "Unexpected staging directory");
        let meta = fs::symlink_metadata(&stage)?;
        ensure!(
            meta.is_dir() && !os::is_redirect(&meta),
            "Staging directory was redirected"
        );
        Ok(())
    }

    pub fn partial(&self, rel: &str) -> Result<PathBuf> {
        self.validate()?;
        let name = blake3::hash(rel.as_bytes()).to_hex();
        checked(&self.stage, &format!("{name}.part"))
    }

    pub fn version_key(&self, rel: &str) -> String {
        format!("{}/{rel}", self.stamp)
    }
    pub fn version_path(&self, rel: &str) -> Result<PathBuf> {
        self.validate()?;
        let base = make_dir(&self.root, &format!("history/{}", self.stamp))?;
        let p = checked(&base, rel)?;
        if let Some((parent, _)) = rel.rsplit_once('/') {
            make_dir(&base, parent)?;
        }
        Ok(p)
    }

    pub fn trim(&self, home: &Home, run: &Run<'_>) -> Result<()> {
        let p = &run.job.options.plan;
        if p.version_days == 0 && p.versions_per_file == 0 {
            return Ok(());
        }
        self.validate()?;
        let mut counts = HashMap::<String, u32>::new();
        let cutoff = Utc::now().timestamp_millis() - i64::from(p.version_days) * 86_400_000;
        let db = home.ledger()?;
        visit(&self.root, |v| {
            run.ctl.checkpoint()?;
            // Files without an exact record must not displace a known
            // version from the retention count or be deleted by this profile.
            if VersionRecord::lookup(&db, run.job.id, &v.key)? != VersionRecord::Stored {
                return Ok(true);
            }
            let n = counts.entry(v.path.clone()).or_default();
            *n += 1;
            if *n > p.minimum_versions
                && ((p.version_days > 0 && v.saved.timestamp_millis() < cutoff)
                    || (p.versions_per_file > 0 && *n > p.versions_per_file))
            {
                let file = checked(&self.root, &format!("history/{}", v.key))?;
                remove_leaf(&file, false)?;
                run.log.forget_version(run.job.id, &v.key)?;
                run.log.add(
                    Phase::Cleanup,
                    Level::Info,
                    &v.path,
                    format!("Expired version from {}", v.saved),
                )?;
            }
            Ok(true)
        })
    }
}

/// Read-only handling is scoped to the destination leaf. Never recurse or
/// clear a read-only bit through a symlink or a shared hard link.
pub(crate) fn remove_leaf(file: &Path, protect: bool) -> Result<()> {
    let m = fs::symlink_metadata(file)?;
    if os::is_redirect(&m) {
        if os::is_directory_link(&m) {
            fs::remove_dir(file)?;
        } else {
            fs::remove_file(file)?;
        }
        return Ok(());
    }
    ensure!(m.is_file(), "Refusing to delete a directory as a file");
    let attrs = os::attributes(&m);
    if attrs & 1 != 0 {
        ensure!(!protect, "Read-only file: {}", file.display());
        ensure!(
            os::link_count(&File::open(file)?)? == 1,
            "Read-only hard link"
        );
        os::set_attributes(file, attrs & !1)?;
    }
    if let Err(e) = fs::remove_file(file) {
        if attrs & 1 != 0 {
            let _ = os::set_attributes(file, attrs);
        }
        return Err(e.into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub key: String,
    pub path: String,
    pub saved: DateTime<Utc>,
    pub bytes: u64,
    pub record: VersionRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestorePolicy {
    RequireRecord,
    /// Allow recovery when the profile has no record of this archive run.
    /// A mismatch with any known record still prevents recovery.
    AllowUnrecorded,
}

fn parse_stamp(name: &str) -> Option<DateTime<Utc>> {
    let (time, id) = name.split_once('-')?;
    let uuid = Uuid::parse_str(id).ok()?;
    let millis = time.parse().ok()?;
    if name != format!("{millis}-{uuid}") {
        return None;
    }
    DateTime::from_timestamp_millis(millis)
}

fn visit(root: &Path, mut f: impl FnMut(Version) -> Result<bool>) -> Result<()> {
    let history = checked(root, "history")?;
    let Some(m) = entry(&history)? else {
        return Ok(());
    };
    ensure!(m.is_dir() && !os::is_redirect(&m), "Unsafe history root");
    let mut dirs = Vec::new();
    for result in fs::read_dir(&history)? {
        let dir = result?;
        let name = dir.file_name().to_string_lossy().into_owned();
        if let Some(saved) = parse_stamp(&name) {
            let m = fs::symlink_metadata(dir.path())?;
            ensure!(m.is_dir() && !os::is_redirect(&m), "Unsafe history folder");
            dirs.push((saved, name, dir.path()));
        }
    }
    dirs.sort_unstable_by(|a, b| b.cmp(a));
    for (saved, stamp, dir) in dirs {
        let mut it = WalkDir::new(&dir)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter();
        while let Some(result) = it.next() {
            let file = result?;
            let meta = fs::symlink_metadata(file.path())?;
            if os::is_redirect(&meta) && file.file_type().is_dir() {
                it.skip_current_dir();
            }
            if meta.is_dir() && !os::is_redirect(&meta) {
                continue;
            }
            let rel = file
                .path()
                .strip_prefix(&dir)?
                .to_str()
                .context("Invalid archive path")?
                .replace('\\', "/");
            relative(&rel)?;
            if !f(Version {
                key: format!("{stamp}/{rel}"),
                path: rel,
                saved,
                bytes: meta.len(),
                record: VersionRecord::Unavailable,
            })? {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn archive_root(home: &Home, job: &Job) -> Result<PathBuf> {
    let dest = paths::CopyRoot::resolve(job, home.path(), Local::now())?;
    let private = checked(&dest.path, PRIVATE)?;
    if entry(&private)?.is_some() {
        check_private(&private)?;
    }
    checked(&private, &job.id.to_string())
}

impl Home {
    pub fn versions(
        &self,
        job: &Job,
        filter: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Version>> {
        self.read_versions(job, filter, limit, offset as usize, None)
    }

    pub fn versions_with_total(
        &self,
        job: &Job,
        filter: &str,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<Version>, usize)> {
        let mut total = 0;
        let items = self.read_versions(job, filter, limit, offset, Some(&mut total))?;
        Ok((items, total))
    }

    fn read_versions(
        &self,
        job: &Job,
        filter: &str,
        limit: usize,
        offset: usize,
        mut total: Option<&mut usize>,
    ) -> Result<Vec<Version>> {
        let mut versions = Vec::new();
        let filter = filter.to_lowercase();
        let mut skip = offset;
        visit(&archive_root(self, job)?, |v| {
            if v.path.to_lowercase().contains(&filter) {
                if let Some(count) = &mut total {
                    **count += 1;
                }
                if skip > 0 {
                    skip -= 1;
                } else if versions.len() < limit {
                    versions.push(v);
                }
            }
            Ok(total.is_some() || versions.len() < limit)
        })?;
        let db = self.ledger()?;
        for v in &mut versions {
            v.record = VersionRecord::lookup(&db, job.id, &v.key)?;
        }
        Ok(versions)
    }

    /// Restore one version as a new file. Never replace an existing file.
    pub fn restore(&self, job: &Job, key: &str, folder: &Path) -> Result<PathBuf> {
        self.restore_with_policy(job, key, folder, RestorePolicy::RequireRecord)
    }

    pub fn restore_with_policy(
        &self,
        job: &Job,
        key: &str,
        folder: &Path,
        policy: RestorePolicy,
    ) -> Result<PathBuf> {
        ensure!(
            !key.contains('\\'),
            "Use the exact version key with forward slashes"
        );
        let (stamp, rel) = key.split_once('/').context("Invalid version key")?;
        ensure!(parse_stamp(stamp).is_some(), "Unknown version ID");
        relative(rel)?;
        let archive = archive_root(self, job)?;
        let input = checked(&archive, &format!("history/{key}"))?;
        let folder = folder
            .canonicalize()
            .context("Choose an existing restore folder")?;
        let out = checked(&folder, rel)?;
        ensure!(
            !paths::overlap(&folder, &archive)
                && !paths::is_private(&out)
                && !paths::within(&out, self.path()),
            "Choose a separate restore folder outside private Harbor storage"
        );
        ensure!(
            entry(&out)?.is_none(),
            "Restore would overwrite {}. Choose a different folder",
            out.display()
        );
        let meta = fs::symlink_metadata(&input)?;
        let evidence = self.version_evidence::<Evidence>(job.id, key)?;
        let ctl = crate::Control::default();
        if let Some(proof) = &evidence {
            proof.verify(&input, &ctl)?;
        } else {
            ensure!(
                VersionRecord::lookup(&*self.ledger()?, job.id, key)? == VersionRecord::Unavailable,
                "This file was not recorded under that name in the archive. Check the exact version key"
            );
            ensure!(
                policy == RestorePolicy::AllowUnrecorded,
                "No integrity record for this archive. Recover only if you trust the archive"
            );
        }
        if let Some((parent, _)) = rel.rsplit_once('/') {
            make_dir(&folder, parent)?;
        }
        if os::is_redirect(&meta) {
            os::create_link(&fs::read_link(&input)?, &out, os::is_directory_link(&meta))?;
        } else {
            ensure!(meta.is_file(), "Restore needs a file");
            let tmp =
                tempfile::NamedTempFile::new_in(out.parent().context("Invalid restore path")?)?
                    .into_temp_path();
            fs::copy(&input, &tmp)?;
            if let Some(proof) = &evidence {
                proof.verify(&tmp, &ctl)?;
            } else {
                // A portable copy may outlive the original state directory.
                // In that case, still check that the restore matches its input.
                let mut buf = vec![0u8; 256 * 1024];
                let streams = job.options.transfer.streams;
                ensure!(
                    fsops::digest(&input, streams, &ctl, &mut buf)?
                        == fsops::digest(&tmp, streams, &ctl, &mut buf)?,
                    "Restored data verification failed"
                );
            }
            os::publish(&tmp, &out, false)?;
        }
        Ok(out)
    }
}
