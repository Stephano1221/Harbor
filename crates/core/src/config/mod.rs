//! The serializable model is the same for the GUI, service, CLI and tests.
//! Each setting declares its default and reference text together. Unknown keys are
//! errors: silently ignoring a misspelled retention or safety option is dangerous.
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

mod exchange;
mod validate;

macro_rules! choices {
    ($name:ident { $($value:ident => $label:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($value,)+ }
        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$value,)+];
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(match self { $(Self::$value => $label,)+ })
            }
        }
    };
}

choices!(Trigger {
    Manual => "Manual", Realtime => "On change", Interval => "Interval",
    Daily => "Scheduled", Connect => "On connection"
});
choices!(Removal { Keep => "Keep", Archive => "Archive", Delete => "Delete" });
choices!(Links { Skip => "Skip links", Preserve => "Copy links", Follow => "Follow within source" });
choices!(Snapshot { Off => "Off", Prefer => "Use when available", Require => "Required" });
choices!(Compare { Metadata => "Size and time", Cached => "Indexed hashes", Hash => "Full hashes" });
choices!(IoProfile { Auto => "Automatic", SolidState => "SSD", Disk => "Hard disk",
    Network => "Network", Removable => "Removable", Custom => "Custom" });
choices!(MailWhen { Never => "Never", Failure => "On failure", Issues => "Warnings and failures", Always => "Every run" });
choices!(Transport { Tls => "TLS", StartTls => "STARTTLS" });
choices!(Eject { Never => "Never", Device => "Safely remove device", Media => "Eject media" });

