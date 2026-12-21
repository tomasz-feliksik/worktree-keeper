//! `status`: a repository's worktrees, or a directory's, and whether each could be removed.
//! Changes nothing. Anything that could not be read is `null` in the JSON and makes the
//! verdict `unknown`, never `removable`. See docs/json-schema.md.

mod text;

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::commands::check::{Format, Reason, SCHEMA_VERSION, Verdict};
use crate::commands::facts::{self, AheadBehind, Changes};
use crate::commands::guard::{self, OwnChanges, Rules, RunningProcesses};
use crate::commands::remove::{Merged, merged_state, on_default_branch, refuse_unmerged_branch};
use crate::commands::sweep;
use crate::git::{Git, shown};
use crate::in_use::{self, Holder};
use crate::outcome::{CannotTell, Checks, Finding, Outcome};
use crate::paths::{self, cannot_read};
use crate::placement;
use crate::say;
use crate::submodules;
use crate::worktree::{Checkout, LinkedWorktree, parent_of};

/// The rules `worktree remove` applies with no options.
const PLAIN_REMOVE: Rules = Rules {
    own_changes: OwnChanges::MustBeClean,
    running: RunningProcesses::Refuse,
};

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    worktrees: Vec<Row>,
}

#[derive(Debug, Serialize)]
struct Row {
    role: Role,
    path: String,
    repo: Option<String>,
    branch: Option<String>,
    dirty: Option<bool>,
    changes: Option<Changes>,
    unpushed: Option<bool>,
    merged: Option<bool>,
    landed: Option<bool>,
    ahead_behind: Option<AheadBehind>,
    upstream_gone: Option<bool>,
    last_commit: Option<String>,
    /// `last_commit` in seconds since the epoch, for the text view's age.
    #[serde(skip)]
    committed_at: Option<i64>,
    /// HEAD was read and is on no branch.
    #[serde(skip)]
    detached: bool,
    locked: Option<String>,
    in_use: Option<Vec<ProcessRow>>,
    verdict: Verdict,
    reasons: Vec<Reason>,
}

/// What a row is: the repository's main checkout, one of its linked worktrees, or a
/// directory whose `.git` file points at a git directory that is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    Main,
    Linked,
    Orphan,
}

#[derive(Debug, Serialize)]
struct ProcessRow {
    pid: u32,
    name: String,
}

impl From<Holder> for ProcessRow {
    fn from(holder: Holder) -> Self {
        Self {
            pid: holder.pid,
            name: holder.name,
        }
    }
}

pub fn run(path: Option<PathBuf>, format: Format) -> Outcome {
    let rows = rows_for(path)?;
    let unknown = rows
        .iter()
        .filter(|row| row.verdict == Verdict::Unknown)
        .count();
    match format {
        Format::Json => say::print_json(&Report {
            schema_version: SCHEMA_VERSION,
            worktrees: rows,
        })?,
        Format::Text => print_text(&rows),
    }
    if unknown > 0 {
        return Err(CannotTell::new(format!(
            "worktree: could not read the state of {unknown} worktree(s), so they are unknown rather than safe"
        ))
        .into());
    }
    Ok(())
}

/// A path that is a worktree shows only it, and any other directory is surveyed. With no
/// path: the main checkout first, then this repository's linked worktrees, wherever they
/// live, and any orphans beside them.
fn rows_for(path: Option<PathBuf>) -> Outcome<Vec<Row>> {
    let Some(path) = path else {
        let common = placement::common_here()?;
        let found = survey_if_present(&placement::dir_for(&common)?)?;
        let main = parent_of(&common)?;
        let live = placement::linked_worktrees(&main)?;
        let mut rows = vec![row_for_live(&main)];
        rows.extend(rows_of(&live, &found.orphans));
        return Ok(rows);
    };
    if paths::exists(&path.join(".git"))? {
        return Ok(vec![row_for_live(&path)]);
    }
    let found = survey_if_present(&path)?;
    Ok(rows_of(&found.live, &found.orphans))
}

fn survey_if_present(dir: &Path) -> Outcome<sweep::Found> {
    if !paths::is_dir(dir)? {
        return Ok(sweep::Found::default());
    }
    let dir = dir
        .canonicalize()
        .map_err(|error| cannot_read(dir, &error))?;
    Ok(sweep::survey(&dir)?)
}

