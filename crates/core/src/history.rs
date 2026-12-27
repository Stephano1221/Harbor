//! One consistent read snapshot per history request, including filtered pages.
use crate::{Home, Report, Uuid};
use anyhow::Result;
use rusqlite::params;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryFilter {
    #[default]
    All,
    Backups,
    Previews,
    Verifications,
    Issues,
}

impl HistoryFilter {
    fn condition(self) -> &'static str {
        match self {
            Self::All => "1",
            Self::Backups => "json_extract(report,'$.mode')='Backup'",
            Self::Previews => "json_extract(report,'$.mode')='Preview'",
            Self::Verifications => "json_extract(report,'$.mode') IN ('Verify','Audit')",
            Self::Issues => "json_extract(report,'$.outcome') NOT IN ('Running','Success')",
        }
    }
}

impl Home {
    pub fn history(&self, job: Option<Uuid>, limit: u32, offset: u32) -> Result<Vec<Report>> {
        self.filtered_history(job, HistoryFilter::All, "", limit, offset)
    }

    pub fn filtered_history(
        &self,
        job: Option<Uuid>,
        filter: HistoryFilter,
        name: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Report>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let db = self.ledger()?;
        let needle = name.to_lowercase();
        // The two predicates are fixed strings. Keeping the job-specific
        // query separate lets SQLite use the (job, started) index.
        let scope = if job.is_some() {
            "job=?1"
        } else {
            "?1 IS NULL"
        };
        let mut stmt = db.prepare(&format!(
            "SELECT report FROM runs WHERE {scope} AND {}
             ORDER BY started DESC,rowid DESC LIMIT ?2 OFFSET ?3",
            filter.condition()
        ))?;
        // SQLite's built-in lower() only handles ASCII. For a name search,
        // stream the filtered rows once and paginate after Unicode folding.
        let (take, skip) = if needle.is_empty() {
            (i64::from(limit), offset)
        } else {
            (-1, 0)
        };
        let mut rows = stmt.query(params![job.map(|id| id.to_string()), take, skip])?;
        let mut remaining = offset - skip;
        let mut page = Vec::new();
        while let Some(row) = rows.next()? {
            let report: Report = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            if !needle.is_empty() && !report.name.to_lowercase().contains(&needle) {
                continue;
            }
            if remaining != 0 {
                remaining -= 1;
                continue;
            }
            page.push(report);
            if page.len() >= limit as usize {
                break;
            }
        }
        Ok(page)
    }
}
