use crate::config::Options;
use anyhow::{Context, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

pub(crate) struct Filters {
    include: GlobSet,
    exclude: GlobSet,
    blocked: GlobSet,
}

fn build(patterns: &[String], case_sensitive: bool) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for input in patterns {
        let pattern = input.replace('\\', "/");
        let glob = if pattern.contains('/') {
            pattern.trim_start_matches('/').to_owned()
        } else {
            format!("**/{pattern}")
        };
        builder.add(
            GlobBuilder::new(&glob)
                .case_insensitive(!case_sensitive)
                .literal_separator(true)
                .build()
                .with_context(|| format!("Invalid pattern '{input}'"))?,
        );
    }
    Ok(builder.build()?)
}

impl Filters {
    pub fn new(o: &Options) -> Result<Self> {
        let s = &o.scan;
        Ok(Self {
            include: build(&s.include, s.case_sensitive_rules)?,
            exclude: build(&s.exclude, s.case_sensitive_rules)?,
            blocked: build(&o.safety.blocked_patterns, s.case_sensitive_rules)?,
        })
    }
    pub fn blocked(&self, rel: &str) -> bool {
        self.blocked.is_match(rel)
    }
    pub fn excluded(&self, rel: &str) -> bool {
        self.exclude.is_match(rel)
    }
    pub fn included(&self, rel: &str) -> bool {
        self.include.is_empty() || self.include.is_match(rel)
    }
}
