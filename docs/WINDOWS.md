# Windows operations

[Start here](../README.md) · [User guide](GUIDE.md) · [Settings](OPTIONS.md) · [Validation](VALIDATION.md)

## Runtime and profiles

Use Windows 10 or 11 x64 with the [WebView2 Runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution) for the desktop. The CLI and scheduler can run without the UI. Normal local jobs require read access to the source and modify access to the destination and profile. Some options require additional privileges. Use the minimum rights that work.

The first **Harbor.exe** in a Windows session opens the desktop. Additional launches, even from a different folder or with a different `--home`, bring that window forward. To change desktop profiles, choose **Quit Harbor** first, then launch with the desired profile. CLI commands and the service select their own profiles independently.

Harbor selects a state directory in this order.

1. An explicit `--home DIRECTORY` argument. For the desktop, supply it first.
2. The `HARBOR_HOME` environment variable.
3. A sibling `HarborData` folder if it contains `config.toml`.
4. `%LOCALAPPDATA%\Harbor` on Windows.

In the desktop, **Preferences → General → Configuration** shows the active file. Ordinary drive and network paths appear as `C:\Folder\config.toml` and `\\server\share\Folder\config.toml`. Harbor keeps the extended spelling for special devices, [reserved Windows names](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file#naming-conventions) and names ending in spaces or periods. Harbor uses the original path for file access.

Use `.\harborctl.exe config` to see the file for the CLI profile. To prepare a portable profile in a writable installation folder, run `.\harborctl.exe --home "$PWD\HarborData" config` once. Subsequent launches alongside that directory discover the profile. The portable profile includes a WebView2 cache when you use the desktop. Keep it on a trusted local drive with file locking, separate from the source and destination. Do not synchronize live database files over a share or a cloud client.

**Preferences → Export settings and jobs** saves the TOML configuration. It includes paths, script arguments, email addresses and credential target names. To preserve baselines, ownership, proof for old versions and run history as well, first quit all processes using the profile, including a service if present, then take a consistent copy of the profile. Save a separate copy of the destination including `.harbor-data`. For migration, use `harborctl validate FILE` on a complete configuration, check the resolved paths under the new account, and preview before resuming scheduled work.

A profile is trusted input. A person able to modify it can configure commands, change selected folders or turn on permanent deletion. Protect both profile and executable folders. Run only trusted binaries. Avoid roots with untrusted concurrent writers. Path checks and identity checks reduce accidental mistakes but cannot exclude all hostile filesystem races or every network alias.

## Removable drives and shares

**Devices** lets you pin each endpoint by volume serial. List available volumes with `.\harborctl.exe volumes`. When letter tracking is enabled Harbor can locate a pinned volume after its letter changes. A serial alone is not proof of device identity. Use a distinctive endpoint marker as well, especially with cloned disks.

The scheduler periodically probes availability. Use **On connection** or the reconnect option on an existing schedule. Allow time for a removable disk to mount and unlock. Device ejection requests safe removal of the device, which can affect multiple partitions. Media ejection asks a supporting drive to release its medium. Both require a configured volume pin. Leave ejection off if any other job or application uses this hardware. A busy device or unsupported driver can refuse the request. Inspect the log and Windows’ status before unplugging.

For network access, enter a UNC path such as `\\fileserver\archive\Documents`. Leave the credential setting blank to use the current Windows account. For explicit credentials, create a **Generic Credential** for the running account in Windows Credential Manager, for example with target name `Harbor-Archive`, domain-qualified username and password. Enter only the target name in Harbor. The engine requests a temporary connection. If Windows reports conflicting credentials, review the existing sessions for that server. Harbor does not forcibly disconnect unrelated sessions.

Use the Samba option for shares that round timestamps or lack Windows attributes. It relaxes timestamp comparisons and selected metadata handling. Test timestamp precision, replacement behavior, access rights and stream support on the actual server. Full hashing is useful when network file identities are unreliable. A service may have a different identity, mapped drives and credential store than the interactive session.

## Locked files, metadata and power

Shadow copying is off by default. Starting Harbor at sign-in does not request administrator access. The first interactive job that needs VSS asks for approval to install a helper and register an on-demand task for the requesting account. This can happen at sign-in for a job configured to run then. The task persists across restarts. Installing a different helper build requires approval again. Setup creates the task only when it is missing and leaves existing registrations unchanged.

The Windows build embeds the compiled helper. Setup verifies its SHA-256 digest and installs it in `Program Files\Harbor\HarborVss.exe` with administrator-controlled permissions. Harbor checks the task action and digest before starting it. When the build changes, approved setup verifies the new file beside the existing helper and replaces it atomically. The task runs only the native helper as SYSTEM. Before accepting requests it removes token privileges other than backup and traversal. It has no automatic triggers. No credentials are stored. Windows PowerShell handles setup and the unelevated task request. Already elevated and noninteractive callers use the CIM provider directly under their existing account.

Any local process running as the approved user can request a local volume snapshot. The helper accepts one binary volume GUID, followed by renewal or release signals. It accepts no script, file path, or existing snapshot ID. It serves one snapshot at a time per account. Harbor renews every 30 seconds. The helper releases its own snapshot on disconnect, after two minutes without renewal, or after 48 hours. Task Scheduler has a 49-hour emergency limit. Avoid overlapping VSS jobs for one account. An unavailable or busy helper causes **Use when available** to log a warning and read live files. **Required** stops the job. A forced process kill can leave an orphaned snapshot. Check the Windows VSS inventory before manual cleanup.

To revoke access, wait for backups to finish and delete the matching **Harbor-VSS-v1-<account SID>** task from Task Scheduler Library as an administrator. Use `whoami /user` to identify the SID. The uninstaller removes the current account’s task even when you keep profile data or uninstall silently. If the task exists, Windows may request administrator approval. If you decline approval or cleanup fails, you can retry, continue anyway or cancel the uninstall. Continuing may leave the VSS task registered. With message boxes suppressed, cleanup failure cancels the uninstall. Other accounts’ tasks and the shared helper in Program Files remain in place. After task removal, the next interactive VSS job will request approval again.

For signed Windows builds, set `HARBOR_VSS_SIGN_CERT` to the certificate thumbprint in the build account's personal certificate store and make Windows SDK `signtool.exe` available on PATH. The build signs the helper with SHA-256 and verifies it before embedding. Without this setting, the helper is unsigned. Sign the distributed Harbor applications separately.

This is a crash-consistent volume view. For databases and other applications with coordinated [VSS writers](https://learn.microsoft.com/en-us/windows/win32/vss/overview-of-processing-a-backup-under-vss), use their supported export or application-aware backup process. A snapshot does not make a multi-volume application consistent. Preview scans the live tree. Source-free copy checking uses no snapshot.

Optional NTFS metadata copying covers discretionary access lists and named data streams. Test with disposable files under the running account before enabling. The application does not promise owner, audit policy, arbitrary reparse payload, encryption policy or every filesystem-specific attribute. A copied access list may restrict the account reading the backup. Recreated links may depend on unavailable paths.

During a backup the worker can request that Windows stay awake and register a [shutdown block reason](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-shutdownblockreasoncreate). These are best-effort requests. A forced shutdown, a different desktop session, administrative policy or power loss can interrupt the job. The affinity field accepts a nonzero hexadecimal mask for worker threads. Leave it blank for normal OS scheduling.

## Optional background service

For normal use, keep the tray app open or run `.\harborctl.exe watch` until Ctrl+C. The service is for unattended operation. Installation registers the **current absolute path** to `harborctl.exe` and a profile path. Place the binaries in a permanent administrator-controlled folder before installation. Use a separate local state directory. Give **NT AUTHORITY\LocalService** read and execute rights on the program, read on source files, and appropriate modify rights on the profile and destination. Keep untrusted users from modifying the profile or command executables. Harbor does not alter those permissions.

Run the following from an elevated PowerShell in the trusted binary folder only when you intend to register an automatic service. Use a profile with reviewed jobs. Installation and startup are separate.

```powershell
.\harborctl.exe --home 'C:\ProgramData\Harbor' config
.\harborctl.exe --home 'C:\ProgramData\Harbor' validate
.\harborctl.exe --home 'C:\ProgramData\Harbor' service install
.\harborctl.exe service start
.\harborctl.exe service status
```

The Windows service name is `HarborBackup`. The default [LocalService account](https://learn.microsoft.com/en-us/windows/win32/services/localservice-account) has limited privileges and does not inherit the signed-in user’s network identity. Check the account’s access and credentials separately. Do not rely on mapped letters, interactive prompts, a user’s secret store or elevated VSS access. A service restart is required after moving or replacing a running binary.

Use `.\Harbor.exe --home 'C:\ProgramData\Harbor'` or the identical CLI profile to manage shared settings where authorized. A profile admits a single scheduling leader. Start the service first if it should own automatic execution. Other processes can view shared logs, edit configuration and issue control requests. An explicit **Run now** or `harborctl run` executes under the caller and can differ from service execution. Check a scheduled result with the desktop closed.

To remove the service, first run `.\harborctl.exe service stop`. Use `.\harborctl.exe service status` until the state is `Stopped`. Then run `.\harborctl.exe service uninstall`. This leaves settings and backup files intact.

## Commands and email

In **Automation**, enter the program path on the first line and one argument per subsequent line. In TOML use arrays. Choose trusted absolute paths with protected parent directories. Do not put passwords in command arguments or configuration. Commands execute with the worker’s privileges, without an implicit shell. Use a script interpreter explicitly if appropriate. No interactive console is provided.

```toml
[execution]
before = ['C:\Tools\PrepareExport.exe', '--all']
after = ['C:\Tools\RecordResult.exe']
after_failure = true
require_hook_success = true
hook_timeout_secs = 300
```

Hooks receive `HARBOR_SOURCE`, `HARBOR_DESTINATION`, `HARBOR_JOB`, `HARBOR_ID` and `HARBOR_STAGE`. Stage values are `before`, `after` and `failed`. The pre-command runs before scanning. A post-command failure can change the reported outcome after files are committed. The failure hook applies to failures inside backup work, excluding cancellation and errors before setup. A timeout stops the directly launched child. Its descendants may outlive it. Preview and either verification mode skip hooks.

Configure **Preferences → Email reports** with the SMTP hostname, port, sender, recipient list and a Generic Credential target if authentication is required. Choose STARTTLS, normally port 587, or implicit TLS, normally port 465. Save, then opt each job into reports under **Automation**. The policy defaults to `never`. Set `email_verify` to false to omit explicit checks. The report includes the run ID and labels planned operations separately from completed copies. Delivery errors appear in the log. Reports can contain job names, paths and error messages. Only send to approved recipients. Preview never sends email.

## Updates

**Preferences → Updates → Check now** and `harborctl check-update` use [the latest published GitHub release](https://api.github.com/repos/Stephano1221/Harbor/releases/latest) by default. A blank URL also uses this default. The `stable` channel excludes drafts and prereleases. Startup checks are opt-in.

GitHub releases provide standalone executables. The desktop selects Harbor and the CLI selects harborctl for the current platform. Release tags and executable filenames use a leading `v`, as in `v1.2.3` and `Harbor-v1.2.3-windows-x64.exe`. Harbor also recognizes older releases without the prefix. It checks the file format, size and GitHub SHA-256 digest before saving. If no matching download has a digest, Harbor shows the release page.

Choose **Download and verify** or run `harborctl check-update --download-to 'C:\Downloads'` or a suitable folder.

Before replacing files, let active work finish, quit Harbor, stop any Harbor service and back up your profile. Use File Explorer to copy the verified executable into the installation folder, keeping the existing filename (`Harbor.exe` or `harborctl.exe`) so shortcuts and services keep working. Harbor never runs downloaded updates.

### Private update manifests

Set **Preferences → Updates** to a trusted HTTPS JSON manifest or an absolute, access-controlled local file. Choose the channel name. Each channel requires a shared semantic version and two executable entries, `harbor` for the desktop and `harborctl` for the CLI. Use a separate manifest or channel for each target platform.

```json
{
  "channels": {
    "stable": {
      "version": "1.2.3",
      "notes": "Example release",
      "harbor": {
        "url": "https://updates.example.org/Harbor-v1.2.3-windows-x64.exe",
        "blake3": "<BLAKE3 digest of Harbor.exe>"
      },
      "harborctl": {
        "url": "https://updates.example.org/harborctl-v1.2.3-windows-x64.exe",
        "blake3": "<BLAKE3 digest of harborctl.exe>"
      }
    }
  }
}
```

Replace each placeholder with the 64-character digest from `.\harborctl.exe hash FILE` for that executable. Omit an entry’s `blake3` field for notification only. Both URLs must use HTTPS. The updater checks the executable header, size and digest before saving a new file. Limits are 1 MiB per manifest and 256 MiB per executable. Protect the manifest because anyone who can change it can also replace its digests.