fn rows_of(live: &[PathBuf], orphans: &[PathBuf]) -> Vec<Row> {
    let mut rows: Vec<Row> = live.iter().map(|path| row_for_live(path)).collect();
    rows.extend(orphans.iter().map(|path| row_for_orphan(path)));
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows
}

fn row_for_orphan(path: &Path) -> Row {
    let reason = Reason {
        kind: "orphan".to_owned(),
        message: format!(
            "{} has a .git file whose gitdir is gone; inspect it by hand",
            path.display()
        ),
        fix: None,
    };
    unreadable_row(path, Role::Orphan, vec![reason])
}

fn unreadable_row(path: &Path, role: Role, reasons: Vec<Reason>) -> Row {
    Row {
        role,
        path: path.display().to_string(),
        repo: None,
        branch: None,
        dirty: None,
        changes: None,
        unpushed: None,
        merged: None,
        landed: None,
        ahead_behind: None,
        upstream_gone: None,
        last_commit: None,
        committed_at: None,
        detached: false,
        locked: None,
        in_use: None,
        verdict: Verdict::Unknown,
        reasons,
    }
}

/// A checkout's facts are read whether or not it may be removed: the main checkout is
/// refused as a whole, and still shows its branch and state.
fn row_for_live(path: &Path) -> Row {
    let checkout = match Checkout::resolve(path) {
        Ok(checkout) => checkout,
        Err(stop) => {
            // Git listed it, or it holds a .git that resolves: a worktree it could not read.
            let mut row = unreadable_row(path, Role::Linked, Reason::all(&stop));
            row.verdict = Verdict::of(&stop);
            return row;
        }
    };
    let role = if checkout.is_main() {
        Role::Main
    } else {
        Role::Linked
    };
    let wt = checkout.path.clone();
    let main_checkout = checkout.main_checkout.clone();
    let branch = Git::at(&wt, ["branch", "--show-current"])
        .probe(&wt)
        .map(|name| shown(&name));
    // One `git status`, so `dirty` and `changes` cannot disagree.
    let status = guard::status(&wt).ok();
    let dirty = status.as_ref().map(|found| !found.is_empty());
    let changes = status.as_deref().map(facts::changes);
    let unpushed = holds_unpushed(&checkout.gitdir).ok();
    let in_use = in_use::holders(&wt).ok();
    let standing = branch
        .as_ref()
        .ok()
        .and_then(|name| facts::standing(&checkout, name).ok());
    let (locked, merged, answer) = match checkout.linked() {
        Ok(worktree) => (
            guard::lock_reason(&worktree),
            branch
                .as_ref()
                .ok()
                .and_then(|name| merged_state(&worktree, name).ok()),
            verdict_of(&worktree),
        ),
        // The main checkout is never locked, and has no branch removal could delete.
        Err(stop) => (Ok(None), Some(Merged::NoBranch), Err(stop)),
    };
    let facets = Facets {
        dirty,
        unpushed,
        in_use,
        locked,
        merged,
        branch_known: branch.is_ok(),
        standing_known: standing.is_some(),
    };
    let (verdict, reasons) = settle(answer, &facets);
    let Facets {
        dirty,
        unpushed,
        in_use,
        locked,
        merged,
        ..
    } = facets;
    Row {
        role,
        path: wt.display().to_string(),
        repo: Some(main_checkout.display().to_string()),
        detached: branch.as_ref().is_ok_and(String::is_empty),
        branch: branch.ok().filter(|name| !name.is_empty()),
        dirty,
        changes,
        unpushed,
        merged: match merged {
            Some(Merged::Yes | Merged::Integrated) => Some(true),
            Some(Merged::No) => Some(false),
            Some(Merged::NoBranch) | None => None,
        },
        landed: standing.as_ref().and_then(|standing| standing.landed),
        upstream_gone: standing
            .as_ref()
            .and_then(|standing| standing.upstream_gone),
        last_commit: standing
            .as_ref()
            .and_then(|standing| standing.last_commit.as_ref())
            .map(|time| time.iso.clone()),
        committed_at: standing
            .as_ref()
            .and_then(|standing| standing.last_commit.as_ref())
            .map(|time| time.unix),
        ahead_behind: standing.map(|standing| standing.ahead_behind),
        locked: locked.ok().flatten(),
        in_use: in_use.map(|holders| holders.into_iter().map(ProcessRow::from).collect()),
        verdict,
        reasons,
    }
}

