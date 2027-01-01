use crate::{
    Control, Phase,
    config::{Links, Removal},
    context::Run,
    index::{Index, Item, Kind},
    paths::{checked, entry, is_private, relative, within},
};
use anyhow::{Context, Result, ensure};
use harbor_platform as os;
use std::{
    ffi::OsStr,
    fs::{self, File},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(crate) fn modified(m: &fs::Metadata) -> Result<i64> {
    Ok(time_value(m.modified()?))
}

pub(crate) fn time_value(t: SystemTime) -> i64 {
    let n = match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(dt) => dt.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    n.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// Validate targets when enumerating and again when opening them. In a
/// shadow copy, map back to the live tree for the profile exclusion.
pub(crate) fn validate_follow(run: &Run<'_>, path: &Path, rel: &str) -> Result<()> {
    let inside = path
        .strip_prefix(run.source)
        .with_context(|| format!("Refusing to follow '{rel}' outside the source"))?;
    ensure!(
        !is_private(inside) && !within(&run.roots.source.join(inside), &run.roots.home),
        "Refusing to follow '{rel}' into private Harbor storage"
    );
    if run.job.options.scan.same_volume {
        ensure!(
            os::same_volume(run.source, path)?,
            "Cross-volume link: {rel}"
        );
    }
    Ok(())
}

pub(crate) fn source_path(run: &Run<'_>, rel: &str) -> Result<PathBuf> {
    if run.job.options.scan.links == Links::Follow {
        let p = run.source.join(relative(rel)?).canonicalize()?;
        validate_follow(run, &p, rel)?;
        Ok(p)
    } else {
        checked(run.source, rel)
    }
}

pub(crate) fn unchanged(path: &Path, expected: Option<&Item>) -> Result<()> {
    let m = entry(path)?;
    let (Some(m), Some(want)) = (&m, expected) else {
        ensure!(
            m.is_none() && expected.is_none(),
            "{} appeared or disappeared after planning",
            path.display()
        );
        return Ok(());
    };
    let matches = match want.kind {
        Kind::File => {
            m.is_file()
                && !os::is_redirect(m)
                && m.len() == want.bytes
                && modified(m)? == want.modified
                && want
                    .identity
                    .as_ref()
                    .is_none_or(|id| os::identity(path).as_ref() == Some(id))
        }
        Kind::Folder => m.is_dir() && !os::is_redirect(m),
        Kind::FileLink | Kind::FolderLink => {
            os::is_redirect(m)
                && fs::read_link(path)?.to_str() == want.target.as_deref()
                && os::is_directory_link(m) == (want.kind == Kind::FolderLink)
        }
    };
    ensure!(
        matches,
        "{} changed after planning. Rescan before updating it",
        path.display()
    );
    Ok(())
}

pub(crate) fn stream_path(path: &Path, name: &OsStr) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(name);
    p.into()
}

pub(crate) fn read_hash(path: &Path, ctl: &Control, buffer: &mut [u8]) -> Result<blake3::Hash> {
    let mut file = File::open(path).with_context(|| format!("Open {}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    loop {
        let n = ctl.read(&mut file, buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize())
}

/// Bind stream names and their individual hashes to the primary stream.
pub(crate) fn with_streams(
    primary: blake3::Hash,
    path: &Path,
    streams: bool,
    ctl: &Control,
    buf: &mut [u8],
) -> Result<String> {
    if !streams {
        return Ok(primary.to_hex().to_string());
    }
    let mut hash = blake3::Hasher::new();
    hash.update(primary.as_bytes());
    for name in os::stream_names(path)? {
        let bytes = name.as_encoded_bytes();
        hash.update(&(bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
        hash.update(read_hash(&stream_path(path, &name), ctl, buf)?.as_bytes());
    }
    Ok(hash.finalize().to_hex().to_string())
}

pub(crate) fn digest(path: &Path, streams: bool, ctl: &Control, buf: &mut [u8]) -> Result<String> {
    with_streams(read_hash(path, ctl, buf)?, path, streams, ctl, buf)
}

/// Evaluate the same protection in the plan and at the point of deletion.
/// A cached scan is useful for planning, but cannot authorize permanent
/// deletion on a share with unreliable change timestamps.
pub(crate) fn deletion_allowed(
    run: &Run<'_>,
    manifest: &Index,
    item: &Item,
    phase: Phase,
) -> Result<bool> {
    let o = &run.job.options;
    if o.plan.removal != Removal::Delete || !o.safety.protect_modified {
        return Ok(true);
    }
    let Some(previous) = manifest.managed(&item.key(run.job))? else {
        return Ok(if item.kind == Kind::Folder {
            o.plan.remove_empty_dirs
        } else {
            o.plan.remove_untracked
        });
    };
    if previous.kind != Some(item.kind as u8) {
        return Ok(false);
    }
    match item.kind {
        Kind::Folder => Ok(true), // The caller can only remove an empty folder.
        Kind::FolderLink | Kind::FileLink => {
            Ok(previous.target.is_some() && previous.target == item.target)
        }
        Kind::File => {
            let Some(expected) = previous.digest else {
                return Ok(false);
            };
            if phase == Phase::Plan
                && let Some(scanned) = &item.digest
            {
                return Ok(*scanned == expected);
            }
            let mut buf = vec![0; 256 * 1024];
            let actual = run.retry(phase, &item.path, || {
                let path = checked(&run.roots.destination, &item.path)?;
                unchanged(&path, Some(item))?;
                digest(&path, o.transfer.streams, run.ctl, &mut buf)
            })?;
            Ok(actual == expected)
        }
    }
}