macro_rules! settings {
    ($name:ident { $(#[doc = $help:literal] $key:ident: $ty:ty = $default:expr,)+ }) => {
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
        #[serde(default, deny_unknown_fields)]
        pub struct $name { $(#[doc = $help] pub $key: $ty,)+ }
        impl Default for $name {
            fn default() -> Self { Self { $($key: $default,)+ } }
        }
        impl $name {
            pub const HELP: &'static [(&'static str, &'static str)] = &[
                $((stringify!($key), $help),)+
            ];
        }
    };
}

settings!(Endpoint {
    /// Pin this endpoint to a volume serial, even if its drive letter changes.
    volume: String = String::new(),
    /// Reassign the drive letter automatically when a pinned volume moves.
    track_letter: bool = true,
    /// Generic Windows Credential Manager target for a UNC share.
    credential: String = String::new(),
    /// Local I/O preset or network preset for the slower side of a transfer.
    profile: IoProfile = IoProfile::Auto,
    /// Time tolerance in milliseconds. Zero selects automatic discovery.
    tolerance_ms: u64 = 0,
    /// Allow for SMB servers that round times or drop Windows-only attributes.
    samba: bool = false,
    /// Require this file, relative to the root, before starting.
    marker: String = String::new(),
    /// Optional expected BLAKE3 digest of the marker file.
    marker_hash: String = String::new(),
    /// Eject a local removable volume after a successful backup.
    eject: Eject = Eject::Never,
});

settings!(Schedule {
    /// manual, realtime, interval, daily or connect.
    trigger: Trigger = Trigger::Manual,
    /// Minimum seconds between interval runs.
    interval_secs: u64 = 3600,
    /// Local clock times, in HH:MM format, for a daily schedule.
    times: Vec<String> = vec!["09:00".into()],
    /// Allowed ISO days of the week, Monday is 1.
    weekdays: Vec<u8> = (1..=7).collect(),
    /// Start of the quiet period in local HH:MM, inclusive.
    quiet_start: String = String::new(),
    /// End of the quiet period in local HH:MM, exclusive. Can wrap midnight.
    quiet_end: String = String::new(),
    /// Wait for changes to settle before launching a real-time run.
    debounce_secs: u64 = 5,
    /// Run despite continuous changes after this many seconds.
    max_delay_secs: u64 = 120,
    /// Safety rescan interval for missed or unavailable change notifications.
    rescan_secs: u64 = 3600,
    /// Delay after plugging in a disk or reconnecting to a share.
    settle_secs: u64 = 5,
    /// Delay automatic backups after system boot.
    boot_delay_secs: u64 = 60,
    /// Delay automatic backups after the machine wakes.
    resume_delay_secs: u64 = 30,
    /// Delay on starting the scheduler.
    start_delay_secs: u64 = 5,
    /// Queue a backup at scheduler startup as well as on trigger.
    run_at_start: bool = false,
    /// Run once after missing a scheduled time earlier today.
    catch_up: bool = true,
    /// Run on a transition from unreachable to reachable, in addition to the trigger.
    on_reconnect: bool = false,
    /// Skip automatic runs while the computer is on battery power.
    require_ac: bool = false,
    /// Retry failed automatic runs after this many seconds, zero disables.
    retry_secs: u64 = 300,
    /// Consecutive automatic retries before waiting for a new trigger.
    retries: u32 = 3,
    /// Non-empty queues run their jobs serially. Separate queues can overlap.
    queue: String = "default".into(),
    /// Higher priorities are selected first within pending work.
    priority: i32 = 0,
});

settings!(Scan {
    /// Ordered allow patterns. If present, at least one must match.
    include: Vec<String> = Vec::new(),
    /// Exclude paths or leaf names. Use / as the separator and ** for any depth.
    exclude: Vec<String> = Vec::new(),
    /// Exclude Windows protected system folders at the root.
    skip_system_folders: bool = true,
    /// Ignore hidden files and folders.
    skip_hidden: bool = false,
    /// Ignore files and folders marked as system.
    skip_system: bool = false,
    /// Ignore files marked as temporary.
    skip_temporary: bool = false,
    /// Skip offline files and placeholders that could trigger a download.
    skip_offline: bool = true,
    /// Match globs with case sensitivity.
    case_sensitive_rules: bool = false,
    /// Recurse this many levels, zero is unlimited.
    max_depth: usize = 0,
    /// Minimum included file size in bytes.
    min_bytes: u64 = 0,
    /// Maximum included file size in bytes, zero is unlimited.
    max_bytes: u64 = 0,
    /// Omit files modified more recently than this many seconds ago.
    min_age_secs: u64 = 0,
    /// Omit files older than this many days, zero is unlimited.
    max_age_days: u32 = 0,
    /// Recreate empty folders even if no matching files are inside them.
    empty_dirs: bool = true,
    /// skip, preserve, or follow. Only follow targets within the source root.
    links: Links = Links::Skip,
    /// Resolve symlink targets only within the same volume when following.
    same_volume: bool = true,
    /// Maximum directory traversal workers per tree.
    threads: usize = 4,
    /// Scan source and destination at the same time.
    parallel_roots: bool = true,
    /// Maximum open enumeration buffers waiting for the disk index.
    buffer_entries: usize = 2048,
    /// Reuse stored file hashes if all identity, size and time fields match.
    cache: bool = true,
    /// Expire a cached digest after this many days, zero means no expiration.
    cache_days: u32 = 30,
    /// Reclaim absent records in the persistent index after each good backup.
    prune_cache: bool = true,
});

settings!(PlanOptions {
    /// metadata, cached or hash. Hash always reads both copies.
    comparison: Compare = Compare::Cached,
    /// Force rewriting files even when they compare equal.
    force: bool = false,
    /// Match removed files to new paths using a content hash.
    detect_moves: bool = true,
    /// Minimum size in bytes for rename matching.
    move_min_bytes: u64 = 1,
    /// What to do with vanished source files. keep, archive or delete.
    removal: Removal = Removal::Keep,
    /// Include files never backed up by this job when removing extras.
    remove_untracked: bool = false,
    /// Remove empty destination directories as well as files.
    remove_empty_dirs: bool = false,
    /// Keep a version of each replaced destination file.
    version_updates: bool = true,
    /// Maximum versions per path. Zero disables count-based trimming.
    versions_per_file: u32 = 0,
    /// Expire versions after this many days. Zero keeps all ages.
    version_days: u32 = 0,
    /// Retain at least this many versions per path regardless of age.
    minimum_versions: u32 = 1,
    /// Treat a whole-hour timestamp shift as equal when sizes also match.
    dst_hour_skew: bool = false,
    /// Repair metadata when file bytes match.
    refresh_metadata: bool = true,
});

settings!(Transfer {
    /// Number of simultaneous file transfers for the custom profile.
    workers: usize = 3,
    /// Read and write buffer size in KiB for the custom profile.
    buffer_kib: usize = 1024,
    /// Copy changed blocks in large updated files.
    delta: bool = true,
    /// Use delta copying at and above this size in MiB.
    delta_min_mib: u64 = 16,
    /// Granularity of a delta block in KiB.
    block_kib: usize = 1024,
    /// Allow file system clone acceleration when seeding a delta.
    block_clone: bool = true,
    /// Keep a detached previous large file to patch on the next run. Uses extra space.
    retain_basis: bool = false,
    /// Reread staged bytes and compare the hash before publishing.
    verify_writes: bool = true,
    /// Perform an independent full-tree verification after backup.
    verify_after: bool = false,
    /// Keep and validate partial data so interrupted files can resume.
    resume: bool = true,
    /// Keep resumable partials for files at or above this many MiB.
    resume_min_mib: u64 = 8,
    /// Retry count for transient scan and audit reads, and failed file transfers.
    retries: u32 = 2,
    /// Initial delay between transfer attempts.
    retry_delay_ms: u64 = 500,
    /// Cap exponential retry delays at this many milliseconds.
    max_retry_delay_ms: u64 = 10000,
    /// Aggregate staged file write limit in KiB/s. Zero is unlimited.
    limit_kib_s: u64 = 0,
    /// Aggregate limit for payload reads including scans, delta matching and verification. KiB/s, zero is unlimited.
    read_limit_kib_s: u64 = 0,
    /// Flush staged data to stable storage before renaming it.
    sync_data: bool = true,
    /// Preserve modification timestamps.
    modified: bool = true,
    /// Preserve file creation timestamps on Windows.
    created: bool = true,
    /// Preserve last access timestamps.
    accessed: bool = false,
    /// Preserve read-only, hidden, archive and system attributes.
    attributes: bool = true,
    /// Also preserve directory timestamps and attributes.
    directory_metadata: bool = true,
    /// Copy Windows NTFS access control lists.
    permissions: bool = false,
    /// Copy NTFS alternate data streams.
    streams: bool = false,
    /// off, prefer or require a local Volume Shadow Copy.
    snapshot: Snapshot = Snapshot::Off,
    /// Pause this many milliseconds after each completed transfer.
    inter_file_ms: u64 = 0,
    /// Abort the remaining copy phase on the first transfer failure.
    fail_fast: bool = false,
});

settings!(Safety {
    /// Refuse to process removals if no source files were selected.
    protect_empty: bool = true,
    /// Block a run removing more than this percentage of destination files.
    max_delete_percent: u8 = 25,
    /// Absolute removal limit per run, zero means no limit.
    max_delete_files: u64 = 1000,
    /// Maximum bytes to remove in a run, zero means no limit.
    max_delete_bytes: u64 = 0,
    /// Limit the number of replacements in a run, zero means no limit.
    max_updates: u64 = 0,
    /// Limit the logical bytes to transfer, zero means no limit.
    max_copy_bytes: u64 = 0,
    /// Keep at least this many MiB free on the destination.
    reserve_mib: u64 = 64,
    /// Check the estimated free space before the copy phase.
    check_space: bool = true,
    /// Require the destination directory to already exist.
    require_destination: bool = false,
    /// Refuse replacing or removing read-only files.
    protect_readonly: bool = true,
    /// Leave a destination file intact if it is newer than the source.
    preserve_newer: bool = true,
    /// Allow permanent deletion of tracked paths only with matching file or link evidence.
    protect_modified: bool = true,
    /// Verify that names are unique ignoring case.
    case_guard: bool = true,
    /// Block a backup if a source file matches any of these suspicious globs.
    blocked_patterns: Vec<String> = Vec::new(),
    /// Also reject updates when the source and destination have different kinds.
    reject_conflicts: bool = true,
});

settings!(Execution {
    /// Keep the system awake during runs.
    prevent_sleep: bool = true,
    /// Register a Windows shutdown block reason during backups.
    prevent_reboot: bool = true,
    /// CPU mask for worker threads, hexadecimal string. Blank leaves affinity alone.
    affinity: String = String::new(),
    /// Lower the scheduling priority of backup workers.
    low_priority: bool = false,
    /// Stop this job after a time budget in minutes. Zero is unlimited.
    timeout_minutes: u32 = 0,
    /// Program and arguments to run before backing up.
    before: Vec<String> = Vec::new(),
    /// Program and arguments to run after backing up.
    after: Vec<String> = Vec::new(),
    /// Run the post-backup command even after a failure.
    after_failure: bool = false,
    /// Stop when a hook exits with a failure status.
    require_hook_success: bool = true,
    /// Maximum running time in seconds per hook, zero is unlimited.
    hook_timeout_secs: u64 = 300,
    /// Optional hook working directory.
    hook_directory: String = String::new(),
});

settings!(Logging {
    /// Keep this many recent run logs. Zero disables the count limit.
    keep_runs: u32 = 100,
    /// Keep logs for this many days. Zero disables age-based rotation.
    keep_days: u32 = 90,
    /// Log successful file operations as separate entries.
    log_files: bool = true,
    /// Include unchanged files in detailed logs.
    log_unchanged: bool = false,
    /// Log paths omitted by filters or unsupported file types.
    log_skipped: bool = false,
    /// Log individual transient failures before retry.
    log_retries: bool = true,
    /// Maximum detail events per run. Errors are always recorded.
    max_events: u64 = 100000,
    /// never, failure, issues or always.
    email: MailWhen = MailWhen::Never,
    /// Also mail the result of explicit verification runs.
    email_verify: bool = true,
    /// Include these many errors from the run log in email.
    report_errors: u32 = 10,
});

settings!(Mail {
    /// SMTP host for reports.
    server: String = String::new(),
    /// SMTP submission port.
    port: u16 = 587,
    /// start_tls or tls. Plaintext mail is disabled.
    transport: Transport = Transport::StartTls,
    /// Windows generic credential containing SMTP username and password.
    credential: String = String::new(),
    /// Envelope and message sender address.
    from: String = String::new(),
    /// Email addresses to receive reports.
    recipients: Vec<String> = Vec::new(),
    /// Prefix for outgoing email subjects.
    subject: String = "Harbor".into(),
    /// SMTP connection timeout.
    timeout_secs: u64 = 30,
});

settings!(Preferences {
    /// Maximum number of jobs that can run at once.
    concurrent: usize = 2,
    /// Seconds between checks for connected volumes and reachable shares.
    probe_secs: u64 = 15,
    /// Seconds between scheduler evaluations.
    tick_secs: u64 = 1,
    /// Global pause for scheduled work.
    paused: bool = false,
    /// Start the desktop in the notification area without showing a window.
    start_in_tray: bool = false,
    /// Minimize the desktop app to its tray icon on close.
    close_to_tray: bool = true,
    /// Poll the optional update manifest on desktop startup.
    check_updates: bool = false,
    /// GitHub latest release URL, HTTPS manifest URL or absolute manifest path.
    update_manifest: String = crate::DEFAULT_UPDATE_URL.into(),
    /// Manifest channel key such as stable or beta.
    update_channel: String = "stable".into(),
    /// SMTP configuration for job reports.
    mail: Mail = Mail::default(),
});

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub source_device: Endpoint,
    pub destination_device: Endpoint,
    pub schedule: Schedule,
    pub scan: Scan,
    pub plan: PlanOptions,
    pub transfer: Transfer,
    pub safety: Safety,
    pub execution: Execution,
    pub logging: Logging,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: Uuid,
    pub name: String,
    pub source: String,
    pub destination: String,
    pub enabled: bool,
    #[serde(default)]
    pub options: Options,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            name: String::new(),
            source: String::new(),
            destination: String::new(),
            enabled: true,
            options: Options::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub format: u32,
    #[serde(default)]
    pub preferences: Preferences,
    #[serde(default)]
    pub jobs: Vec<Job>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            format: 1,
            preferences: Preferences::default(),
            jobs: Vec::new(),
        }
    }
}

pub type OptionGroup = (&'static str, &'static [(&'static str, &'static str)]);
pub const REFERENCE: &[OptionGroup] = &[
    ("source_device", Endpoint::HELP),
    ("destination_device", Endpoint::HELP),
    ("schedule", Schedule::HELP),
    ("scan", Scan::HELP),
    ("plan", PlanOptions::HELP),
    ("transfer", Transfer::HELP),
    ("safety", Safety::HELP),
    ("execution", Execution::HELP),
    ("logging", Logging::HELP),
    ("preferences", Preferences::HELP),
    ("preferences.mail", Mail::HELP),
];
