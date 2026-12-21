//! `check`: may this worktree be removed? The same rules as `guard`, because it is the
//! same code, and it changes nothing on disk.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::commands::guard::{self, Rules};
use crate::outcome::{Finding, Outcome, Stop};
use crate::say::{self, Sink, say};
use crate::worktree::LinkedWorktree;

/// See docs/json-schema.md before changing what this describes.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Removable,
    Refused,
    Unknown,
}

impl Verdict {
    /// What a stop means to someone asking. Exhaustive, so that a new kind of stop has
    /// to be given a meaning here rather than falling into "refused" or "removable".
    #[must_use]
    pub fn of(stop: &Stop) -> Self {
        match stop {
            Stop::Found(findings) if findings.refuse() => Self::Refused,
            Stop::Found(_) | Stop::Usage(_) => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub kind: String,
    pub message: String,
    /// The one command that resolves it, or `None` when resolving it means choosing.
    pub fix: Option<String>,
}

impl Reason {
    /// One reason for each finding, in the order found.
    #[must_use]
    pub fn all(stop: &Stop) -> Vec<Self> {
        match stop {
            Stop::Found(findings) => findings.iter().map(Self::of).collect(),
            Stop::Usage(message) => vec![Self::new("usage", message)],
        }
    }

    #[must_use]
    pub fn of(finding: &Finding) -> Self {
        Self {
            fix: finding.fix().map(str::to_owned),
            ..Self::new(finding.kind_name(), &finding.to_string())
        }
    }

    fn new(kind: &str, message: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            message: message.trim_start_matches("worktree: ").to_owned(),
            fix: None,
        }
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u32,
    path: String,
    verdict: Verdict,
    reasons: &'a [Reason],
}

/// How a question's answer is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
}

pub fn run(path: &Path, rules: Rules, format: Format) -> Outcome {
    let (shown_path, answer) = assess(path, rules);
    if format == Format::Json {
        let reasons = answer.as_ref().err().map(Reason::all).unwrap_or_default();
        let verdict = answer
            .as_ref()
            .err()
            .map_or(Verdict::Removable, Verdict::of);
        say::print_json(&Report {
            schema_version: SCHEMA_VERSION,
            path: shown_path.display().to_string(),
            verdict,
            reasons: &reasons,
        })?;
    } else if answer.is_ok() {
        say(
            Sink::Stdout,
            format_args!("{} may be removed", shown_path.display()),
        );
    }
    answer
}

fn assess(path: &Path, rules: Rules) -> (PathBuf, Outcome) {
    match LinkedWorktree::resolve(path) {
        Ok(worktree) => {
            let answer = guard::assess(&worktree, rules).map(drop);
            (worktree.path, answer)
        }
        Err(stop) => (path.to_path_buf(), Err(stop)),
    }
}
