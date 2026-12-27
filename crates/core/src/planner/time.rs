use super::*;
use crate::fsops::modified;
use rusqlite::OptionalExtension;
use std::{
    fs::FileTimes,
    time::{Duration, SystemTime},
};
use tempfile::NamedTempFile;

fn known(path: &Path) -> u64 {
    match os::volume(path)
        .map(|v| v.filesystem.to_ascii_uppercase())
        .as_deref()
    {
        Ok("FAT" | "FAT32") => 2_000_000_000,
        Ok("EXFAT") => 10_000_000,
        Ok("NTFS" | "REFS") => 100,
        _ => 1,
    }
}

/// Probe only a scratch file on a writable backup run. Never touch a source
/// timestamp, nor create anything below either root on preview or verify.
fn probe(root: &Path) -> Result<u64> {
    let tmp = NamedTempFile::new_in(root)?;
    let reference = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let mut values = [0u64; 3];
    for (i, delta) in [123_456_700, 1_746_284_900, 3_498_025_100]
        .into_iter()
        .enumerate()
    {
        tmp.as_file()
            .set_times(FileTimes::new().set_modified(reference + Duration::from_nanos(delta)))?;
        let read = modified(&tmp.as_file().metadata()?)?;
        values[i] = read.abs_diff(1_700_000_000_000_000_000);
    }
    let unit = [
        2_000_000_000,
        1_000_000_000,
        100_000_000,
        10_000_000,
        1_000_000,
        100_000,
        10_000,
        1_000,
        100,
        1,
    ]
    .into_iter()
    .find(|v| values.iter().all(|n| n % v == 0))
    .unwrap_or(1);
    Ok(unit)
}

pub(super) fn resolution(run: &Run<'_>, index: &Index) -> Result<u64> {
    let o = &run.job.options;
    let src = &o.source_device;
    let dst = &o.destination_device;
    let root = &run.roots.destination;
    let name = format!("unit:{}", index.namespace);
    let cached: Option<String> = index
        .db
        .query_row("SELECT value FROM meta WHERE key=?1", [&name], |r| r.get(0))
        .optional()?;
    let destination = if dst.tolerance_ms > 0 {
        dst.tolerance_ms * 1_000_000
    } else if let Some(v) = cached.and_then(|s| s.parse::<u64>().ok()) {
        v
    } else if run.mode == Mode::Backup && root.is_dir() {
        run.roots.check_live(run.job)?;
        match probe(root) {
            Ok(value) => {
                index.db.execute(
                    "INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)",
                    params![name, value.to_string()],
                )?;
                value
            }
            Err(e) => {
                run.log.add(
                    Phase::Plan,
                    Level::Warning,
                    "",
                    format!("Timestamp probe failed, using volume defaults: {e:#}"),
                )?;
                known(root)
            }
        }
    } else {
        known(root)
    };
    let source = if src.tolerance_ms > 0 {
        src.tolerance_ms * 1_000_000
    } else {
        known(&run.roots.source)
    };
    let samba = if src.samba || dst.samba {
        2_000_000_000
    } else {
        1
    };
    Ok(source.max(destination).max(samba))
}

pub(super) fn equal(a: i64, b: i64, tolerance: u64, skew: bool) -> bool {
    let diff = a.abs_diff(b);
    diff < tolerance || (skew && diff.abs_diff(3_600_000_000_000) < tolerance)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamps() {
        assert!(equal(1_234_567_800, 1_000_000_000, 1_000_000_000, false));
        assert!(!equal(1_000_000_001, 1, 1_000_000_000, false));
        assert!(!equal(3_600_000_000_000, 0, 1, false));
        assert!(equal(3_600_000_000_000, 1, 100, true));
        assert!(!equal(i64::MIN, i64::MAX, 100, true));
    }
    #[test]
    fn detects_local_resolution() {
        let dir = tempfile::tempdir().unwrap();
        assert!(probe(dir.path()).unwrap() > 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
