//! The Windows CIM provider is the VSS requester. No user-supplied path is
//! interpolated into PowerShell code. The snapshot is crash-consistent.
use super::volume;
use crate::background_command;
use anyhow::{Context, Result, ensure};
use std::{
    env,
    io::{BufRead, BufReader, Write},
    path::{Component, Path, PathBuf},
    process::{Child, Stdio},
    sync::mpsc,
    time::Duration,
};

const LAUNCH: &str = include_str!("vss-launch.ps1");
const WORKER: &str = include_str!("vss-worker.ps1");
const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/HarborVss.exe"));
const HASH: &str = env!("HARBOR_VSS_HASH");
const INSTALL: &str = include_str!("vss-install.ps1");

fn powershell(script: &str) -> Result<std::process::Command> {
    let shell = PathBuf::from(env::var_os("SystemRoot").context("Windows directory unavailable")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut command = background_command(shell);
    command.args([
        "-NoLogo",
        "-NonInteractive",
        "-NoProfile",
        "-Command",
        script,
    ]);
    command.env("HARBOR_VSS_HASH", HASH);
    Ok(command)
}

/// Handle only the one-shot setup mode, before loading user settings or jobs.
/// The elevated process supplies all code itself, even for alternate-admin UAC.
pub fn vss_setup_status() -> Option<i32> {
    let mut args = env::args_os().skip(1);
    if args.next()? != "--install-vss-helper" {
        return None;
    }
    let Some(account) = args.next() else {
        return Some(2);
    };
    if args.next().is_some() {
        return Some(2);
    }
    let result = powershell(INSTALL).and_then(|mut cmd| {
        let mut child = cmd
            .env("HARBOR_VSS_ACCOUNT", account)
            .stdin(Stdio::piped())
            .spawn()?;
        let sent = child.stdin.take().unwrap().write_all(HELPER);
        let status = child.wait()?;
        sent?;
        Ok(status)
    });
    Some(result.ok().and_then(|status| status.code()).unwrap_or(1))
}

fn launch(mount: &str, launcher: &str, worker: &str) -> Result<Child> {
    let mut cmd = powershell(launcher)?;
    cmd.env("HARBOR_VSS_EXE", env::current_exe()?)
        .env("HARBOR_VSS_VALUE", mount)
        .env("HARBOR_VSS_WORKER", worker)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Starting VSS provider")
}
fn volume_name(mount: &str) -> Result<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    let root = super::wide(mount)?;
    let mut name = [0u16; 50];
    // SAFETY: the mount is NUL terminated and the buffer length is in WCHARs.
    unsafe {
        super::check(GetVolumeNameForVolumeMountPointW(
            root.as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
        ))?;
    }
    Ok(super::os_string(&name).to_string_lossy().into_owned())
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

const SOURCE: &str = "Harbor couldn't find the drive for the shadow copy. Check that the drive is connected and select the source folder again.";
const START: &str = "Harbor couldn't start the shadow copy helper. Try again. If this keeps happening, ask an administrator to check Windows PowerShell and Task Scheduler.";
const CREATE: &str = "Windows couldn't create a shadow copy. Try again. If this keeps happening, ask an administrator to check the Volume Shadow Copy service.";
const CLEANUP: &str = "Harbor couldn't confirm that Windows removed the temporary shadow copy. Ask an administrator to check for leftover shadow copies on the source drive.";

// Only display known messages. Helper output can include Windows diagnostics.
fn snapshot_message(reply: &str) -> &'static str {
    match reply.trim() {
        "Error Approval" => {
            "Harbor needs administrator privileges to set up shadow copies. Run the job again and approve the Windows prompt."
        }
        "Error Setup" => {
            "Harbor couldn't set up or start the shadow copy task. Check the Harbor task in Windows Task Scheduler."
        }
        "Error Verification" => {
            "Harbor couldn't verify the shadow copy helper. Check the Harbor installation and its scheduled task."
        }
        "Error Disabled" => {
            "The shadow copy helper is disabled. Enable the Harbor VSS task in Windows Task Scheduler."
        }
        "Error Busy" | "Error Provider 7" | "Error Provider 9" => {
            "The drive or shadow copy helper is busy. Wait for other backups to finish, then try again."
        }
        "Error Provider 1" => {
            "Windows denied access to shadow copies. Give the account running this job permission to create them."
        }
        "Error Provider 3" => SOURCE,
        "Error Provider 4" | "Error Provider 5" => {
            "Windows can't create shadow copies on this drive with these settings. Choose a supported local drive or set Volume Shadow Copy to Off for this job."
        }
        "Error Provider 6" => {
            "There isn't enough space for a shadow copy. Free up disk space or increase the space reserved for shadow copies."
        }
        "Error Provider 8" => {
            "This drive has reached its shadow copy limit. Review and remove unneeded shadow copies."
        }
        _ => CREATE,
    }
}

