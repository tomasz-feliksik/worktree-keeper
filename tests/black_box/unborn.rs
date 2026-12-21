//! A worktree on an unborn branch: `git worktree add --orphan`, before its first commit.
//! Its branch has a name and no ref. It holds no commits, so removing it can lose only
//! what is in its files, and there is no branch for removal to delete.

use crate::support::{Sandbox, Worktree, exists, write};

fn unborn(s: &Sandbox, branch: &str) -> Worktree {
    let path = format!("{}/wt-{branch}", s.t);
    s.git(
        &s.main,
        &["worktree", "add", "-q", "--orphan", "-b", branch, &path],
    );
    let gitdir = s.git(&path, &["rev-parse", "--absolute-git-dir"]);
    Worktree { path, gitdir }
}

fn verdict(s: &Sandbox, wt: &Worktree) -> serde_json::Value {
    let ran = s.run(&["status", "--json", &wt.path]);
    serde_json::from_str::<serde_json::Value>(&ran.out).expect("status prints JSON")["worktrees"][0]
        .clone()
}

// An unborn, clean worktree is judged like any clean one: removable, with no branch to
// judge, and remove removes it without trying to delete a ref that is not there.
#[test]
fn an_unborn_clean_worktree_is_removable_and_leaves_no_branch_to_delete() {
    let s = Sandbox::with_project();
    for force in [false, true] {
        let branch = if force { "fresh-forced" } else { "fresh" };
        let wt = unborn(&s, branch);
        let row = verdict(&s, &wt);
        assert_eq!(row["verdict"], "removable", "{row}");
        assert_eq!(row["merged"], serde_json::Value::Null, "{row}");
        s.run(&["check", &wt.path]).rc(0);

        let mut args = vec!["remove"];
        if force {
            args.push("--force");
        }
        args.push(&wt.path);
        let removed = s.run_in(&s.main, &args);
        removed.rc(0);
        removed.out_has("no branch to delete");
        assert!(!exists(&wt.path), "the worktree is still there");
        assert!(
            !s.git_ok(
                &s.main,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}")
                ]
            ),
            "a branch {branch} appeared"
        );
    }
}

// A branch elsewhere that only shares the unborn branch's name is not this worktree's
// work, so --delete-remote leaves it on the remote.
#[test]
fn delete_remote_spares_a_remote_branch_the_unborn_worktree_never_held() {
    let s = Sandbox::with_project();
    let seed = format!("{}/project-seed", s.t);
    s.git(&seed, &["push", "-q", "origin", "main:fresh"]);
    let wt = unborn(&s, "fresh");
    let removed = s.run_in(&s.main, &["remove", "--delete-remote", &wt.path]);
    removed.rc(0);
    assert!(!exists(&wt.path), "the worktree is still there");
    assert!(
        s.git_ok(
            &seed,
            &["ls-remote", "--exit-code", "origin", "refs/heads/fresh"]
        ),
        "origin's fresh was deleted"
    );
}

// What an unborn worktree holds is in its files alone, and it is still refused while they
// hold anything, untracked or staged.
#[test]
fn an_unborn_worktree_with_untracked_or_staged_files_is_refused_as_dirty() {
    let s = Sandbox::with_project();
    let wt = unborn(&s, "fresh");
    write(format!("{}/draft", wt.path), "not yet committed");
    for state in ["untracked", "staged"] {
        if state == "staged" {
            s.git(&wt.path, &["add", "draft"]);
        }
        let row = verdict(&s, &wt);
        assert_eq!(row["verdict"], "refused", "{state}: {row}");
        let kinds: Vec<&str> = row["reasons"]
            .as_array()
            .expect("reasons is an array")
            .iter()
            .map(|reason| reason["kind"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(kinds, ["dirty"], "{state}: {row}");
        s.run_in(&s.main, &["remove", &wt.path]).rc(1);
        assert!(
            exists(format!("{}/draft", wt.path)),
            "{state}: the file is gone"
        );
    }
}

// Only a branch with no ref is unborn. A branch that exists and still cannot be compared
// is a check that could not run: unknown, and remove exits 3 with nothing touched.
#[test]
fn a_branch_that_exists_and_cannot_be_compared_is_still_could_not_check() {
    let s = Sandbox::with_project();
    let wt = s.worktree("work");
    write(format!("{}/work", wt.path), "work");
    s.git(&wt.path, &["add", "work"]);
    s.git(&wt.path, &["commit", "-qm", "work"]);
    s.git(&wt.path, &["push", "-q", "-u", "origin", "work"]);
    // The upstream resolves, to an object the repository does not have.
    write(
        format!("{}/.git/refs/remotes/origin/work", s.main),
        "1234567890123456789012345678901234567890\n",
    );

    let row = verdict(&s, &wt);
    assert_eq!(row["verdict"], "unknown", "{row}");
    s.run_in(&s.main, &["remove", &wt.path]).rc(3);
    assert!(exists(&wt.path), "the worktree was removed");
}
