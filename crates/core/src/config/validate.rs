use super::*;
use crate::paths::relative;
use anyhow::{Context, Result, ensure};
use chrono::NaiveTime;
use std::collections::HashSet;

impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.format == 1,
            "Unsupported configuration format {}",
            self.format
        );
        self.preferences.validate()?;
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for job in &self.jobs {
            job.validate()
                .with_context(|| format!("Invalid backup '{}'", job.name))?;
            ensure!(
                ids.insert(job.id) && names.insert(job.name.trim().to_lowercase()),
                "Each backup needs a unique ID and name"
            );
            if job.options.logging.email != MailWhen::Never {
                self.preferences.mail.validate()?;
            }
        }
        Ok(())
    }
    pub fn find(&self, key: &str) -> Result<&Job> {
        self.jobs
            .iter()
            .find(|j| j.id.to_string() == key)
            .or_else(|| {
                self.jobs
                    .iter()
                    .find(|j| j.name.to_lowercase() == key.to_lowercase())
            })
            .with_context(|| format!("No backup named '{key}'"))
    }
}

impl Preferences {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=32).contains(&self.concurrent),
            "Select 1–32 concurrent backups"
        );
        ensure!(
            (1..=3600).contains(&self.probe_secs) && (1..=60).contains(&self.tick_secs),
            "Invalid scheduler frequency"
        );
        ensure!(
            !self.update_channel.trim().is_empty(),
            "Enter an update channel"
        );
        ensure!(
            !self.check_updates || !self.update_manifest.is_empty(),
            "Specify a manifest to check for updates"
        );
        Ok(())
    }
}

impl Mail {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.server.trim().is_empty()
                && self.port > 0
                && (1..=600).contains(&self.timeout_secs),
            "Set your SMTP server, port and timeout in Preferences"
        );
        ensure!(
            !self.recipients.is_empty(),
            "Add a report recipient in Preferences"
        );
        for email in self.recipients.iter().chain([&self.from]) {
            email
                .parse::<lettre::message::Mailbox>()
                .context("Invalid email address in Preferences")?;
        }
        ensure!(
            !self.subject.contains(['\n', '\r']),
            "Invalid subject prefix"
        );
        Ok(())
    }
}

impl Schedule {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.weekdays.is_empty() && self.weekdays.iter().all(|d| (1..=7).contains(d)),
            "Choose at least one weekday from 1 to 7"
        );
        ensure!(
            self.quiet_start.is_empty() == self.quiet_end.is_empty()
                && (self.quiet_start.is_empty() || self.quiet_start != self.quiet_end),
            "Specify two distinct quiet hours, or leave both empty"
        );
        ensure!(
            !self.times.is_empty() || self.trigger != Trigger::Daily,
            "Choose a time to run"
        );
        for t in self.times.iter().chain(
            [&self.quiet_start, &self.quiet_end]
                .into_iter()
                .filter(|v| !v.is_empty()),
        ) {
            ensure!(
                t.len() == 5 && NaiveTime::parse_from_str(t, "%H:%M").is_ok(),
                "Time '{t}' must be HH:MM"
            );
        }
        ensure!(
            self.interval_secs > 0
                && self.rescan_secs > 0
                && self.max_delay_secs >= self.debounce_secs,
            "Check the interval and change detection delays"
        );
        for v in [
            self.interval_secs,
            self.rescan_secs,
            self.max_delay_secs,
            self.retry_secs,
            self.start_delay_secs,
            self.boot_delay_secs,
            self.resume_delay_secs,
            self.settle_secs,
        ] {
            ensure!(v <= 315_576_000, "A schedule delay is over ten years");
        }
        Ok(())
    }
}

