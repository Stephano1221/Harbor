use crate::{config::IoProfile, context::Run};
use std::path::Path;

fn preset(profile: IoProfile, path: &Path) -> IoProfile {
    if profile != IoProfile::Auto {
        return profile;
    }
    if let Ok(v) = harbor_platform::volume(path) {
        if v.remote {
            return IoProfile::Network;
        }
        if v.removable {
            return IoProfile::Removable;
        }
        if v.ssd {
            return IoProfile::SolidState;
        }
    }
    IoProfile::Disk
}

pub(super) struct Profile {
    pub workers: usize,
    pub buffer: usize,
    pub description: String,
}

impl Profile {
    pub fn new(run: &Run<'_>) -> Self {
        let o = &run.job.options;
        let src = preset(o.source_device.profile, &run.roots.source);
        let dst = preset(o.destination_device.profile, &run.roots.destination);
        let profiles = [src, dst];
        let (workers, kib) = if profiles.contains(&IoProfile::Custom) {
            (o.transfer.workers, o.transfer.buffer_kib)
        } else if profiles.contains(&IoProfile::Removable) {
            (1, 512)
        } else if profiles.contains(&IoProfile::Network) {
            (3, 1024)
        } else if profiles.contains(&IoProfile::Disk) {
            (2, 1024)
        } else {
            (4, 512)
        };
        Self {
            workers,
            buffer: kib * 1024,
            description: format!("{src} → {dst}, {workers} workers, {kib} KiB buffers"),
        }
    }
}
