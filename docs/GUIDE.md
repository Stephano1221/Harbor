# Using Harbor

[Start here](../README.md) · [All settings and defaults](OPTIONS.md) · [Windows operations](WINDOWS.md)

## Appearance

Use the **Light** and **Dark** buttons below **Preferences** in the sidebar. Dark is the default for a new profile or a profile that has no saved choice. Changing themes takes effect immediately and leaves drafts and schedules alone. Use Tab and Space or Enter to select a theme with the keyboard. Windows controls the appearance of system dialogs, including the folder picker.

Harbor saves your choice in `preferences.toml` in the desktop profile. Backup settings exports exclude this file.

```toml
[appearance]
theme = "dark" # "dark" or "light"
```

## Keyboard and notification area

With Harbor in front, press **Ctrl+N** on any page to open **New backup**. You can type the name immediately. The shortcut is local to Harbor and leaves an open dialog alone. **Escape** dismisses the topmost dialog. Closing an editor discards unsaved changes.

Open **Harbor.exe** again to bring your current window forward, even if it is hidden or minimized. This preserves the current profile, page and any unfinished edits. You can also left-click the sailboat in the Windows notification area. Right-click for **Open Harbor**, **Pause or resume scheduling**, or **Quit Harbor**. Pausing scheduling stops new automatic launches. A transfer already in progress can continue.

In **Preferences**, **Save changes** and **Reset** stay disabled until you edit a setting. They apply across all three tabs. Undoing every edit disables both buttons again. If a number is incomplete or too large to read, a warning marks the affected tab. Correct the field to save, or use **Reset** to restore all saved preferences.

Under **Preferences → General → Desktop**, change **Keep Harbor running in the tray when the window closes**, then click **Save changes**. The checkbox alone leaves the previous behavior in effect.

- **On** (default) — Clicking **X** or pressing **Alt+F4** hides the window. Harbor keeps scheduling jobs.
- **Off** — Clicking **X** or pressing **Alt+F4** exits the desktop and stops its scheduler. Finish any backups first. A separate service or console scheduler can keep running.

To exit explicitly, choose **Quit Harbor** from the tray or Preferences. With active or starting jobs, Harbor shows a confirmation. **Stay open** returns to your work, including any open job editor. **Quit now** can interrupt work started by this desktop instance.

## Plan a job

A job sends selected contents of **one source folder** to **one destination folder**. It never merges edits back into the source. Use a dedicated destination per job. Include a job-specific directory even when backing up to a drive root. Avoid aliases to the same data, especially two different shares of the same disk.

1. Open **New backup** or press **Ctrl+N**. Select the folders or enter absolute paths. The source must exist for preview and backup. The engine can create the destination during backup if its volume is available.
2. Choose **Schedule**. Select **Manual** for a supervised first run. A job with the desktop default **On change** starts automatically after save and startup delays.
3. Set **File selection**, **Copy settings**, **Versions** and **Safeguards**. Use **Devices** for volume pins or shares. Use **Automation** for scripts, reporting, logs and CPU settings.
4. Choose **Preview** in the editor. Check every unexpected update, removal and conflict. Preview does not edit either tree, save a draft as a job, run hooks, create a volume snapshot, eject a device or send a report. It can contact configured shares, read or hash data, and write logs and the latest plan to the local profile.
5. Save, then open the job. **Run now** always resolves and scans again. A successful preview does not freeze the source, reserve space or prove write access. **Latest plan** describes the most recent operation that built a plan. **Run history** records what happened. **Activity** covers all jobs.

An error badge on the backup opens the log through **View log**. Inspect errors in the affected phase, including paths and retry messages. A warning can mean a newer copy was preserved, a snapshot was unavailable, or an optional operation failed. Treat a warning as a reason to inspect the run.

## Schedule work

| Trigger | Behavior |
| --- | --- |
| Manual | Run explicitly. Manual jobs ignore automatic triggers and quiet periods. |
| On change | Initial scan, recursive change notifications, a quiet delay of 5 seconds and a maximum delay of 120 seconds by default. A periodic full rescan, normally hourly, catches missed notifications. |
| Interval | Run at a specified interval in seconds. Offline periods, quiet hours, queue limits and delays can postpone the next start. |
| Scheduled | One or more local 24-hour times such as `08:30` and `18:00`. Catch-up can cover an earlier missed time on the same day. |
| On connection | Run when an endpoint becomes available after being unavailable. Combine with the startup option to cover devices already attached. |

