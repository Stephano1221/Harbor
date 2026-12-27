//! Narrow native boundary. The engine and both front ends are safe Rust.
#![deny(unsafe_op_in_unsafe_fn)]

use anyhow::{Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;
#[cfg(not(windows))]
mod portable;
#[cfg(not(windows))]
pub use portable::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub root: PathBuf,
    pub serial: String,
    pub filesystem: String,
    pub removable: bool,
    pub remote: bool,
    pub ssd: bool,
}

pub fn resolve_volume(path: &Path, serial: &str, track: bool) -> Result<PathBuf> {
    if serial.is_empty() {
        return Ok(path.to_owned());
    }
    let matches = |v: &Volume| v.serial.eq_ignore_ascii_case(serial);
    if volume(path).is_ok_and(|v| matches(&v)) {
        return Ok(path.to_owned());
    }
    ensure!(track, "Expected volume {serial} at {}", path.display());
    let mut candidates = volumes().into_iter().filter(matches);
    let disk = candidates
        .next()
        .ok_or_else(|| anyhow::anyhow!("Waiting for volume {serial}"))?;
    ensure!(
        candidates.next().is_none(),
        "Several volumes have serial {serial}"
    );
    let mut parts = path.components();
    ensure!(
        matches!(parts.next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
            && parts.next() == Some(std::path::Component::RootDir),
        "Drive tracking needs an absolute drive-letter path"
    );
    Ok(disk.root.join(parts.as_path()))
}

#[derive(Default, Clone, Copy)]
pub struct MetadataOptions {
    pub modified: bool,
    pub created: bool,
    pub accessed: bool,
    pub attributes: bool,
    pub permissions: bool,
}

pub fn is_redirect(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink() || attributes(meta) & 0x400 != 0
}

pub fn same_volume(a: &Path, b: &Path) -> Result<bool> {
    Ok(volume(a)?.serial == volume(b)?.serial)
}

/// Use a hook program directly, without interpreting file names as shell code.
pub fn background_command(exe: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut cmd = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    cmd
}
