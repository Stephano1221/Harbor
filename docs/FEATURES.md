# Pro for Workstations feature coverage

[Start here](../README.md) · [User guide](GUIDE.md) · [Windows operations](WINDOWS.md) · [Validation](VALIDATION.md)

The table identifies implementation boundaries, including hardware and service features that still need validation in the intended environment.

## Implementation status

| Status | What it covers |
| --- | --- |
| Implemented and exercised locally | Automatic and manual backups, scheduling and queues, preview, parallel scans and transfers, filters, rename planning, delta updates, bandwidth control, retries and resumption, metadata, safeguards, file versions, non-overwriting restore, live and offline verification, logs, configuration import and export, CLI and the Dioxus desktop with a tray and two themes. The [trial results](VALIDATION.md) identify the cases covered. |
| Implemented with integration tests still required | VSS on a real volume, service startup and recovery under its configured identity, removable-drive identification and ejection, network shares with credentials and disconnections, SMTP delivery, HTTPS update retrieval, power transitions and hardware-specific I/O. Local tests cover parts of these flows. See the [acceptance checklist](VALIDATION.md#validation-still-needed-on-the-intended-system). |
| Partial coverage | Fixed-offset delta blocks, selected NTFS metadata, a subset of reparse points, individual file recovery, crash-consistent snapshots and manual application of downloaded upgrade packages. The largest generated tree tested so far contained 100,000 files. |
| Outside the current build | Vista, Windows 7, 8 and 8.1, 32-bit builds, coordinated VSS writers, automatic patch installation, a publisher-operated update channel and code signing. |

## Compatibility and deployment

| Area | Harbor 0.1.0 |
| --- | --- |
| Windows desktop versions | Targets Windows 10 and 11 x64. Vista, 7, 8 and 8.1 are unsupported. The current Rust MSVC target and WebView2 determine this baseline. See the [Rust platform change](https://blog.rust-lang.org/2024/02/26/Windows-7/) and [WebView2 distribution guide](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution). |
| Desktop interface | Dioxus desktop with a tray icon, an overview, job details, activity, setup, preferences and an editor with an unsaved preview. Dark by default, with a per-profile Light and Dark switch. Ctrl+N opens a new job. Save and Reset reflect unsaved changes across tabs. One desktop per Windows session. A second launch restores the existing window. The saved close preference controls whether the window hides or exits. The notification menu can reopen the window, pause or resume scheduling and quit the desktop. |
| Portable folder and configuration | Two executables with a statically linked MSVC runtime and built-in UI assets. No bundled browser, external database service or Rust runtime installation. The desktop requires WebView2. TOML configuration can be exported. Logs, the index and WebView data take additional disk space. |
| Background service | Optional Service Control Manager integration in the CLI. The service runs a scheduler under LocalService with a separate, explicit profile. Administrator setup and account permissions are required. |
| Large workloads | SQLite-backed indexes, plans and manifests, worker pools, bounded scan buffers, paged results and a hash-keyed rename candidate table. Tested with 100,000 generated files, including repeat scans, bulk renames and content checks. Larger workloads and throughput depend on the machine and storage. |
| Settings depth | 137 named job settings across nine sections, plus global preferences. [Defaults and help](OPTIONS.md) are generated from the engine. |

## Copy engine and file systems

| Area | Implementation and limits |
| --- | --- |
| Bulk transfers | Concurrent, buffered file workers. Staging on the destination volume and per-file publication. Access to the current copy uses regular filesystem paths. |
| Block differences | Fixed-offset matched blocks for large updates. Filesystem extent cloning when supported, materialization from existing data otherwise, plus an optional retained basis. Insertions that shift offsets reduce reuse. Physical traffic depends on the filesystem and storage hardware. |
| Write validation | BLAKE3 check of staged contents by default, optional independent final comparison, explicit live verification and offline checks of recorded files. |
| Locked or changing sources | Guarded live copies and optional local VSS through the Windows CIM provider. Crash-consistent view without application writer coordination. Elevated permissions and provider support required. |
| Throughput control | Separate aggregate read and staged write limits, inter-file delay and device-specific concurrency. Native metadata and some history I/O are outside the limiters. |
| Retries and continuation | Bounded exponential retries for transient read and copy failures, scheduled-run retries and content-checked resumption of eligible staged data after interruption. A new run rescans and replans. Streams disable partial resume. |
| File and folder metadata | Modification, creation and optional access times, read-only, hidden, system and archive flags, optional NTFS DACL and named streams. No full security descriptor, owner or SACL replication. |
| Clock precision | Filesystem-based source resolution, destination probe on a writable backup, cached tolerance, per-endpoint overrides and an optional one-hour allowance. |
| Long and international paths | Native paths and wide Win32 calls. Long nested paths and Unicode names tested. Individual filesystem and component limits still apply. Ambiguous names and unsupported encodings can stop the scan. |
| Local and network folders | Local volumes and UNC paths. Actual permissions, disconnects, rename semantics and stream support depend on the server. |

## Storage and scheduling

| Area | Implementation and limits |
| --- | --- |
| Removable identification | Volume serial pinning, drive-letter tracking, marker existence and optional digest. Colliding or cloned serials require care. |
| Device and media release | Two separate opt-in Windows requests for device removal and media ejection after backup. Pinned volume required. Operating system or firmware can refuse. |
| Storage-specific I/O | Automatic or explicit presets for solid-state, rotating, network and removable storage. User-defined worker count and buffer size with the custom preset. |
| Share monitoring | Background reachability probes, recursive change notifications when available, reconnect delay and periodic reconciliation. |
| Share sign-in | Windows Generic Credentials and temporary noninteractive UNC connections. Conflicting existing sessions are left intact. |
| Samba interoperability | Optional coarser timestamp tolerance and relaxed attributes. Test against the actual server. |
| Immediate, periodic, scheduled and manual work | Coalesced file change triggers, interval, multiple local clock times and weekdays, manual runs and optional startup work. Changes are batched to avoid repeatedly copying active files. |
| Device arrival | Availability transition trigger or supplementary reconnect trigger. Works by polling, including for network locations. |
| Parallel or serial operation | Named queues, global concurrency setting, priority, overlap checks and cross-process exclusion in one profile. |
| Time exclusions and deferrals | Quiet periods can span midnight. Separate boot, resume, connection and scheduler startup delays, plus an optional AC power check. |

## Selection and planning

| Area | Implementation and limits |
| --- | --- |
| Include and exclude | Path and leaf globs, recursive wildcards, size, age, depth, attribute filters, hidden and offline policies, optional empty directories. |
| Concurrent directory scanning | Per-side workers, optional simultaneous source and destination traversal and bounded entry buffers. |
| Index reuse | Persistent per-job file identities and hashes. Both trees are enumerated to detect external edits. A valid identity and matching metadata can save a content read. |
| Symbolic links and reparse points | Skip, recreate supported symbolic links and junction targets as links, or follow links within the source. Optional same-volume restriction. Arbitrary vendor reparse formats and exact junction type preservation are unsupported. |
| Explicit plan and simulation | Deterministic, disk-backed actions with reasons, independent preview, plan browser and policy checks. Actual backups re-evaluate the plan. |
| Renames and moves | Same-content vanished files can satisfy new paths when cleanup is Archive or Delete. Candidates are checked again before moving. Disjoint moves can run in parallel. Keep leaves old paths in place. No blanket directory rename or case-only rename guarantee. |
| File history | Version-on-replacement, keep, archive or permanent removal, count and age policies, per-version evidence, browser and restore without overwrite. Recovery is per file. Missing integrity records require explicit recovery. Known mismatches block restoration. |
| Newer or forced updates | Preserve newer and read-only safeguards, forced rewrites, metadata repair and type conflict reporting. |
| Independent verification | **Verify** compares against the source. **Check copy** compares recorded destination contents with stored hashes. Only recorded paths are covered by offline checks. Versions are checked on restore. |

## Operations

| Area | Implementation and limits |
| --- | --- |
| Structured logs | Job, run, phase and path detail in SQLite. Filtered run history, error-only events, plan reasons, retention by age and run count, event budget and per-file controls. |
| Mail alerts and reports | SMTP with STARTTLS or implicit TLS, optional credential lookup, user-selected result policies, summary and bounded error excerpt. |
| Threading and CPU | Scan and copy workers with optional thread affinity mask and reduced priority. Blocking engine work is dispatched off the UI thread. |
| Hooks | Before and after command arrays, controlled working directory, environment, failure policy and timeout. |
| CLI | Configuration, execution, control, plan and log queries, versions and restore, foreground scheduler, service management and JSON on queries and run commands. |
| Dynamic paths | Date and time parts, job ID, job name, computer and environment substitutions. |
| Sleep and shutdown | Worker execution state and shutdown-block requests on Windows. Forced shutdown always remains possible. |
| Canaries and guardrails | Source and destination markers with optional hashes, suspicious pattern rejection, empty-source protection, free-space and operation limits, previously managed path checks and a fresh content check before protected permanent file deletion. |
| Releases and channels | Optional startup and manual version checks against a trusted private feed with named channels, semantic versions and digest-verified ZIP retrieval from the desktop and CLI. No hosted update feed, automatic patch application, code signing or future maintenance entitlement. |

Commercial terms, technical support commitments, upgrade entitlements and server licensing are outside this implementation. Review [the specific test boundaries](VALIDATION.md) before relying on any copy as your only recovery option.
