# Settings reference

Harbor 0.1.0 has 137 per-job settings. This file comes from `harborctl options --markdown` and the engine’s defaults.

In the Advanced editor use section names such as `[scan]`. In an exported job use `[options.scan]`. In the main config use `[jobs.options.scan]` below the corresponding `[[jobs]]`. Global settings belong under `[preferences]` and `[preferences.mail]`. See the [guide](GUIDE.md) for examples and enum values.

New jobs in the desktop editor start with `trigger = "realtime"`. The CLI template defaults to `"manual"`. File sizes use binary units, with 1 KiB equal to 1,024 bytes and 1 MiB equal to 1,048,576 bytes. A zero value has the meaning listed for its setting.

## `source_device`

| Key | Default | Meaning |
| --- | --- | --- |
| `volume` | `""` | Pin this endpoint to a volume serial, even if its drive letter changes. |
| `track_letter` | `true` | Reassign the drive letter automatically when a pinned volume moves. |
| `credential` | `""` | Generic Windows Credential Manager target for a UNC share. |
| `profile` | `"auto"` | Local I/O preset or network preset for the slower side of a transfer. |
| `tolerance_ms` | `0` | Time tolerance in milliseconds. Zero selects automatic discovery. |
| `samba` | `false` | Allow for SMB servers that round times or drop Windows-only attributes. |
| `marker` | `""` | Require this file, relative to the root, before starting. |
| `marker_hash` | `""` | Optional expected BLAKE3 digest of the marker file. |
| `eject` | `"never"` | Eject a local removable volume after a successful backup. |

## `destination_device`

| Key | Default | Meaning |
| --- | --- | --- |
| `volume` | `""` | Pin this endpoint to a volume serial, even if its drive letter changes. |
| `track_letter` | `true` | Reassign the drive letter automatically when a pinned volume moves. |
| `credential` | `""` | Generic Windows Credential Manager target for a UNC share. |
| `profile` | `"auto"` | Local I/O preset or network preset for the slower side of a transfer. |
| `tolerance_ms` | `0` | Time tolerance in milliseconds. Zero selects automatic discovery. |
| `samba` | `false` | Allow for SMB servers that round times or drop Windows-only attributes. |
| `marker` | `""` | Require this file, relative to the root, before starting. |
| `marker_hash` | `""` | Optional expected BLAKE3 digest of the marker file. |
| `eject` | `"never"` | Eject a local removable volume after a successful backup. |

## `schedule`

| Key | Default | Meaning |
| --- | --- | --- |
| `trigger` | `"manual"` | manual, realtime, interval, daily or connect. |
| `interval_secs` | `3600` | Minimum seconds between interval runs. |
| `times` | `["09:00"]` | Local clock times, in HH:MM format, for a daily schedule. |
| `weekdays` | `[1,2,3,4,5,6,7]` | Allowed ISO days of the week, Monday is 1. |
| `quiet_start` | `""` | Start of the quiet period in local HH:MM, inclusive. |
| `quiet_end` | `""` | End of the quiet period in local HH:MM, exclusive. Can wrap midnight. |
| `debounce_secs` | `5` | Wait for changes to settle before launching a real-time run. |
| `max_delay_secs` | `120` | Run despite continuous changes after this many seconds. |
| `rescan_secs` | `3600` | Safety rescan interval for missed or unavailable change notifications. |
| `settle_secs` | `5` | Delay after plugging in a disk or reconnecting to a share. |
| `boot_delay_secs` | `60` | Delay automatic backups after system boot. |
| `resume_delay_secs` | `30` | Delay automatic backups after the machine wakes. |
| `start_delay_secs` | `5` | Delay on starting the scheduler. |
| `run_at_start` | `false` | Queue a backup at scheduler startup as well as on trigger. |
| `catch_up` | `true` | Run once after missing a scheduled time earlier today. |
| `on_reconnect` | `false` | Run on a transition from unreachable to reachable, in addition to the trigger. |
| `require_ac` | `false` | Skip automatic runs while the computer is on battery power. |
| `retry_secs` | `300` | Retry failed automatic runs after this many seconds, zero disables. |
| `retries` | `3` | Consecutive automatic retries before waiting for a new trigger. |
| `queue` | `"default"` | Non-empty queues run their jobs serially. Separate queues can overlap. |
| `priority` | `0` | Higher priorities are selected first within pending work. |

## `scan`

