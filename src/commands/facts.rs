//! What `status` reads about a checkout beyond whether it may be removed: where its work
//! stands. Every reader asks git a question and changes nothing: nothing is fetched, and
//! what git cannot answer is [`CannotTell`], never a default.

use std::path::Path;

use serde::Serialize;

use crate::commands::remove::{adds_nothing, is_default_branch, upstream_remote};
use crate::git::{Git, shown};
use crate::outcome::CannotTell;
use crate::worktree::Checkout;

/// Where a checkout's work stands. Each `None` is a question that does not apply.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Standing {
    /// Whether the work is on the default branch.
    pub landed: Option<bool>,
    pub ahead_behind: AheadBehind,
    /// Whether the branch's configured upstream no longer exists. `None` when detached.
    pub upstream_gone: Option<bool>,
}

/// How far HEAD is from the default branch and from the branch's upstream.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct AheadBehind {
    pub default: Option<Counts>,
    pub upstream: Option<Counts>,
}

/// Commits HEAD has that the other does not (`ahead`), and the reverse (`behind`).
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub ahead: u64,
    pub behind: u64,
}

/// A branch's upstream, as configured and as last fetched.
enum Upstream {
    None,
    Gone,
    At(String),
}

/// Reads where the work in `checkout`, on `branch` (empty when detached), stands.
pub fn standing(checkout: &Checkout, branch: &str) -> Result<Standing, CannotTell> {
    let main = &checkout.main_checkout;
    let head = head_commit(checkout)?;
    let default = default_branch(main, branch)?;
    let landed = match (&head, &default) {
        (Some(head), Some(default)) if !is_default_branch(main, branch)? => {
            Some(landed(checkout, head, default)?)
        }
        _ => None,
    };
    let upstream = if branch.is_empty() {
        None
    } else {
        Some(upstream(main, branch)?)
    };
    let between = |other: &str| match &head {
        Some(_) => counts(&checkout.path, other).map(Some),
        None => Ok(None),
    };
    let ahead_behind = AheadBehind {
        default: match &default {
            Some(default) => between(default)?,
            None => None,
        },
        upstream: match &upstream {
            Some(Upstream::At(reference)) => between(reference)?,
            _ => None,
        },
    };
    Ok(Standing {
        landed,
        ahead_behind,
        upstream_gone: upstream.map(|upstream| matches!(upstream, Upstream::Gone)),
    })
}

/// The branch's upstream: none configured, configured but deleted, or the ref it is at.
fn upstream(main: &Path, branch: &str) -> Result<Upstream, CannotTell> {
    let local = format!("refs/heads/{branch}");
    let found = Git::at(
        main,
        [
            "for-each-ref",
            "--format=%(upstream)%00%(upstream:track,nobracket)",
            local.as_str(),
        ],
    )
    .probe(main)?;
    let found = shown(&found);
    let (reference, track) = found.split_once('\0').unwrap_or((found.as_str(), ""));
    Ok(if reference.is_empty() {
        Upstream::None
    } else if track == "gone" {
        Upstream::Gone
    } else {
        Upstream::At(reference.to_owned())
    })
}

/// HEAD's distance from `other`, counted in the checkout.
fn counts(wt: &Path, other: &str) -> Result<Counts, CannotTell> {
    let range = format!("HEAD...{other}");
    let found = Git::at(wt, ["rev-list", "--left-right", "--count", range.as_str()]).probe(wt)?;
    let found = shown(&found);
    let mut numbers = found.split_whitespace().map(str::parse::<u64>);
    match (numbers.next(), numbers.next(), numbers.next()) {
        (Some(Ok(ahead)), Some(Ok(behind)), None) => Ok(Counts { ahead, behind }),
        _ => Err(CannotTell::new(format!(
            "worktree: cannot inspect {}: git rev-list gave {found:?} for {range}",
            wt.display()
        ))),
    }
}

/// The commit HEAD points at, or `None` on an unborn branch.
fn head_commit(checkout: &Checkout) -> Result<Option<String>, CannotTell> {
    let wt = &checkout.path;
    match Git::at(wt, ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).code_and_output(wt)? {
        (Some(0), commit) => Ok(Some(shown(&commit))),
        (Some(1), _) => Ok(None),
        _ => Err(CannotTell::new(format!(
            "worktree: cannot inspect {}: git rev-parse could not read HEAD",
            wt.display()
        ))),
    }
}

/// The ref work is measured against: the remote's default branch as last fetched, found
/// the way `remove` finds it, else the local default branch. `None` if neither exists.
fn default_branch(main: &Path, branch: &str) -> Result<Option<String>, CannotTell> {
    let remote = if branch.is_empty() {
        "origin".to_owned()
    } else {
        upstream_remote(main, branch)?
    };
    let head = format!("refs/remotes/{remote}/HEAD");
    match Git::at(main, ["symbolic-ref", "--quiet", head.as_str()]).code_and_output(main)? {
        (Some(0), target) => {
            let target = shown(&target);
            if ref_exists(main, &target)? {
                return Ok(Some(target));
            }
        }
        (Some(1), _) => {}
        _ => {
            return Err(CannotTell::new(format!(
                "worktree: cannot inspect {}: git symbolic-ref could not read {head}",
                main.display()
            )));
        }
    }
    let configured = Git::at(main, ["config", "--get", "init.defaultBranch"])
        .answer(main)?
        .map(|name| shown(&name));
    for name in configured
        .into_iter()
        .chain(["main".to_owned(), "master".to_owned()])
    {
        let local = format!("refs/heads/{name}");
        if ref_exists(main, &local)? {
            return Ok(Some(local));
        }
    }
    Ok(None)
}

fn ref_exists(dir: &Path, reference: &str) -> Result<bool, CannotTell> {
    match Git::at(dir, ["show-ref", "--verify", "--quiet", reference]).exit_code(dir)? {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(CannotTell::new(format!(
            "worktree: cannot inspect {}: git show-ref could not look up {reference}",
            dir.display()
        ))),
    }
}

/// Whether `head` is on `default`: an ancestor of it, or squashed or rebased into it, by
/// the same tree test `merged` uses.
fn landed(checkout: &Checkout, head: &str, default: &str) -> Result<bool, CannotTell> {
    let main = &checkout.main_checkout;
    match Git::at(main, ["merge-base", "--is-ancestor", head, default]).exit_code(main)? {
        Some(0) => Ok(true),
        Some(1) => adds_nothing(main, &checkout.common, head, default),
        _ => Err(CannotTell::new(format!(
            "worktree: cannot inspect {}: git merge-base could not compare {head} with {default}",
            main.display()
        ))),
    }
}