Weekdays use Monday = 1 through Sunday = 7. Quiet periods include the start and exclude the end. `22:00` to `06:30` crosses midnight. The engine can wait after startup, system boot, wake or reconnection and while on battery. A reachability probe checks devices and shares in the background. Event notification availability and latency depend on the filesystem.

Jobs in the same nonempty queue serialize. New jobs share `default`. Give jobs different queue names to allow overlap up to **Preferences**’ concurrent-job limit, initially 2. Higher priority orders pending work. Same-job and conflicting path checks still apply. A busy direct request can fail with an explanation. The scheduler can revisit pending work.

**Pause scheduling** blocks new automatic starts. Use the running job’s **Pause**, **Resume** and **Cancel** for a transfer already in progress. These are cooperative controls. A blocking OS call may need to return first. Cancellation leaves already published files in place. An eligible partial file can be reused on the next run.

## Select files

Enter one rule per line. Patterns are case insensitive by default. `*.tmp` matches leaf names at any depth. `Reports/*.pdf` matches direct children under Reports. `Reports/**/*.pdf` includes nested folders. Use `/` for separators. Exclude a directory by name to prune its descendants. Exclusions take precedence. An empty include list includes all eligible files. An empty directory can still appear when copying empty folders is enabled.

Filter by size, age, depth or Windows attributes. Offline placeholders are skipped by default. Make cloud files available locally first if their contents must be backed up. The root-level protected system folders and Harbor’s reserved `.harbor-data` storage are excluded by default. Never store personal files inside that reserved folder. Names that collide under case folding, ambiguous path components and unrepresentable names can stop a run.

**Links** defaults to skipping. Copying a supported link recreates its target text, which can still point to the original location. Following a link copies the referenced contents only within the source. Same-volume checking is on by default. Keep skipping enabled for unfamiliar trees. Windows can require developer mode or privileges to create symbolic links.

## Select safeguards

- Start with **Keep**. If a source path disappears, its destination stays. **Archive** moves eligible vanished files into history. **Delete** permanently removes them. New jobs leave untracked destination files alone. Enabling `remove_untracked` extends cleanup to unrelated files. Empty-directory cleanup is separate.
- **Preserve newer** and read-only protection are on by default. They can stop an expected repair. A forced update requests rewrites even for equal files. Review the preview before disabling protections. With `protect_modified` enabled, permanent cleanup requires matching evidence for previously backed-up files and links. Harbor rereads file contents before deletion. Missing evidence, such as a prior size-and-time-only backup, leaves the file in place with a warning. Select **Archive** if you want to keep a recoverable version. An existing file at the same path as a selected source can be updated even if it was never owned by this job.
- The default empty-source guard, 25% and 1,000-file removal limits, and 64 MiB free-space reserve reduce surprises. The space estimate cannot anticipate every filesystem allocation or concurrent write. Configure additional limits for total removal bytes, replacement count and planned copy bytes. Do not loosen a threshold until you have checked why it fired.
- A marker, also called a canary, is an existing regular file relative to an endpoint root. Set its expected BLAKE3 hash to detect changed contents as well as disappearance. Keep the marker constant, outside normally changing data. For a destination marker, create the destination and marker first and exclude that name from normal processing. Use **Safeguards** or `harborctl hash`. A blocked source pattern such as `*.locked` can stop a backup before writing. These checks do not replace offline recovery copies.

## Choose performance and fidelity

**Indexed hashes** is the default. The scanner reuses digests only with matching file identity and change metadata within the configured lifetime. **Full hashes** rereads both sides. **Size and time** can miss equal-length edits with matching timestamps and does not supply the full recorded digest set for a copy check. Keep hash comparison for important files.

Large updated files can reuse matching blocks from an existing destination. On supported storage the engine tries block cloning. Otherwise it can read unchanged blocks from the destination into staging, or reuse an optional retained basis. This can still require a full scan and a full staged file. In particular, reused bytes do not guarantee an equivalent reduction in network traffic. Resume validates partial content before reuse. Alternate stream copying disables partial resume.