| Key | Default | Meaning |
| --- | --- | --- |
| `include` | `[]` | Ordered allow patterns. If present, at least one must match. |
| `exclude` | `[]` | Exclude paths or leaf names. Use / as the separator and ** for any depth. |
| `skip_system_folders` | `true` | Exclude Windows protected system folders at the root. |
| `skip_hidden` | `false` | Ignore hidden files and folders. |
| `skip_system` | `false` | Ignore files and folders marked as system. |
| `skip_temporary` | `false` | Ignore files marked as temporary. |
| `skip_offline` | `true` | Skip offline files and placeholders that could trigger a download. |
| `case_sensitive_rules` | `false` | Match globs with case sensitivity. |
| `max_depth` | `0` | Recurse this many levels, zero is unlimited. |
| `min_bytes` | `0` | Minimum included file size in bytes. |
| `max_bytes` | `0` | Maximum included file size in bytes, zero is unlimited. |
| `min_age_secs` | `0` | Omit files modified more recently than this many seconds ago. |
| `max_age_days` | `0` | Omit files older than this many days, zero is unlimited. |
| `empty_dirs` | `true` | Recreate empty folders even if no matching files are inside them. |
| `links` | `"skip"` | skip, preserve, or follow. Only follow targets within the source root. |
| `same_volume` | `true` | Resolve symlink targets only within the same volume when following. |
| `threads` | `4` | Maximum directory traversal workers per tree. |
| `parallel_roots` | `true` | Scan source and destination at the same time. |
| `buffer_entries` | `2048` | Maximum open enumeration buffers waiting for the disk index. |
| `cache` | `true` | Reuse stored file hashes if all identity, size and time fields match. |
| `cache_days` | `30` | Expire a cached digest after this many days, zero means no expiration. |
| `prune_cache` | `true` | Reclaim absent records in the persistent index after each good backup. |

## `plan`

| Key | Default | Meaning |
| --- | --- | --- |
| `comparison` | `"cached"` | metadata, cached or hash. Hash always reads both copies. |
| `force` | `false` | Force rewriting files even when they compare equal. |
| `detect_moves` | `true` | Match removed files to new paths using a content hash. |
| `move_min_bytes` | `1` | Minimum size in bytes for rename matching. |
| `removal` | `"keep"` | What to do with vanished source files. keep, archive or delete. |
| `remove_untracked` | `false` | Include files never backed up by this job when removing extras. |
| `remove_empty_dirs` | `false` | Remove empty destination directories as well as files. |
| `version_updates` | `true` | Keep a version of each replaced destination file. |
| `versions_per_file` | `0` | Maximum versions per path. Zero disables count-based trimming. |
| `version_days` | `0` | Expire versions after this many days. Zero keeps all ages. |
| `minimum_versions` | `1` | Retain at least this many versions per path regardless of age. |
| `dst_hour_skew` | `false` | Treat a whole-hour timestamp shift as equal when sizes also match. |
| `refresh_metadata` | `true` | Repair metadata when file bytes match. |

## `transfer`

| Key | Default | Meaning |
| --- | --- | --- |
| `workers` | `3` | Number of simultaneous file transfers for the custom profile. |
| `buffer_kib` | `1024` | Read and write buffer size in KiB for the custom profile. |
| `delta` | `true` | Copy changed blocks in large updated files. |
| `delta_min_mib` | `16` | Use delta copying at and above this size in MiB. |
| `block_kib` | `1024` | Granularity of a delta block in KiB. |
| `block_clone` | `true` | Allow file system clone acceleration when seeding a delta. |
| `retain_basis` | `false` | Keep a detached previous large file to patch on the next run. Uses extra space. |
| `verify_writes` | `true` | Reread staged bytes and compare the hash before publishing. |
| `verify_after` | `false` | Perform an independent full-tree verification after backup. |
| `resume` | `true` | Keep and validate partial data so interrupted files can resume. |
| `resume_min_mib` | `8` | Keep resumable partials for files at or above this many MiB. |
| `retries` | `2` | Retry count for transient scan and audit reads, and failed file transfers. |
| `retry_delay_ms` | `500` | Initial delay between transfer attempts. |
| `max_retry_delay_ms` | `10000` | Cap exponential retry delays at this many milliseconds. |
| `limit_kib_s` | `0` | Aggregate staged file write limit in KiB/s. Zero is unlimited. |
| `read_limit_kib_s` | `0` | Aggregate limit for payload reads including scans, delta matching and verification. KiB/s, zero is unlimited. |
| `sync_data` | `true` | Flush staged data to stable storage before renaming it. |
| `modified` | `true` | Preserve modification timestamps. |
| `created` | `true` | Preserve file creation timestamps on Windows. |
| `accessed` | `false` | Preserve last access timestamps. |
| `attributes` | `true` | Preserve read-only, hidden, archive and system attributes. |
| `directory_metadata` | `true` | Also preserve directory timestamps and attributes. |
| `permissions` | `false` | Copy Windows NTFS access control lists. |
| `streams` | `false` | Copy NTFS alternate data streams. |
| `snapshot` | `"off"` | off, prefer or require a local Volume Shadow Copy. |
| `inter_file_ms` | `0` | Pause this many milliseconds after each completed transfer. |
| `fail_fast` | `false` | Abort the remaining copy phase on the first transfer failure. |

