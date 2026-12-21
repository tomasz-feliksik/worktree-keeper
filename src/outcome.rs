//! The exit contract every caller relies on: 0 done, 1 refused, 2 usage, 3 could
//! not check.
//!
//! "Could not check" is its own type, so that it can only travel upward. There is
//! no default value and no conversion to a success, and a function that returns
//! [`CannotTell`] cannot be read as "nothing found" by accident. A list that comes
//! back short because a probe failed is the failure this tool exists to prevent.

use std::fmt;

/// A check could not run, so the tool cannot tell whether acting is safe.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct CannotTell {
    message: String,
}

impl CannotTell {
    /// `message` is the whole report, printed as it is.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for CannotTell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Why the answer was no, for an agent to act on without parsing prose. Each is a
/// `kind` in the `--json` schema: see docs/json-schema.md.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalKind {
    NotADirectory,
    MainWorktree,
    Locked,
    InUse,
    Dirty,
    DetachedCommits,
    SubmodulePointer,
    DirtySubmodule,
    UnpushedSubmodule,
    StrandedDiffers,
    StrandedUntraceable,
    StillPopulated,
    UnmergedBranch,
    DestinationExists,
    Other,
}

impl RefusalKind {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::NotADirectory => "not_a_directory",
            Self::MainWorktree => "main_worktree",
            Self::Locked => "locked",
            Self::InUse => "in_use",
            Self::Dirty => "dirty",
            Self::DetachedCommits => "detached_commits",
            Self::SubmodulePointer => "submodule_pointer",
            Self::DirtySubmodule => "dirty_submodule",
            Self::UnpushedSubmodule => "unpushed_submodule",
            Self::StrandedDiffers => "stranded_differs",
            Self::StrandedUntraceable => "stranded_untraceable",
            Self::StillPopulated => "still_populated",
            Self::UnmergedBranch => "unmerged_branch",
            Self::DestinationExists => "destination_exists",
            Self::Other => "other",
        }
    }
}

/// One thing a check found that stops a command: the answer is no, or the check could
/// not run.
#[derive(Debug, PartialEq, Eq)]
pub enum Finding {
    /// The tool looked, and the answer is no. `fix` is the one command that resolves it,
    /// when there is one; when resolving it means choosing, it is `None`.
    Refused {
        kind: RefusalKind,
        message: String,
        fix: Option<String>,
    },
    /// The tool could not look.
    CannotTell(CannotTell),
}

impl Finding {
    /// This finding's `kind` in the `--json` schema.
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Refused { kind, .. } => kind.name(),
            Self::CannotTell(_) => "could_not_check",
        }
    }

    /// The one command that resolves this finding, if there is one.
    #[must_use]
    pub fn fix(&self) -> Option<&str> {
        match self {
            Self::Refused { fix, .. } => fix.as_deref(),
            Self::CannotTell(_) => None,
        }
    }

    #[must_use]
    pub fn refuses(&self) -> bool {
        matches!(self, Self::Refused { .. })
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { message, .. } => f.write_str(message),
            Self::CannotTell(cannot_tell) => cannot_tell.fmt(f),
        }
    }
}

/// What the checks found, in the order they ran. Never empty: a command that found
/// nothing did not stop.
#[derive(Debug, PartialEq, Eq)]
pub struct Findings(Vec<Finding>);

impl Findings {
    fn one(finding: Finding) -> Self {
        Self(vec![finding])
    }

    pub fn iter(&self) -> impl Iterator<Item = &Finding> {
        self.0.iter()
    }

    /// A refusal outranks a check that could not run: one "no" settles the answer, and
    /// what could not be read is still listed beside it.
    #[must_use]
    pub fn refuse(&self) -> bool {
        self.0.iter().any(Finding::refuses)
    }
}

/// Runs checks one after another and keeps what each found, so that a stop names every
/// reason rather than the first.
#[derive(Debug, Default)]
#[must_use]
pub struct Checks {
    found: Vec<Finding>,
    usage: Option<String>,
}

impl Checks {
    /// Keeps what a check found, and hands back what it read, if it read anything. A check
    /// that needs what this one read runs only on `Some`.
    pub fn keep<T>(&mut self, outcome: Result<T, impl Into<Stop>>) -> Option<T> {
        match outcome.map_err(Into::into) {
            Ok(value) => Some(value),
            Err(Stop::Found(findings)) => {
                self.found.extend(findings.0);
                None
            }
            Err(Stop::Usage(message)) => {
                self.usage.get_or_insert(message);
                None
            }
        }
    }

    /// Everything the checks found, as one stop. Nothing found is success.
    pub fn finish(self) -> Outcome {
        if let Some(message) = self.usage {
            return Err(Stop::Usage(message));
        }
        if self.found.is_empty() {
            return Ok(());
        }
        Err(Stop::Found(Findings(self.found)))
    }