pub struct Shadow {
    helper: Option<Child>,
    heartbeat: Option<mpsc::Sender<()>>,
    pub path: PathBuf,
}

impl Shadow {
    pub fn create(source: &Path) -> Result<Self> {
        let disk = volume(source).map_err(|_| anyhow::anyhow!(SOURCE))?;
        ensure!(
            !disk.remote,
            "Windows can only create shadow copies on local drives. Choose a local source or set Volume Shadow Copy to Off for this job."
        );
        let (mount, rel) =
            mount_and_relative(source, &disk.root).map_err(|_| anyhow::anyhow!(SOURCE))?;
        let name = volume_name(&mount).map_err(|_| anyhow::anyhow!(SOURCE))?;
        let mut shadow = Self {
            heartbeat: None,
            helper: Some(launch(&name, LAUNCH, WORKER).map_err(|_| anyhow::anyhow!(START))?),
            path: PathBuf::new(),
        };
        let reply = shadow.ready()?;
        let (id, device) = reply
            .trim()
            .strip_prefix("OK ")
            .and_then(|s| s.split_once(' '))
            .context(CREATE)?;
        ensure!(
            id.len() == 38
                && id.starts_with('{')
                && id.ends_with('}')
                && id[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-'),
            CREATE
        );
        let number = device
            .strip_prefix(r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy")
            .context(CREATE)?;
        ensure!(number.parse::<u64>().is_ok(), CREATE);
        // The relay forwards heartbeats only after the native server confirms
        // a snapshot. Closing stdin releases the lease on exit or cancellation.
        let mut input = shadow.helper.as_mut().unwrap().stdin.take().unwrap();
        let (stop, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("vss-lease".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    receiver.recv_timeout(Duration::from_secs(30))
                {
                    if input.write_all(b"+\n").is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| anyhow::anyhow!(START))?;
        shadow.heartbeat = Some(stop);
        shadow.path = PathBuf::from(format!("{device}\\")).join(rel);
        ensure!(
            shadow.path.is_dir(),
            "Harbor couldn't read the source folder in the shadow copy. Check that the account running the job can open the folder, then try again."
        );
        Ok(shadow)
    }

    fn ready(&mut self) -> Result<String> {
        let mut line = String::new();
        let stdout = self.helper.as_mut().unwrap().stdout.as_mut().unwrap();
        if BufReader::new(stdout).read_line(&mut line).unwrap_or(0) == 0 {
            anyhow::bail!(START);
        }
        if !line.starts_with("OK ") {
            anyhow::bail!(snapshot_message(&line));
        }
        Ok(line)
    }

    pub fn release(&mut self) -> Result<()> {
        if let Some(child) = self.helper.take() {
            self.heartbeat.take();
            let out = child
                .wait_with_output()
                .map_err(|_| anyhow::anyhow!(CLEANUP))?;
            ensure!(
                out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "Released",
                CLEANUP
            );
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
    fn snapshot_helper_keeps_one_lease_until_release() {
        let mock = r#"
function Invoke-CimMethod { @{ ReturnValue = 0; ShadowID = 'test' } }
function Get-CimInstance { @{ ID = 'test'; DeviceObject = $volume } }
function Remove-CimInstance { $script:removed = $true }
"#;
        let worker = WORKER
            .replacen("try {", &format!("{mock}\ntry {{"), 1)
            .replace("$response.WriteLine('Released')",
                "if (!$script:removed) { throw 'cleanup skipped' }; $response.WriteLine('Released')");
        let mount = r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\";
        {
            let launcher = LAUNCH
                .replace("if ($admin -or !$interactive)", "if ($true)")
                .replace("-Verb RunAs", "");
            assert!(!launcher.contains("RunAs"));
            let mut shadow = Shadow {
                heartbeat: None,
                helper: Some(launch(mount, &launcher, &worker).unwrap()),
                path: PathBuf::new(),
            };
            assert_eq!(shadow.ready().unwrap().trim(), format!("OK test {mount}"));
            assert!(
                shadow
                    .helper
                    .as_mut()
                    .unwrap()
                    .try_wait()
                    .unwrap()
                    .is_none()
            );
            shadow.release().unwrap();
            shadow.release().unwrap();
        }
    }

    #[test]
    fn setup_builds_the_task_for_the_requesting_account() {
        // Build the definition in memory, omitting the registration call.
        let (setup, _) = INSTALL.split_once("# Never execute").unwrap();
        let check = r#"
if ($name -ne "Harbor-VSS-v1-$env:HARBOR_VSS_ACCOUNT") { throw 'Wrong task account' }
$expected = $env:HARBOR_VSS_ACCOUNT
if ($expected -eq 'S-1-5-19') {
    $expected = [Security.Principal.SecurityIdentifier]::new('S-1-5-19').Translate([Security.Principal.NTAccount]).Value
}
if (([xml]$task.XmlText).Task.RegistrationInfo.Author -ne $expected) { throw 'Wrong task author' }
if ($action.Path -ne [IO.Path]::Combine([Environment]::GetFolderPath('ProgramFiles'), 'Harbor', 'HarborVss.exe') -or $action.WorkingDirectory -ne $root -or $action.Arguments -ne $sid) { throw 'Invalid helper action' }
if ($task.Settings.MultipleInstances -ne 2) { throw 'Unbounded instances' }
[void][Security.AccessControl.RawSecurityDescriptor]::new($security)
if ($task.Triggers.Count -ne 0) { throw 'Unexpected trigger' }
"#;
        // A known account distinct from the installer and an unmapped SID.
        for account in ["S-1-5-19", "S-1-5-21-1-2-3-1001"] {
            let out = powershell(&format!("{setup}\n{check}"))
                .unwrap()
                .env("HARBOR_VSS_ACCOUNT", account)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn setup_verifies_binary_before_touching_disk_or_scheduler() {
        let (verify, _) = INSTALL
            .split_once("$folder = $scheduler.GetFolder")
            .unwrap();
        for bytes in [HELPER, b"wrong binary".as_slice()] {
            let mut child = powershell(verify)
                .unwrap()
                .env("HARBOR_VSS_ACCOUNT", "S-1-5-21-1-2-3-1001")
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(bytes).unwrap();
            let output = child.wait_with_output().unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.success(), bytes == HELPER, "{error}");
            if bytes != HELPER {
                assert!(error.contains("Wrong helper digest"), "{error}");
            }
        }
    }

    #[test]
    fn helper_is_installed_and_replaced_in_place() {
        // Exercise the production file operations with the test account's
        // inherited permissions in a private, disposable directory.
        let dir = tempfile::tempdir().unwrap();
        let (setup, _) = INSTALL.split_once("# Never execute").unwrap();
        let (verify, _) = INSTALL
            .split_once("$folder = $scheduler.GetFolder")
            .unwrap();
        let (_, files) = INSTALL.split_once("$exists = [IO.File]::Exists").unwrap();
        let (files, _) = files.split_once("if (!$existing) {").unwrap();
        let (_, test) = LAUNCH.split_once("function Test-HarborHelper").unwrap();
        let (test, _) = test.split_once("function Start-HarborSnapshot").unwrap();
        let script = format!(
            r#"
{verify}
function Assert-Protected($item) {{ if (!$item.Exists) {{ throw 'Missing item' }} }}
$action.Path = [IO.Path]::Combine($root, 'HarborVss.exe')
$exists = [IO.File]::Exists{files}
function Stop-HarborSnapshot($reason) {{ throw $reason }}
function Test-HarborHelper{test}
$registration = [PSCustomObject]@{{ Definition = $task }}
if (!(Test-HarborHelper $registration)) {{ throw 'Helper rejected' }}
$action.Path = [IO.Path]::Combine($root, 'Unexpected.exe')
try {{
    [void](Test-HarborHelper $registration)
    throw 'Unexpected task action accepted'
}} catch {{
    if ($_.Exception.Message -ne 'Verification') {{ throw }}
    exit 0
}}
"#
        )
        .replace(
            "[Environment]::GetFolderPath('ProgramFiles')",
            "$env:TEST_PROGRAM_FILES",
        )
        .replace(",$fileAcl)", ")")
        .replace(
            "[Security.AccessControl.FileSystemRights]::Write",
            "[IO.FileAccess]::Write",
        );
        assert!(!script.contains("RegisterTaskDefinition"));
        assert!(setup.contains("$action.WorkingDirectory"));
        let root = dir.path().join("Harbor");
        std::fs::create_dir(&root).unwrap();
        let path = root.join("HarborVss.exe");
        for update in [false, true] {
            if update {
                std::fs::write(&path, b"older build").unwrap();
            }
            let mut child = powershell(&script)
                .unwrap()
                .env("TEST_PROGRAM_FILES", dir.path())
                .env("HARBOR_VSS_ACCOUNT", "S-1-5-21-1-2-3-1001")
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(HELPER).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(std::fs::read(&path).unwrap() == HELPER);
            assert_eq!(root.read_dir().unwrap().count(), 1);
        }
    }

    #[test]
    fn first_use_installs_once_and_reuses_task() {
        let (functions, _) = LAUNCH.split_once("\nStart-HarborSnapshot").unwrap();
        let launcher = functions
            .replace("if ($admin -or !$interactive)", "if ($false)")
            .replace("-Verb RunAs", "");
        let mock = r#"
$script:installs = 0
$script:runs = 0
function Install-HarborTask { $script:installs++ }
function Test-HarborHelper($task) { return [bool]$task }
function Find-HarborTask {
    if ($script:installs) {
        $fake = [PSCustomObject]@{ State = 3 }
        Add-Member -InputObject $fake -MemberType ScriptMethod -Name Run -Value { $script:runs++ }
        return $fake
    }
}
Start-HarborSnapshot
Start-HarborSnapshot
[Console]::WriteLine("$script:installs $script:runs")
"#;
        let output = launch("", &(launcher + mock), "")
            .unwrap()
            .wait_with_output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "1 2");
    }

    #[test]
    fn declined_elevation_reports_failure_without_starting_worker() {
        let launcher = LAUNCH
            .replace("if ($admin -or !$interactive)", "if ($false)")
            .replace("-Verb RunAs", "");
        let launcher = launcher.replace(
            "\nStart-HarborSnapshot",
            "\nfunction Find-HarborTask { return $null }\nStart-HarborSnapshot",
        );
        let mock = r#"
function Start-Process($FilePath, $ArgumentList) {
    if ($FilePath -ne $env:HARBOR_VSS_EXE -or $ArgumentList -ne "--install-vss-helper $sid") {
        throw 'Unexpected UAC target or arguments'
    }
    throw 'Declined'
}
"#;
        let launcher = format!("{mock}\n{launcher}");
        let mut shadow = Shadow {
            heartbeat: None,
            helper: Some(launch("C:\\", &launcher, "throw 'unexpected worker'").unwrap()),
            path: PathBuf::new(),
        };
        let error = shadow.ready().unwrap_err().to_string();
        assert!(
            error.contains("administrator privileges")
                && error.contains("approve the Windows prompt")
                && !error.contains("Declined"),
            "{error}"
        );
    }

    #[test]
    fn worker_errors_never_include_powershell_details() {
        let launcher = LAUNCH.replace("if ($admin -or !$interactive)", "if ($true)");
        for (mock, expected) in [
            ("throw 'private details'", CREATE),
            ("@{ ReturnValue = 6 }", snapshot_message("Error Provider 6")),
        ] {
            let worker = WORKER.replacen(
                "try {",
                &format!("function Invoke-CimMethod {{ {mock} }}\ntry {{"),
                1,
            );
            let mut shadow = Shadow {
                heartbeat: None,
                helper: Some(launch("C:\\", &launcher, &worker).unwrap()),
                path: PathBuf::new(),
            };
            assert_eq!(format!("{:#}", shadow.ready().unwrap_err()), expected);
        }
    }

    #[test]
    fn helper_errors_show_only_actionable_messages() {
        for (reply, hint) in [
            ("Error Provider 6\r\n", "Free up disk space"),
            ("Error Provider 9", "Wait for other backups"),
            ("Error Provider 1", "permission"),
            ("Error Disabled", "Enable"),
            (
                "Error Win32_ShadowCopy 0x80041014",
                "check the Volume Shadow Copy service",
            ),
        ] {
            let message = snapshot_message(reply);
            assert!(message.contains(hint), "{message}");
            assert!(!message.contains(reply.trim()));
        }
    }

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
        assert!(volume_name(&mount).unwrap().starts_with(r"\\?\Volume{"));
        assert_eq!(
            PathBuf::from(mount).join(rel).canonicalize().unwrap(),
            canonical
        );
    }
}