## `safety`

| Key | Default | Meaning |
| --- | --- | --- |
| `protect_empty` | `true` | Refuse to process removals if no source files were selected. |
| `max_delete_percent` | `25` | Block a run removing more than this percentage of destination files. |
| `max_delete_files` | `1000` | Absolute removal limit per run, zero means no limit. |
| `max_delete_bytes` | `0` | Maximum bytes to remove in a run, zero means no limit. |
| `max_updates` | `0` | Limit the number of replacements in a run, zero means no limit. |
| `max_copy_bytes` | `0` | Limit the logical bytes to transfer, zero means no limit. |
| `reserve_mib` | `64` | Keep at least this many MiB free on the destination. |
| `check_space` | `true` | Check the estimated free space before the copy phase. |
| `require_destination` | `false` | Require the destination directory to already exist. |
| `protect_readonly` | `true` | Refuse replacing or removing read-only files and keep read-only folders during empty-folder cleanup. |
| `preserve_newer` | `true` | Leave a destination file intact if it is newer than the source. |
| `protect_modified` | `true` | Allow permanent deletion of tracked paths only with matching file or link evidence. |
| `case_guard` | `true` | Verify that names are unique ignoring case. |
| `blocked_patterns` | `[]` | Block a backup if a source file matches any of these suspicious globs. |
| `reject_conflicts` | `true` | Also reject updates when the source and destination have different kinds. |

## `execution`

| Key | Default | Meaning |
| --- | --- | --- |
| `prevent_sleep` | `true` | Keep the system awake during runs. |
| `prevent_reboot` | `true` | Register a Windows shutdown block reason during backups. |
| `affinity` | `""` | CPU mask for worker threads, hexadecimal string. Blank leaves affinity alone. |
| `low_priority` | `false` | Lower the scheduling priority of backup workers. |
| `timeout_minutes` | `0` | Stop this job after a time budget in minutes. Zero is unlimited. |
| `before` | `[]` | Program and arguments to run before backing up. |
| `after` | `[]` | Program and arguments to run after backing up. |
| `after_failure` | `false` | Run the post-backup command even after a failure. |
| `require_hook_success` | `true` | Stop when a hook exits with a failure status. |
| `hook_timeout_secs` | `300` | Maximum running time in seconds per hook, zero is unlimited. |
| `hook_directory` | `""` | Optional hook working directory. |

## `logging`

| Key | Default | Meaning |
| --- | --- | --- |
| `keep_runs` | `100` | Keep this many recent run logs. Zero disables the count limit. |
| `keep_days` | `90` | Keep logs for this many days. Zero disables age-based rotation. |
| `log_files` | `true` | Log successful file operations as separate entries. |
| `log_unchanged` | `false` | Include unchanged files in detailed logs. |
| `log_skipped` | `false` | Log paths omitted by filters or unsupported file types. |
| `log_retries` | `true` | Log individual transient failures before retry. |
| `max_events` | `100000` | Maximum detail events per run. Errors are always recorded. |
| `email` | `"never"` | never, failure, issues or always. |
| `email_verify` | `true` | Also mail the result of explicit verification runs. |
| `report_errors` | `10` | Include these many errors from the run log in email. |

## `preferences`

| Key | Default | Meaning |
| --- | --- | --- |
| `concurrent` | `2` | Maximum number of jobs that can run at once. |
| `probe_secs` | `15` | Seconds between checks for connected volumes and reachable shares. |
| `tick_secs` | `1` | Seconds between scheduler evaluations. |
| `paused` | `false` | Global pause for scheduled work. |
| `start_in_tray` | `false` | Start the desktop in the notification area without showing a window. |
| `close_to_tray` | `true` | Minimize the desktop app to its tray icon on close. |
| `check_updates` | `false` | Poll the optional update manifest on desktop startup. |
| `update_manifest` | `"https://api.github.com/repos/Stephano1221/Harbor/releases/latest"` | GitHub latest release URL, HTTPS manifest URL or absolute manifest path. |
| `update_channel` | `"stable"` | Manifest channel key such as stable or beta. |
| `mail` | See below | SMTP configuration for job reports. |

## `preferences.mail`

| Key | Default | Meaning |
| --- | --- | --- |
| `server` | `""` | SMTP host for reports. |
| `port` | `587` | SMTP submission port. |
| `transport` | `"start_tls"` | start_tls or tls. Plaintext mail is disabled. |
| `credential` | `""` | Windows generic credential containing SMTP username and password. |
| `from` | `""` | Envelope and message sender address. |
| `recipients` | `[]` | Email addresses to receive reports. |
| `subject` | `"Harbor"` | Prefix for outgoing email subjects. |
| `timeout_secs` | `30` | SMTP connection timeout. |
