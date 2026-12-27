# Engine and front ends

[Start here](../README.md) · [User guide](GUIDE.md) · [Validation](VALIDATION.md)

The Rust workspace separates presentation from policy and operating-system access. Both front ends use the same backup engine. On Windows the desktop also uses `harbor-platform` directly for single-instance activation.

```text
harbor-desktop (Dioxus, tray, pickers) ─┐
                                      ├─> harbor-core ─> harbor-platform ─> Windows
harborctl (Clap, service adapter) ──────┘
```

| Crate | Responsibility |
| --- | --- |
| `crates/core` | Public model and defaults, validation, profile transactions, selection, scheduling, execution, retention, reporting, recovery and update checks. No Dioxus or other UI dependency. Unsafe code forbidden. |
| `crates/platform` | Windows filesystem identity, metadata, atomic publication, streams, ACLs, power requests, credentials, volume discovery, ejection, snapshot access and session-local desktop registration. The portable fallback exists for development. |
| `crates/desktop` | Dioxus components, typed form drafts, navigation, polling and presentation. Rust build script generates the icon. CSS, the illustration and a window-scoped keyboard listener are embedded. |
| `crates/ctl` | Argument handling, output and process exit status. Also hosts the foreground scheduler and Service Control Manager adapter. |

## Replacing Dioxus

A new front end can depend on `harbor-core` alone. Open a `Home`, load `Config`, bind controls to a cloned `Job` and its typed `Options`, then use `save_draft` with the original value for optimistic concurrency. Run the blocking APIs on workers. Do not block a UI event loop on a share probe, a scan, or SQLite. The desktop uses `spawn_blocking` in `state.rs`. The CLI uses the same operations synchronously.

```rust
use harbor_core::{Control, Home, Mode, Report};

fn preview(home: &Home, name: &str) -> anyhow::Result<Report> {
    let cfg = home.load()?;
    let job = cfg.find(name)?;
    home.run(job, Mode::Preview, Control::default())
}
```

A returned `Report` can indicate an unsuccessful run. Inspect `outcome` or `successful()`. Failure to start, such as a busy queue, can instead return an error. Clone `Control` for local pause, cancellation and progress or use `Home::request` for a running job in another process. Use `active`, `history`, `filtered_history`, `events`, `latest_plan` and `versions` to render views. Own a `Scheduler` for the lifetime of the application if automatic operation is desired. No widget lifecycle is required by the library.

Desktop command routing lives in `commands.rs`. The root window subscribes to both native menu event types because the pinned versions of Dioxus and tray-icon share a single menu dispatcher. The listener in `shortcuts.js` captures keystrokes inside the WebView, including when focus is on the document body. Rust owns the draft, modal and quit decisions. A native close request reads the committed preference before Dioxus applies its window policy. A checkbox edit stays in the form until the configuration write succeeds. A close during that write waits for the result. Reopening cancels the pending close. An explicit quit always overrides hiding.

On Windows, `win/instance.rs` registers a named auto-reset event before the desktop touches a profile or creates a tray icon. A later launch grants foreground permission where possible, signals the event and exits. The owner forwards the request to the UI through a notification that can survive early startup. The UI restores the existing window and focuses its WebView. This registration is independent of the scheduler's per-profile lock.

Settings live in `config/mod.rs`. The declarations generate defaults and reference text. `config/validate.rs` applies cross-field invariants. Unknown TOML fields are rejected. When adding a setting, update the validation, execution and tests together, run `harborctl options --markdown`, and decide whether a dedicated UI control is helpful. The generic Advanced editor exposes the whole options document.

## One backup

