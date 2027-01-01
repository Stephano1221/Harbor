//! POSIX implementation for developing and testing the portable engine.
//! Windows-only requests fail explicitly rather than silently changing policy.
use crate::{MetadataOptions, Volume};
use anyhow::{Result, bail, ensure};
use std::{
    ffi::OsString,
    fs::{self, File, FileTimes},
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

pub fn remove_empty_dir(path: &Path, _protect_readonly: bool) -> io::Result<()> {
    fs::remove_dir(path)
}

pub fn volume(p: &Path) -> Result<Volume> {
    let m = p
        .ancestors()
        .find_map(|s| s.metadata().ok())
        .ok_or_else(|| anyhow::anyhow!("Missing mount"))?;
    Ok(Volume {
        root: PathBuf::from("/"),
        serial: format!("{:X}", m.dev()),
        filesystem: String::new(),
        remote: false,
        removable: false,
        ssd: false,
    })
}
pub fn volumes() -> Vec<Volume> {
    volume(Path::new("/")).into_iter().collect()
}
pub fn eject(_: &Path, _: &str, _: bool) -> Result<()> {
    bail!("Ejection needs Windows")
}
pub fn credential(_: &str) -> Result<(String, String)> {
    bail!("Credential Manager needs Windows")
}
pub fn authenticate(_: &Path, target: &str) -> Result<()> {
    ensure!(target.is_empty(), "UNC authentication needs Windows");
    Ok(())
}
pub fn attributes(m: &fs::Metadata) -> u32 {
    m.permissions().readonly() as u32
}
pub fn set_attributes(p: &Path, bits: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perm = p.metadata()?.permissions();
    if bits & 1 != 0 {
        perm.set_readonly(true);
    } else {
        perm.set_mode(perm.mode() | 0o200);
    }
    fs::set_permissions(p, perm)?;
    Ok(())
}
pub fn identity(path: &Path) -> Option<String> {
    let m = path.symlink_metadata().ok()?;
    Some(format!(
        "{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.ctime(),
        m.ctime_nsec()
    ))
}
pub fn link_count(file: &File) -> io::Result<u32> {
    Ok(file.metadata()?.nlink() as u32)
}
pub fn stream_names(_: &Path) -> Result<Vec<OsString>> {
    bail!("NTFS data streams require Windows")
}
pub fn publish(from: &Path, to: &Path, replace: bool) -> Result<()> {
    if replace {
        fs::rename(from, to)?;
    } else {
        fs::hard_link(from, to)?;
        fs::remove_file(from)?;
    }
    Ok(())
}
pub fn permissions_bytes(path: &Path) -> Result<Vec<u8>> {
    Ok(path.metadata()?.mode().to_le_bytes().to_vec())
}
pub fn copy_metadata(from: &Path, to: &Path, opts: MetadataOptions) -> Result<()> {
    let m = from.metadata()?;
    let mut t = FileTimes::new();
    if opts.modified {
        t = t.set_modified(m.modified()?);
    }
    if opts.accessed {
        t = t.set_accessed(m.accessed()?);
    }
    if opts.modified || opts.accessed {
        File::open(to)?.set_times(t)?;
    }
    if opts.permissions {
        fs::set_permissions(to, m.permissions())?;
    } else if opts.attributes {
        set_attributes(to, attributes(&m))?;
    }
    Ok(())
}
pub fn clone_range(_: &File, _: &File, _: u64, _: u64) -> bool {
    false
}
pub fn create_link(target: &Path, link: &Path, _: bool) -> Result<()> {
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}
pub fn is_directory_link(_: &fs::Metadata) -> bool {
    false
}
pub fn system_times() -> (Duration, Duration) {
    (Duration::MAX, Duration::ZERO)
}
pub fn on_battery() -> bool {
    false
}
pub struct WorkerScope;
pub fn worker_scope(cpu: &str, _: bool, _: bool) -> Result<WorkerScope> {
    ensure!(cpu.is_empty(), "Worker CPU mask requires Windows");
    Ok(WorkerScope)
}
pub struct ShutdownGuard;
impl ShutdownGuard {
    pub fn start() -> Result<Self> {
        bail!("Shutdown prevention requires Windows")
    }
}
pub struct Shadow {
    pub path: PathBuf,
}
impl Shadow {
    pub fn create(_: &Path) -> Result<Self> {
        bail!("Volume Shadow Copy (VSS) requires Windows. Set VSS to 'Off' for this job.")
    }
    pub fn release(&mut self) -> Result<()> {
        Ok(())
    }
}