The `transfer.retries` setting covers temporary sharing conflicts and network interruptions during scanning, offline checks and file copies. Initial and maximum delays are in milliseconds. The delay doubles after a failed attempt up to the configured maximum. A persistent scan error stops the run before transfer or cleanup. Scheduled job retries have a separate delay in seconds.

Automatic I/O presets select the worker count and buffer size for the pair of endpoints. Select **Custom** for at least one endpoint to apply `workers` and `buffer_kib`. Read and write limits are per job, shared across its workers. Read limits cover payload hashing, comparison and verification. Write limits govern staged contents. Metadata, filesystem operations, version copies and restores can generate additional I/O.

Modification time, creation time, basic attributes and directory metadata are enabled by default. Access times, NTFS discretionary ACLs and alternate data streams are optional. Test support on both filesystems. There is no complete Windows system-state, boot image or application database restore.

## Verify and recover

| Operation | What it tests | What it changes |
| --- | --- | --- |
| Verify writes | Rereads staged content against the source digest before publication | Stops publication on a mismatch |
| Verify after backup | Fresh comparison after the copy phase, before the new baseline is recorded | Can fail the run after files have been published |
| Verify | Fresh hashes against the source as it exists now, with the job’s selection and cleanup policy | Records a report and comparison plan. No repair |
| Check copy | Recorded files at the destination against hashes from the most recent committed backup for that job and destination | Records a report. No live source, repair or search for extras |

A preview or live verification does not replace the backup baseline. Preserved or conflicted files may lack proof. Read the warnings and verified count. Use **Check copy** after reconnecting an older backup. Use **Verify** when the original is available and you want to compare against current contents. A difference after a source edit is normal in the second case.

**If damage is suspected**, pause automatic starts, inspect the log and preserve any independent copies before running another backup. A new backup can change the stored baseline. Check which side is trustworthy. Recover to a separate folder first.

**Current files** can be copied out of the destination directly. **Older files** are under `.harbor-data\<job UUID>\history\<time and run UUID>\<relative path>`. Select **Versions**, find the file, and restore to an existing, independent folder. Harbor recreates its relative path and refuses to overwrite a file. Use the exact version key as listed, including capitalization and forward slashes. A stored record lets Harbor check the archived data and the staged recovery before saving a regular file. A changed key from a known run is refused. Inspect symbolic-link targets before opening them.

If you lost the original profile, load the original job ID with the CLI import command. **No integrity record** means Harbor can only compare the recovered data with the archive as it exists today. The desktop asks before proceeding. The CLI requires `restore JOB KEY FOLDER --allow-unrecorded`. This option cannot override a known mismatch. Retention leaves unrecorded versions alone.

By default, replacing a file retains its previous version. Age and count limits both default to unlimited. Set limits under **Versions** as appropriate for available space. A minimum version count protects recent copies from age pruning. Retention can permanently discard older versions. Plan for previous versions, partials and any retained basis when sizing the drive. Version history is per file, without whole-tree point-in-time rollback.

Removing a job stops scheduling and deletes its local index, including cached hashes, the latest plan and file ownership records. Source files, backups, saved versions and run history remain. A recreated job gets a new ID and starts with an empty index. Importing the original ID cannot restore a deleted index.

Use **Export job** on its details page for a standalone TOML file. **Preferences → Export settings and jobs** writes the entire saved configuration. Export to a separate folder outside the profile.

**Backups → Import job** accepts either export. Choose one job from a multi-job file. The desktop opens it in the editor with a new ID and automatic execution disabled. Global preferences and existing jobs are left alone. Review paths, scripts, devices, mail and removal settings before saving or running. CLI `import` accepts a standalone job, preserves its ID, replaces a matching job and honors the file’s enabled state.

## Advanced editor

**Advanced** shows the entire options document. Change values inside the existing sections. Pasting a shortened document resets omitted settings to defaults. The search below the editor filters the help text without changing the job. Harbor checks the TOML when you switch tabs, preview or save.

**Reset edits** becomes available when you change the text. It restores the options as they were when you entered **Advanced**, even after a preview or a validation error. Other edits, such as a new name or destination, stay in the draft.