    /// What the checks read, once they found nothing. Every check that found nothing
    /// read its answer, so `read` is then always there; if it is not, that is reported as
    /// a check that could not run, never as success.
    pub fn finish_with<T>(self, read: Option<T>) -> Outcome<T> {
        self.finish()?;
        read.ok_or_else(|| {
            CannotTell::new("worktree: a check neither read its answer nor said why").into()
        })
    }
}

/// Why a command stopped short of success.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum Stop {
    /// Exit 1 if any finding refuses, else 3.
    Found(Findings),
    /// Exit 2: the command line itself was wrong.
    Usage(String),
}

impl Stop {
    pub fn refused(reason: impl fmt::Display) -> Self {
        Self::refused_as(RefusalKind::Other, reason)
    }

    pub fn refused_as(kind: RefusalKind, reason: impl fmt::Display) -> Self {
        Self::Found(Findings::one(Finding::Refused {
            kind,
            message: format!("worktree: {reason}"),
            fix: None,
        }))
    }

    /// A refusal that one command resolves, with no choice to make: `fix` is that command.
    pub fn refused_fixable(kind: RefusalKind, reason: impl fmt::Display, fix: String) -> Self {
        Self::Found(Findings::one(Finding::Refused {
            kind,
            message: format!("worktree: {reason}"),
            fix: Some(fix),
        }))
    }

    pub fn status(&self) -> u8 {
        match self {
            Self::Found(findings) if findings.refuse() => 1,
            Self::Usage(_) => 2,
            Self::Found(_) => 3,
        }
    }
}

impl From<CannotTell> for Stop {
    fn from(cannot_tell: CannotTell) -> Self {
        Self::Found(Findings::one(Finding::CannotTell(cannot_tell)))
    }
}

/// Each finding on its own line, in the order found.
impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Found(findings) => {
                for (index, finding) in findings.iter().enumerate() {
                    if index > 0 {
                        f.write_str("\n")?;
                    }
                    finding.fmt(f)?;
                }
                Ok(())
            }
            Self::Usage(message) => f.write_str(message),
        }
    }
}

pub type Outcome<T = ()> = Result<T, Stop>;

/// The process exit status for a finished command.
#[must_use]
pub fn exit_status(outcome: &Outcome) -> u8 {
    match outcome {
        Ok(()) => 0,
        Err(stop) => stop.status(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn success_exits_zero() {
        assert_eq!(exit_status(&Ok(())), 0);
    }

    #[test]
    fn a_refusal_exits_one_with_the_tool_named() {
        let stop = Stop::refused("no");
        assert_eq!(stop.to_string(), "worktree: no");
        assert_eq!(exit_status(&Err(stop)), 1);
    }

    #[test]
    fn a_usage_error_exits_two() {
        assert_eq!(exit_status(&Err(Stop::Usage("bad".into()))), 2);
    }

    fn kinds(outcome: &Outcome) -> Vec<&'static str> {
        match outcome {
            Err(Stop::Found(findings)) => findings.iter().map(Finding::kind_name).collect(),
            Err(Stop::Usage(_)) | Ok(()) => Vec::new(),
        }
    }

    #[test]
    fn a_refusal_outranks_a_check_that_could_not_run_and_both_are_named_in_order() {
        let mut checks = Checks::default();
        checks.keep::<()>(Err(CannotTell::new("could not read")));
        checks.keep::<()>(Err(Stop::refused_as(RefusalKind::Dirty, "changed")));
        let outcome = checks.finish();
        assert_eq!(kinds(&outcome), ["could_not_check", "dirty"]);
        assert_eq!(exit_status(&outcome), 1);
    }

    #[test]
    fn checks_that_could_not_run_and_found_no_refusal_exit_three_naming_each() {
        let mut checks = Checks::default();
        checks.keep::<()>(Err(CannotTell::new("first")));
        checks.keep::<()>(Err(CannotTell::new("second")));
        let outcome = checks.finish();
        assert_eq!(kinds(&outcome), ["could_not_check", "could_not_check"]);
        assert_eq!(exit_status(&outcome), 3);
    }

    #[test]
    fn checks_that_found_nothing_succeed_and_hand_back_what_they_read() {
        let mut checks = Checks::default();
        assert_eq!(checks.keep(Ok::<_, Stop>(7)), Some(7));
        assert_eq!(checks.finish(), Ok(()));
    }

    #[test]
    fn could_not_check_exits_three_through_question_mark() {
        fn inner() -> Result<(), CannotTell> {
            Err(CannotTell::new("cannot inspect"))
        }
        fn outer() -> Outcome {
            inner()?;
            Ok(())
        }
        let outcome = outer();
        assert_eq!(exit_status(&outcome), 3);
        assert_eq!(outcome.unwrap_err().to_string(), "cannot inspect");
    }
}