struct Facets {
    dirty: Option<bool>,
    unpushed: Option<bool>,
    in_use: Option<Vec<Holder>>,
    locked: Result<Option<String>, CannotTell>,
    merged: Option<Merged>,
    branch_known: bool,
    /// Where the work stands: `landed` and the fields read with it.
    standing_known: bool,
}

impl Facets {
    /// Whether anything shown could not be read.
    fn any_unread(&self) -> bool {
        self.dirty.is_none()
            || self.unpushed.is_none()
            || self.in_use.is_none()
            || self.locked.is_err()
            || self.merged.is_none()
            || !self.branch_known
            || !self.standing_known
    }
}

/// What `worktree remove` with no options would say, short of acting.
fn verdict_of(worktree: &LinkedWorktree) -> Outcome {
    let mut checks = Checks::default();
    checks.keep(guard::assess(worktree, PLAIN_REMOVE));
    // Removal keeps the default branch, so whether it is merged decides nothing.
    if checks.keep(on_default_branch(worktree)) == Some(false) {
        checks.keep(refuse_unmerged_branch(worktree));
    }
    checks.finish()
}

/// A verdict can only be `removable` if everything shown beside it was read, and a fact
/// that could not be read is named whatever the checks answered, so that a row with no
/// `could_not_check` reason read everything it shows.
fn settle(answer: Outcome, facets: &Facets) -> (Verdict, Vec<Reason>) {
    let unread = facets.any_unread().then(|| {
        Reason::of(&Finding::CannotTell(CannotTell::new(
            "part of this worktree's state could not be read",
        )))
    });
    match answer {
        Err(stop) => {
            let mut reasons = Reason::all(&stop);
            reasons.extend(unread);
            (Verdict::of(&stop), reasons)
        }
        Ok(()) => match unread {
            Some(reason) => (Verdict::Unknown, vec![reason]),
            None => (Verdict::Removable, Vec::new()),
        },
    }
}

fn holds_unpushed(gitdir: &Path) -> Result<bool, CannotTell> {
    for clone in submodules::module_gitdirs(gitdir)? {
        if !submodules::unpushed(&clone)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn print_text(rows: &[Row]) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        });
    for line in text::render(rows, now) {
        say::print_text_line(&line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outcome::Stop;

    fn all_read() -> Facets {
        Facets {
            dirty: Some(false),
            unpushed: Some(false),
            in_use: Some(Vec::new()),
            locked: Ok(None),
            merged: Some(Merged::Yes),
            branch_known: true,
            standing_known: true,
        }
    }

    #[test]
    fn a_clean_answer_with_everything_read_is_removable() {
        assert_eq!(settle(Ok(()), &all_read()).0, Verdict::Removable);
    }

    #[test]
    fn a_clean_answer_with_anything_unread_is_unknown_never_removable() {
        let cases: [fn(&mut Facets); 7] = [
            |facets| facets.dirty = None,
            |facets| facets.unpushed = None,
            |facets| facets.in_use = None,
            |facets| facets.locked = Err(CannotTell::new("x")),
            |facets| facets.merged = None,
            |facets| facets.branch_known = false,
            |facets| facets.standing_known = false,
        ];
        for break_one in cases {
            let mut facets = all_read();
            break_one(&mut facets);
            let (verdict, reasons) = settle(Ok(()), &facets);
            assert_eq!(verdict, Verdict::Unknown);
            assert_eq!(reasons[0].kind, "could_not_check");
        }
    }

    #[test]
    fn a_refusal_and_could_not_check_keep_their_own_verdicts() {
        let refused = settle(Err(Stop::refused("no")), &all_read());
        assert_eq!(refused.0, Verdict::Refused);
        let unknown = settle(Err(CannotTell::new("?").into()), &all_read());
        assert_eq!(unknown.0, Verdict::Unknown);
    }

    #[test]
    fn a_refusal_beside_an_unread_fact_names_both_and_stays_refused() {
        let mut facets = all_read();
        facets.standing_known = false;
        let (verdict, reasons) = settle(Err(Stop::refused("no")), &facets);
        assert_eq!(verdict, Verdict::Refused);
        let kinds: Vec<&str> = reasons.iter().map(|reason| reason.kind.as_str()).collect();
        assert_eq!(kinds, ["other", "could_not_check"]);
    }
}