impl Endpoint {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.tolerance_ms <= 60_000,
            "Timestamp tolerance cannot exceed one minute"
        );
        if !self.marker.is_empty() {
            relative(&self.marker)?;
        }
        ensure!(
            self.marker_hash.is_empty()
                || (!self.marker.is_empty() && blake3::Hash::from_hex(&self.marker_hash).is_ok()),
            "A marker digest needs a relative marker path and 64 hexadecimal characters"
        );
        ensure!(
            self.eject == Eject::Never || !self.volume.is_empty(),
            "Pin the volume serial before enabling ejection"
        );
        ensure!(
            self.volume.is_empty()
                || (self.volume.len() <= 32 && self.volume.chars().all(|c| c.is_ascii_hexdigit())),
            "Invalid volume serial"
        );
        Ok(())
    }
}

impl Job {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.name.trim().is_empty()
                && self.name.trim() == self.name
                && self.name.len() <= 128
                && !self.name.chars().any(char::is_control),
            "Enter a backup name of up to 128 bytes without surrounding spaces"
        );
        ensure!(
            !self.source.trim().is_empty() && !self.destination.trim().is_empty(),
            "Choose a source and a destination"
        );
        ensure!(
            !self.source.contains('\0') && !self.destination.contains('\0'),
            "NUL in folder name"
        );
        ensure!(
            !self.source.eq_ignore_ascii_case(&self.destination),
            "Choose two different folders"
        );
        // Environment variables may be unavailable for a different logon.
        // Validate static paths here and resolve dynamic expressions per run.
        if !self.source.contains("${") && !self.destination.contains("${") {
            let now = chrono::Local::now();
            let a = crate::paths::expand(&self.source, self, now)?;
            let b = crate::paths::expand(&self.destination, self, now)?;
            ensure!(
                !crate::paths::overlap(&a, &b),
                "Source and destination folders overlap"
            );
        }
        let o = &self.options;
        o.source_device.validate()?;
        o.destination_device.validate()?;
        o.schedule.validate()?;
        let s = &o.scan;
        ensure!(
            (1..=32).contains(&s.threads) && (1..=1_000_000).contains(&s.buffer_entries),
            "Use 1–32 scan threads and 1–1,000,000 buffered entries"
        );
        ensure!(
            s.max_bytes == 0 || s.min_bytes <= s.max_bytes,
            "The maximum file size is smaller than the minimum"
        );
        ensure!(s.min_age_secs <= i64::MAX as u64, "Invalid minimum age");
        crate::filter::Filters::new(o)?;
        let t = &o.transfer;
        ensure!(
            (1..=32).contains(&t.workers)
                && (4..=16384).contains(&t.buffer_kib)
                && (4..=16384).contains(&t.block_kib),
            "Use 1–32 copy workers and 4–16,384 KiB buffers"
        );
        ensure!(
            t.retries <= 100
                && t.retry_delay_ms <= t.max_retry_delay_ms
                && t.max_retry_delay_ms <= 3_600_000
                && t.inter_file_ms <= 3_600_000,
            "Check transfer retry and delay limits"
        );
        ensure!(
            t.limit_kib_s.max(t.read_limit_kib_s) <= u64::MAX / 1024
                && [t.resume_min_mib, t.delta_min_mib, o.safety.reserve_mib]
                    .iter()
                    .all(|v| *v <= u64::MAX / 1_048_576),
            "Transfer size too large"
        );
        ensure!(
            o.safety.max_delete_percent <= 100,
            "Use a removal percentage from 0 to 100"
        );
        ensure!(
            o.plan.versions_per_file == 0 || o.plan.versions_per_file >= o.plan.minimum_versions,
            "Version limit is below the minimum to retain"
        );
        let cpu = o.execution.affinity.trim_start_matches("0x");
        ensure!(
            o.execution.affinity.is_empty() || usize::from_str_radix(cpu, 16).is_ok_and(|v| v != 0),
            "Use a positive hexadecimal CPU affinity mask"
        );
        for hook in [&o.execution.before, &o.execution.after] {
            ensure!(
                hook.first().is_none_or(|arg| !arg.trim().is_empty())
                    && !hook.iter().any(|arg| arg.contains('\0')),
                "Invalid command or argument"
            );
        }
        ensure!(
            o.logging.report_errors <= 1000,
            "Email reports support at most 1000 error lines"
        );
        Ok(())
    }
}