**Save backup** or **Save changes** applies to the whole job. It stays disabled until something changes. If you reset the text and the button stays enabled, check the other tabs for edits. Imported and duplicated jobs start as unsaved drafts.

```toml
[schedule]
trigger = "daily"
times = ["09:00", "18:30"]
weekdays = [1, 2, 3, 4, 5]
quiet_start = "22:00"
quiet_end = "06:00"

[scan]
exclude = ["*.tmp", "~$*", "Cache/**"]

[plan]
removal = "archive"
version_days = 90
versions_per_file = 12
minimum_versions = 2

[transfer]
verify_writes = true
verify_after = true
limit_kib_s = 8192
```

In a standalone job file use `[options.schedule]`, etc. In `config.toml` the same section is `[jobs.options.schedule]` after `[[jobs]]`. Global settings go in `[preferences]` and `[preferences.mail]`. Job definitions require a UUID, name, source, destination and enabled flag. Generate a valid example with `harborctl template`.

| Setting | Accepted strings |
| --- | --- |
| `schedule.trigger` | `manual`, `realtime`, `interval`, `daily`, `connect` |
| `scan.links` | `skip`, `preserve`, `follow` |
| `plan.comparison` | `metadata`, `cached`, `hash` |
| `plan.removal` | `keep`, `archive`, `delete` |
| `transfer.snapshot` | `off`, `prefer`, `require` |
| Either device’s `profile` | `auto`, `solid_state`, `disk`, `network`, `removable`, `custom` |
| Either device’s `eject` | `never`, `device`, `media` |
| `logging.email` | `never`, `failure`, `issues`, `always` |
| `preferences.mail.transport` | `start_tls`, `tls` |

Use literal single-quoted TOML paths such as `'E:\Backups\${computer}\${job}'`. Supported variables are `${date}` (YYYY-MM-DD), `${year}`, `${month}`, `${day}`, `${weekday}` (1–7), `${hour}`, `${minute}`, `${job}`, `${id}`, `${computer}` and `${env:NAME}`. Expansion uses the running account’s environment and local time. Date-based roots create separate destination trees. Versions, checks and trimming refer to the resolved destination. Retain the original paths for older copies.

## PowerShell examples

Run from the extracted folder. This example assumes `C:\Data` is test input and `E:\Backups\Documents` is a dedicated destination. Adjust both before use. The CLI creates manual jobs unless a schedule flag is supplied.

```powershell
.\harborctl.exe add Documents 'C:\Data' 'E:\Backups\Documents' --exclude '*.tmp'
.\harborctl.exe preview Documents
.\harborctl.exe plan Documents --limit 50
.\harborctl.exe run Documents
.\harborctl.exe verify Documents
.\harborctl.exe audit Documents
.\harborctl.exe --json history Documents --limit 5
.\harborctl.exe history --kind issues --filter Doc --limit 20
.\harborctl.exe versions Documents --filter 'report'
```

For a restore, copy the exact key returned by `versions` and use an existing folder. For example, once you have selected a version in PowerShell 7, run `.\harborctl.exe restore Documents $version.key 'D:\Recovery'` where `$version` is that entry from `.\harborctl.exe --json versions Documents | ConvertFrom-Json`.

- `add` accepts one of `--on-change`, `--on-connect`, `--every 3600` or `--daily 09:00,18:00`. Use `watch` to keep a foreground scheduler running.
- `list` and `show NAME` inspect jobs. `validate [FILE]` checks a complete profile. `options --markdown` prints the settings reference. Names or UUIDs select jobs.
- `status` lists active jobs. `pause NAME`, `resume NAME` and `cancel NAME` control active jobs across processes in the profile. `suspend` and `continue` control automatic scheduling profile-wide.
- `history` lists run IDs. Use `--kind all`, `backup`, `preview`, `verification` or `issues` and `--filter TEXT` to search historical job names. Filters apply before paging. The optional positional job name selects a currently configured job by ID. `log RUN_UUID --errors` selects errors from a run. Use `--limit` and `--offset` for paging. `--json` gives structured output on queries and runs. Failed and cancelled runs have nonzero exit codes. Warnings return success, so inspect `outcome` for strict automation.
- `--help` and `COMMAND --help` list arguments. [Windows operations](WINDOWS.md) covers service installation, credentials, scripts and opt-in updates.
