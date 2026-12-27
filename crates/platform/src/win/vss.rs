//! The Windows CIM provider is the VSS requester. No user-supplied path is
//! interpolated into PowerShell code. The snapshot is crash-consistent.
use super::volume;
use crate::background_command;
use anyhow::{Context, Result, ensure};
use std::{
    env,
    path::{Component, Path, PathBuf},
};

const CREATE: &str = r#"
$ErrorActionPreference = 'Stop'
$r = Invoke-CimMethod -ClassName Win32_ShadowCopy -MethodName Create -Arguments @{
    Volume = $env:HARBOR_VSS_VALUE
    Context = 'ClientAccessible'
}
if ($r.ReturnValue -ne 0) { throw "VSS provider error $($r.ReturnValue)" }
try {
    $copy = Get-CimInstance Win32_ShadowCopy -Filter "ID='$($r.ShadowID)'"
    if (-not $copy.DeviceObject) { throw "VSS device unavailable" }
    [Console]::WriteLine($copy.ID)
    [Console]::WriteLine($copy.DeviceObject)
} catch {
    Get-CimInstance Win32_ShadowCopy -Filter "ID='$($r.ShadowID)'" | Remove-CimInstance
    throw
}
"#;
const REMOVE: &str = r#"
$ErrorActionPreference = 'Stop'
Get-CimInstance Win32_ShadowCopy -Filter "ID='$env:HARBOR_VSS_VALUE'" | Remove-CimInstance
"#;

fn cim(command: &str, value: &str) -> Result<String> {
    let shell = PathBuf::from(env::var_os("SystemRoot").context("Windows directory unavailable")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let out = background_command(shell)
        .args([
            "-NoLogo",
            "-NonInteractive",
            "-NoProfile",
            "-Command",
            command,
        ])
        .env("HARBOR_VSS_VALUE", value)
        .output()
        .context("Starting VSS provider")?;
    ensure!(
        out.status.success(),
        "VSS failed (check elevation and volume support): {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8(out.stdout)?)
}

/// Windows volume APIs may return a drive root without the extended-path
/// prefix even when the canonical source path includes it. CIM expects a
/// drive or mounted folder with a trailing separator.
fn mount_and_relative(source: &Path, root: &Path) -> Result<(String, PathBuf)> {
    fn local(path: &Path) -> Result<&Path> {
        let name = path.to_str().context("Invalid local volume path")?;
        Ok(Path::new(name.strip_prefix(r"\\?\").unwrap_or(name)))
    }
    let mount = local(root)?;
    let src = local(source)?;
    let rel = src
        .strip_prefix(mount)
        .context("Source is outside its reported VSS mount")?;
    ensure!(
        rel.components().all(|c| matches!(c, Component::Normal(_))),
        "Invalid VSS relative path"
    );
    let mut drive = mount.to_str().context("Invalid mount point")?.to_owned();
    if !drive.ends_with('\\') {
        drive.push('\\');
    }
    Ok((drive, rel.to_path_buf()))
}

pub struct Shadow {
    id: String,
    pub path: PathBuf,
}

impl Shadow {
    pub fn create(source: &Path) -> Result<Self> {
        let disk = volume(source)?;
        ensure!(!disk.remote, "VSS requires a local volume");
        let (mount, rel) = mount_and_relative(source, &disk.root)?;
        let text = cim(CREATE, &mount)?;
        let mut lines = text.lines();
        let id = lines.next().context("VSS returned no ID")?.trim();
        ensure!(
            id.len() == 38
                && id.starts_with('{')
                && id.ends_with('}')
                && id[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-'),
            "Invalid shadow identifier"
        );
        let mut shadow = Self {
            id: id.into(),
            path: PathBuf::new(),
        };
        let device = lines.next().context("VSS returned no device")?.trim();
        let number = device
            .strip_prefix(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy")
            .context("Unexpected VSS device")?;
        ensure!(number.parse::<u64>().is_ok(), "Invalid VSS volume number");
        shadow.path = PathBuf::from(format!("{device}\\")).join(rel);
        ensure!(shadow.path.is_dir(), "Shadow source is inaccessible");
        Ok(shadow)
    }
    pub fn release(&mut self) -> Result<()> {
        if !self.id.is_empty() {
            cim(REMOVE, &self.id).with_context(|| format!("Releasing VSS snapshot {}", self.id))?;
            self.id.clear();
        }
        Ok(())
    }
}
impl Drop for Shadow {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_verbatim_paths_and_nested_mounts_without_creating_a_snapshot() {
        let (drive, rel) =
            mount_and_relative(Path::new(r"\\?\C:\work\open files"), Path::new("C:\\")).unwrap();
        assert_eq!(drive, "C:\\");
        assert_eq!(rel, Path::new(r"work\open files"));
        let (mount, rel) = mount_and_relative(
            Path::new(r"C:\data\disk\photos"),
            Path::new(r"\\?\C:\data\disk"),
        )
        .unwrap();
        assert_eq!(mount, "C:\\data\\disk\\");
        assert_eq!(rel, Path::new("photos"));
        assert!(mount_and_relative(Path::new(r"E:\other"), Path::new("C:\\")).is_err());

        let dir = tempfile::tempdir().unwrap();
        let canonical = dir.path().canonicalize().unwrap();
        let disk = volume(&canonical).unwrap();
        let (mount, rel) = mount_and_relative(&canonical, &disk.root).unwrap();
        assert_eq!(
            PathBuf::from(mount).join(rel).canonicalize().unwrap(),
            canonical
        );
    }
}