1. **Resolve and admit.** Expand paths once for a run, locate pinned devices and open share sessions where configured. Validate identities, overlap, state directory isolation and canaries. `ledger.rs` acquires a per-job OS file lock and uses an immediate SQLite transaction to enforce concurrency, queue and path exclusions across processes in that profile.
2. **Prepare.** Apply thread and power preferences. A real backup can run a pre-command. A backup or live verification can acquire a local snapshot. The engine keeps the live roots for subsequent safety checks.
3. **Scan.** `scan.rs` feeds source and destination entries into a per-job SQLite index through bounded buffers. `filter.rs` compiles rules. File hashes are eligible for reuse only with matching identity and metadata. Explicit verification bypasses cache hits.
4. **Plan.** `planner` joins entries by path, records reasons, identifies identical vanished files with a consumable candidate index and evaluates conflicts. Removal eligibility includes prior ownership and source absence. Policy gates run before transfer. Preview returns at this boundary.
5. **Apply.** `transfer` prepares directories, dispatches bounded file workers and processes moves and cleanup after successful copies. Unique source and target keys let independent moves use the same worker limit. Every move is revalidated before its rename. A failed move prevents cleanup. Each worker reuses its own transfer buffers across files. A worker can validate a partial, reuse matching blocks and check the staged digest. Old versions are saved as configured. Metadata and identity checks precede publication. On Windows the platform layer uses [MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw) for same-volume publication. Availability and durability still depend on the filesystem. Cleanup checks the live roots again. Protected permanent deletion compares tracked files with the recorded digest using a fresh read, and checks the stored type and target for links.
6. **Commit.** Optional full verification uses a separate temporary index. The main plan remains available. The engine commits path ownership and a destination-specific baseline in one SQLite transaction, then applies version retention. Post-commands, ejection and mail have their own failure policies. A late failure can be reported after data or the baseline has been committed.
7. **Report.** Detailed events, run outcome and counters are recorded separately from the per-job index. A failed lease owner leaves recoverable state. On the next admission or active query the engine can mark abandoned work interrupted only after obtaining its OS lock.

An entire tree is never one transactional operation. Each successful file may survive a failed run. After a crash the next run rescans, compares and validates reusable partial data. The job lock protects processes sharing a profile, not an external editor, a second profile, a hostile concurrent directory replacement or a second machine. Use a single writer per destination.

## Data on disk

| Location | Role |
| --- | --- |
| `<profile>\config.toml` | Versioned configuration, committed through a same-directory temporary file under a stable sidecar lock. |
| `<profile>\locks` | Lock files for configuration, scheduling and jobs. File existence alone is not a running-state indicator. |
| `<profile>\history.sqlite3` | Run summaries, active progress and requests, phased events, schedule state and recorded archive evidence. SQLite can create WAL and shared-memory sidecars. |
| `<profile>\index\<job-id>.sqlite3` | Latest working scan, plan, cached digests, managed paths and recorded copy baselines. The ownership namespace includes both roots. Audit uses the destination scope so the source can be offline. |
| `<profile>\preferences.toml` | Desktop preferences, including `appearance.theme` (`"light"` or `"dark"`). The desktop loads it before creating a window and replaces it atomically after a change. The engine and command line ignore it. |
| `<profile>\webview` | Desktop rendering data. Not required by the engine. |
| `<destination>\.harbor-data\<job-id>` | Private staging, optional basis files and browsable file history. A signature guards against claiming unrelated storage. |

The cached scan, the ownership record and the copy-check baseline serve different purposes. Opening an earlier ownership index adds the type and target columns in a transaction. Entries with no previous digest keep an unknown type until a later backup establishes evidence. A preview can refresh a working scan without claiming unrelated files. A live comparison or a failed scan cannot silently approve a damaged destination as a new baseline. The history evidence for a version survives run-log rotation. Restoring a known version requires its exact key. `restore_with_policy` can recover a portable version with a missing history record only when explicitly permitted. The same permission never overrides a known discrepancy.

A separate `history-init` lock serializes setup when multiple clients open a fresh profile. History connections are checked out per operation and reused within a profile. Status polling reads a snapshot, then checks the OS leases. It takes a write transaction only when a lease looks abandoned, and checks the leases again inside that transaction. The locked workspace uses SQLite 3.55.0 with full synchronization for WAL commits. Keep a version that includes SQLite’s [WAL reset fix](https://sqlite.org/wal.html#the_wal_reset_bug) when changing database dependencies.

## Scheduler

A profile lock chooses a single leader. Other hosts can stand by. The timing code separates local calendar decisions from reachability, watcher events and dispatch. A persisted local slot suppresses duplicate work in a repeated clock hour. Automatic triggers are coalesced and reconsidered while paused, offline, in quiet periods or waiting for a slot. A recursive watcher is supplemented by an initial scan and periodic reconciliation. Resolved jobs are rechecked against current settings before automatic admission.
