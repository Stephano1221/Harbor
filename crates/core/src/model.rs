use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Backup,
    Preview,
    Verify,
    Audit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Running,
    Success,
    Warning,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Prepare,
    Scan,
    Plan,
    Copy,
    Cleanup,
    Verify,
    Finish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    CreateDir,
    Copy,
    Update,
    Move,
    Metadata,
    Preserve,
    Archive,
    Delete,
    RemoveDir,
    Conflict,
    Missing,
    Different,
    Extra,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::CreateDir => "New folder",
            Self::Copy => "Copy",
            Self::Update => "Update",
            Self::Move => "Move",
            Self::Metadata => "Metadata",
            Self::Preserve => "Preserve",
            Self::Archive => "Archive",
            Self::Delete => "Delete",
            Self::RemoveDir => "Remove folder",
            Self::Conflict => "Conflict",
            Self::Missing => "Missing",
            Self::Different => "Different",
            Self::Extra => "Extra",
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub source_files: u64,
    pub source_bytes: u64,
    pub destination_files: u64,
    pub unchanged: u64,
    pub folders: u64,
    pub copies: u64,
    pub updates: u64,
    pub moves: u64,
    pub metadata: u64,
    pub preserved: u64,
    pub removals: u64,
    pub removed_folders: u64,
    pub removal_bytes: u64,
    pub planned_bytes: u64,
    pub transferred: u64,
    pub reused: u64,
    pub resumed: u64,
    pub verified: u64,
    pub differences: u64,
    pub errors: u64,
    pub warnings: u64,
    pub skipped: u64,
    pub cache_hits: u64,
    pub versions: u64,
    pub completed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub id: Uuid,
    pub job: Uuid,
    pub name: String,
    pub mode: Mode,
    pub automatic: bool,
    pub started: DateTime<Utc>,
    pub ended: Option<DateTime<Utc>>,
    pub outcome: Outcome,
    pub message: String,
    pub stats: Summary,
}
pub(crate) fn counted(n: u64, singular: &str) -> String {
    let suffix = if n == 1 { "" } else { "s" };
    format!("{n} {singular}{suffix}")
}

impl Report {
    pub fn successful(&self) -> bool {
        matches!(self.outcome, Outcome::Success | Outcome::Warning)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: DateTime<Utc>,
    pub level: Level,
    pub phase: Phase,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub action: Action,
    pub path: String,
    pub from: Option<String>,
    pub bytes: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub phase: Phase,
    pub path: String,
    pub processed: u64,
    pub total: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub paused: bool,
}
impl Default for Progress {
    fn default() -> Self {
        Self {
            phase: Phase::Prepare,
            path: String::new(),
            processed: 0,
            total: 0,
            bytes: 0,
            total_bytes: 0,
            paused: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Active {
    pub run: Uuid,
    pub job: Uuid,
    pub name: String,
    pub mode: Mode,
    pub progress: Progress,
}
