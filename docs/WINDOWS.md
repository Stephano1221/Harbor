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

Shadow copying is off by default. On a supported local volume select **Use when available** to accept a logged fallback to a live scan, or **Required** to stop if a snapshot cannot be created. It uses the installed Windows PowerShell CIM provider with `Win32_ShadowCopy` and a client-accessible snapshot. It requires suitable VSS permissions, typically elevation, and free shadow storage. A forced process kill can leave an orphaned snapshot. Check the Windows VSS inventory before any manual cleanup.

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

## Updates for managed deployments

No public update service or automatic installation is configured. To operate a private feed, set **Preferences → Updates** to a trusted HTTPS JSON manifest or an absolute, access-controlled local file. Enter the channel name. Automatic startup checks are opt-in. Each channel specifies one semantic version and one HTTPS URL.

```json
{
  "channels": {
    "stable": {
      "version": "0.1.0",
      "url": "https://updates.example.org/Harbor-0.1.0-windows-x64.zip",
      "notes": "Example release"
    }
  }
}
```

This example is for notification only. To enable downloads, add `"blake3"` to the release object with the real 64-character digest from `.\harborctl.exe hash PACKAGE.zip`. Use `.\harborctl.exe check-update` to check. Use `.\harborctl.exe check-update --download-to 'D:\Downloads'` to fetch a newer ZIP into an existing folder. In the desktop, choose **Check now** and **Download and verify** for a release that includes a digest. Both interfaces check the ZIP signature bytes, size and hash before saving to a new name. Limits are 1 MiB per manifest and 256 MiB per package. A digest supplied by the feed cannot protect against a compromised feed. Independently establish trust in the publisher before extracting or running software.

For an upgrade, stop active work, quit the app and stop any service, back up the profile, then extract the reviewed binaries to a trusted location. Keep the service path stable. Validate and test the updated version against sample folders before automatic use. Harbor does not execute downloaded updates, sign packages, operate a vendor update channel or promise future releases.
