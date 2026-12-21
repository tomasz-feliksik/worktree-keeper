//! The `--json` contract in docs/json-schema.md, through the real binary.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct Repo {
    dir: PathBuf,
}

impl Repo {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wk-json-{}-{name}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(dir.join("main")).unwrap();
        let repo = Self { dir };
        repo.git(&["init", "-q", "-b", "main"]);
        fs::write(repo.main().join("README"), "x").unwrap();
        repo.git(&["add", "README"]);
        repo.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "init",
        ]);
        repo.git(&["worktree", "add", "-q", "-b", "work", "../wt"]);
        repo
    }

    fn main(&self) -> PathBuf {
        self.dir.join("main")
    }

    fn worktree(&self) -> PathBuf {
        self.dir.join("wt")
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(self.main())
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    /// A submodule clone whose state cannot be read, so the unpushed check cannot run.
    fn break_a_clone(&self) {
        let clone = self.main().join(".git/worktrees/wt/modules/sub");
        fs::create_dir_all(clone.join("objects")).unwrap();
        fs::create_dir_all(clone.join("refs")).unwrap();
        fs::write(clone.join("HEAD"), "garbage\n").unwrap();
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.dir));
    }
}

fn worktree(args: &[&str], path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_worktree"))
        .args(args)
        .arg(path)
        .output()
        .unwrap()
}

fn document(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not one JSON document ({error}): {output:?}"))
}

#[test]
fn check_says_removable_with_no_reasons_and_exits_zero() {
    let repo = Repo::new("removable");
    let output = worktree(&["check", "--json"], &repo.worktree());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["verdict"], "removable");
    assert_eq!(json["reasons"], serde_json::json!([]));
    assert!(json["path"].as_str().unwrap().ends_with("/wt"));
}

#[test]
fn check_names_the_kind_of_a_refusal_and_exits_one() {
    let repo = Repo::new("refused");
    fs::write(repo.worktree().join("scratch"), "x").unwrap();
    let output = worktree(&["check", "--json"], &repo.worktree());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(json["verdict"], "refused");
    assert_eq!(json["reasons"][0]["kind"], "dirty");
    assert!(
        json["reasons"][0]["message"]
            .as_str()
            .unwrap()
            .contains("uncommitted")
    );
}

#[test]
fn check_calls_the_main_checkout_what_it_is() {
    let repo = Repo::new("main");
    let output = worktree(&["check", "--json"], &repo.main());
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(document(&output)["reasons"][0]["kind"], "main_worktree");
}

#[test]
fn check_that_could_not_look_says_unknown_and_exits_three() {
    let repo = Repo::new("unknown");
    repo.break_a_clone();
    let output = worktree(&["check", "--json"], &repo.worktree());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(3), "{json}");
    assert_eq!(json["verdict"], "unknown");
    assert_eq!(json["reasons"][0]["kind"], "could_not_check");
}

#[test]
fn check_force_accepts_a_dirty_worktree_as_guard_does() {
    let repo = Repo::new("force");
    fs::write(repo.worktree().join("scratch"), "x").unwrap();
    let output = worktree(&["check", "--json", "--force"], &repo.worktree());
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(document(&output)["verdict"], "removable");
}

#[test]
fn status_reports_every_field_of_a_worktree() {
    let repo = Repo::new("status");
    let output = worktree(&["status", "--json"], &repo.worktree());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(0), "{json}");
    assert_eq!(json["schema_version"], 1);
    let row = &json["worktrees"][0];
    assert!(row["path"].as_str().unwrap().ends_with("/wt"));
    assert!(row["repo"].as_str().unwrap().ends_with("/main"));
    assert_eq!(row["branch"], "work");
    assert_eq!(row["dirty"], false);
    assert_eq!(row["unpushed"], false);
    assert_eq!(row["merged"], true);
    assert_eq!(row["locked"], Value::Null);
    assert_eq!(row["in_use"], serde_json::json!([]));
    assert_eq!(row["verdict"], "removable");
}

#[test]
fn status_counts_an_unmerged_branch_as_a_refusal_but_still_exits_zero() {
    let repo = Repo::new("unmerged");
    let wt = repo.worktree();
    fs::write(wt.join("new"), "x").unwrap();
    for args in [
        vec!["add", "new"],
        vec![
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "work",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&wt)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let output = worktree(&["status", "--json"], &wt);
    let json = document(&output);
    assert_eq!(output.status.code(), Some(0));
    let row = &json["worktrees"][0];
    assert_eq!(row["merged"], false);
    assert_eq!(row["verdict"], "refused");
    assert_eq!(row["reasons"][0]["kind"], "unmerged_branch");
}

#[test]
fn status_that_could_not_read_a_worktree_is_unknown_never_safe_and_exits_three() {
    let repo = Repo::new("status-unknown");
    repo.break_a_clone();
    let output = worktree(&["status", "--json"], &repo.worktree());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(3), "{json}");
    let row = &json["worktrees"][0];
    assert_eq!(row["verdict"], "unknown");
    assert_eq!(row["unpushed"], Value::Null, "unread is null, never false");
    assert_eq!(row["reasons"][0]["kind"], "could_not_check");
}

#[test]
fn status_reports_a_lock_and_its_reason() {
    let repo = Repo::new("locked");
    let lock = worktree(&["lock", "--reason", "agent-7"], &repo.worktree());
    assert_eq!(lock.status.code(), Some(0));
    let json = document(&worktree(&["status", "--json"], &repo.worktree()));
    let row = &json["worktrees"][0];
    assert_eq!(row["locked"], "agent-7");
    assert_eq!(row["reasons"][0]["kind"], "locked");
}

#[test]
fn move_json_names_from_and_to() {
    let repo = Repo::new("move");
    let output = worktree(&["move", "--json"], &repo.worktree());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(0), "{json}");
    assert_eq!(json["schema_version"], 1);
    assert!(json["moved"]["from"].as_str().unwrap().ends_with("/wt"));
    assert!(
        json["moved"]["to"]
            .as_str()
            .unwrap()
            .ends_with("/main.worktrees/wt")
    );
    assert_eq!(json["reasons"], serde_json::json!([]));
}

#[test]
fn move_json_lists_ignored_entries_that_hold_the_old_path() {
    let repo = Repo::new("move-stale");
    let old = repo.worktree().canonicalize().unwrap();
    fs::write(repo.main().join(".git/info/exclude"), "out/\n").unwrap();
    fs::create_dir(old.join("out")).unwrap();
    fs::write(old.join("out/paths"), old.display().to_string()).unwrap();

    let output = worktree(&["move", "--json"], &old);

    let json = document(&output);
    assert_eq!(output.status.code(), Some(0), "{json}");
    assert_eq!(
        json["moved"]["stale"],
        serde_json::json!([{ "entry": "out/", "file": "out/paths" }])
    );
}

#[test]
fn move_json_names_no_stale_entry_when_none_holds_the_path() {
    let repo = Repo::new("move-clean");
    let output = worktree(&["move", "--json"], &repo.worktree());
    let json = document(&output);
    assert_eq!(json["moved"]["stale"], serde_json::json!([]), "{json}");
}

#[test]
fn move_json_moved_is_null_when_already_placed() {
    let repo = Repo::new("move-placed");
    assert_eq!(worktree(&["move"], &repo.worktree()).status.code(), Some(0));
    let placed = repo.dir.join("main.worktrees/wt");
    let output = worktree(&["move", "--json"], &placed);
    let json = document(&output);
    assert_eq!(output.status.code(), Some(0), "{json}");
    assert_eq!(json["moved"], Value::Null);
}

#[test]
fn move_json_reports_a_refusal_with_its_kind() {
    let repo = Repo::new("move-main");
    let output = worktree(&["move", "--json"], &repo.main());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(1), "{json}");
    assert_eq!(json["moved"], Value::Null);
    assert_eq!(json["reasons"][0]["kind"], "main_worktree");
}

#[test]
fn status_names_every_reason_with_the_unmerged_branch_last() {
    let repo = Repo::new("every-reason");
    let wt = repo.worktree();
    fs::write(wt.join("new"), "x").unwrap();
    for args in [
        vec!["add", "new"],
        vec![
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "work",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&wt)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    fs::write(wt.join("scratch"), "x").unwrap();
    let output = worktree(&["status", "--json"], &wt);
    let json = document(&output);
    assert_eq!(output.status.code(), Some(0), "{json}");
    let row = &json["worktrees"][0];
    assert_eq!(row["verdict"], "refused");
    let kinds: Vec<&str> = row["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["dirty", "unmerged_branch"], "{json}");
}

#[test]
fn status_of_the_main_checkout_names_its_branch_and_state() {
    let repo = Repo::new("main-row");
    let output = worktree(&["status", "--json"], &repo.main());
    let json = document(&output);
    assert_eq!(output.status.code(), Some(0), "{json}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let row = &json["worktrees"][0];
    assert_eq!(row["branch"], "main", "{json}");
    assert_eq!(row["dirty"], false, "{json}");
    assert_eq!(row["unpushed"], false, "{json}");
    assert_eq!(row["verdict"], "refused");
    assert_eq!(row["reasons"][0]["kind"], "main_worktree");
}

/// `worktree <args>` run from inside `dir`, with no path argument.
fn worktree_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_worktree"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

#[test]
fn status_lists_the_main_checkout_first_from_either_side() {
    let repo = Repo::new("main-first");
    for from in [repo.main(), repo.worktree()] {
        let output = worktree_in(&from, &["status", "--json"]);
        let json = document(&output);
        assert_eq!(output.status.code(), Some(0), "{json}");
        let rows = json["worktrees"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{json}");
        assert_eq!(rows[0]["role"], "main", "{json}");
        assert!(rows[0]["path"].as_str().unwrap().ends_with("/main"));
        assert_eq!(rows[0]["branch"], "main");
        assert_eq!(rows[0]["verdict"], "refused");
        assert_eq!(rows[0]["reasons"][0]["kind"], "main_worktree");
        assert_eq!(rows[1]["role"], "linked", "{json}");
        assert_eq!(rows[1]["verdict"], "removable", "{json}");
    }
}

#[test]
fn status_lists_the_main_checkout_first_in_text_too() {
    let repo = Repo::new("main-first-text");
    let output = worktree_in(&repo.worktree(), &["status"]);
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = text.lines().filter(|line| line.contains('/')).collect();
    assert!(lines[0].contains("/main"), "{text}");
    assert!(lines[1].contains("/wt"), "{text}");
}

#[test]
fn status_calls_a_directory_with_a_dangling_git_file_an_orphan() {
    let repo = Repo::new("orphan-role");
    let pool = repo.dir.join("pool");
    fs::create_dir_all(pool.join("lost")).unwrap();
    fs::write(pool.join("lost/.git"), "gitdir: /nonexistent/nowhere\n").unwrap();
    let json = document(&worktree(&["status", "--json"], &pool));
    assert_eq!(json["worktrees"][0]["role"], "orphan", "{json}");
}

/// `git` in `dir` as a fixed author, so that commits need no configuration.
fn git_in(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

impl Repo {
    /// A bare `origin` holding `main`, with its remote HEAD set, as a clone has.
    fn with_origin(name: &str) -> Self {
        let repo = Self::new(name);
        let origin = repo.dir.join("origin.git");
        git_in(&repo.dir, &["init", "-q", "--bare", "origin.git"]);
        let main = repo.main();
        git_in(
            &main,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git_in(&main, &["push", "-q", "-u", "origin", "main"]);
        git_in(&main, &["remote", "set-head", "origin", "main"]);
        repo
    }

    /// A commit on the worktree's branch.
    fn commit_in_worktree(&self, file: &str) {
        let wt = self.worktree();
        fs::write(wt.join(file), file).unwrap();
        git_in(&wt, &["add", file]);
        git_in(&wt, &["commit", "-qm", file]);
    }
}

/// The one row `status --json <dir>` gives for a checkout.
fn status_row(dir: &Path) -> Value {
    let output = worktree(&["status", "--json"], dir);
    document(&output)["worktrees"][0].clone()
}

#[test]
fn a_pushed_branch_that_never_reached_the_default_branch_is_merged_but_not_landed() {
    let repo = Repo::with_origin("landed-pushed");
    repo.commit_in_worktree("work");
    git_in(&repo.worktree(), &["push", "-q", "-u", "origin", "work"]);
    let row = status_row(&repo.worktree());
    assert_eq!(row["merged"], true, "{row}");
    assert_eq!(row["landed"], false, "{row}");
}

#[test]
fn a_branch_merged_into_the_remote_default_branch_has_landed() {
    let repo = Repo::with_origin("landed-merged");
    repo.commit_in_worktree("work");
    git_in(&repo.main(), &["push", "-q", "origin", "work:main"]);
    git_in(&repo.main(), &["fetch", "-q", "origin"]);
    assert_eq!(status_row(&repo.worktree())["landed"], true);
}

#[test]
fn a_squashed_branch_has_landed_by_its_tree() {
    let repo = Repo::with_origin("landed-squash");
    repo.commit_in_worktree("one");
    repo.commit_in_worktree("two");
    let main = repo.main();
    git_in(&main, &["merge", "-q", "--squash", "work"]);
    git_in(&main, &["commit", "-qm", "squash"]);
    git_in(&main, &["push", "-q", "origin", "main"]);
    assert_eq!(status_row(&repo.worktree())["landed"], true);
}

#[test]
fn work_only_on_the_local_default_branch_has_not_landed_on_the_remote_one() {
    let repo = Repo::with_origin("landed-local");
    repo.commit_in_worktree("work");
    git_in(&repo.main(), &["merge", "-q", "--ff-only", "work"]);
    let row = status_row(&repo.worktree());
    assert_eq!(row["merged"], true, "{row}");
    assert_eq!(
        row["landed"], false,
        "the remote-tracking default branch decides: {row}"
    );
}

#[test]
fn without_a_remote_the_local_default_branch_decides_landed() {
    let repo = Repo::new("landed-no-remote");
    repo.commit_in_worktree("work");
    assert_eq!(status_row(&repo.worktree())["landed"], false);
    git_in(&repo.main(), &["merge", "-q", "--ff-only", "work"]);
    assert_eq!(status_row(&repo.worktree())["landed"], true);
}

// A candidate for the default branch that names no ref is passed over, never taken and
// never a reason to give up: the next one decides.
#[test]
fn a_remote_head_naming_a_branch_that_is_not_there_gives_way_to_the_local_default() {
    let repo = Repo::with_origin("default-dangling");
    repo.commit_in_worktree("work");
    let main = repo.main();
    git_in(
        &main,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/gone",
        ],
    );
    git_in(&main, &["merge", "-q", "--ff-only", "work"]);
    let row = status_row(&repo.worktree());
    assert_eq!(row["verdict"], "removable", "{row}");
    assert_eq!(row["landed"], true, "local main decides: {row}");
    assert_eq!(row["ahead_behind"]["default"], counts(0, 0), "{row}");
}

#[test]
fn a_configured_default_branch_that_does_not_exist_gives_way_to_main() {
    let repo = Repo::new("default-configured-missing");
    git_in(&repo.main(), &["config", "init.defaultBranch", "trunk"]);
    repo.commit_in_worktree("work");
    let row = status_row(&repo.worktree());
    assert_eq!(row["landed"], false, "{row}");
    assert_eq!(row["ahead_behind"]["default"], counts(1, 0), "{row}");
}

#[test]
fn landed_is_null_on_the_default_branch_itself() {
    let repo = Repo::with_origin("landed-default");
    let row = status_row(&repo.main());
    assert_eq!(row["branch"], "main");
    assert_eq!(row["landed"], Value::Null, "{row}");
}

#[test]
fn a_detached_head_lands_by_its_commit() {
    let repo = Repo::with_origin("landed-detached");
    let wt = repo.worktree();
    git_in(&wt, &["switch", "-q", "--detach"]);
    assert_eq!(status_row(&wt)["landed"], true);
    fs::write(wt.join("loose"), "x").unwrap();
    git_in(&wt, &["add", "loose"]);
    git_in(&wt, &["commit", "-qm", "loose"]);
    assert_eq!(status_row(&wt)["landed"], false);
}

fn counts(ahead: u64, behind: u64) -> Value {
    serde_json::json!({ "ahead": ahead, "behind": behind })
}

#[test]
fn ahead_behind_counts_against_the_default_branch_and_the_upstream() {
    let repo = Repo::with_origin("ahead-behind");
    let wt = repo.worktree();
    repo.commit_in_worktree("one");
    repo.commit_in_worktree("two");
    git_in(&wt, &["push", "-q", "-u", "origin", "work"]);
    repo.commit_in_worktree("three");
    let main = repo.main();
    fs::write(main.join("elsewhere"), "x").unwrap();
    git_in(&main, &["add", "elsewhere"]);
    git_in(&main, &["commit", "-qm", "elsewhere"]);
    git_in(&main, &["push", "-q", "origin", "main"]);

    let row = status_row(&wt);
    assert_eq!(row["ahead_behind"]["default"], counts(3, 1), "{row}");
    assert_eq!(row["ahead_behind"]["upstream"], counts(1, 0), "{row}");
    assert_eq!(row["upstream_gone"], false, "{row}");
}

#[test]
fn an_upstream_deleted_on_the_remote_is_gone() {
    let repo = Repo::with_origin("upstream-gone");
    let wt = repo.worktree();
    repo.commit_in_worktree("one");
    git_in(&wt, &["push", "-q", "-u", "origin", "work"]);
    git_in(&wt, &["push", "-q", "origin", "--delete", "work"]);
    let row = status_row(&wt);
    assert_eq!(row["upstream_gone"], true, "{row}");
    assert_eq!(row["ahead_behind"]["upstream"], Value::Null, "{row}");
    assert_eq!(row["ahead_behind"]["default"], counts(1, 0), "{row}");
}

#[test]
fn a_branch_with_no_upstream_has_none_and_it_is_not_gone() {
    let repo = Repo::with_origin("no-upstream");
    let row = status_row(&repo.worktree());
    assert_eq!(row["ahead_behind"]["default"], counts(0, 0), "{row}");
    assert_eq!(row["ahead_behind"]["upstream"], Value::Null, "{row}");
    assert_eq!(row["upstream_gone"], false, "{row}");
}

#[test]
fn a_detached_head_counts_against_the_default_branch_only() {
    let repo = Repo::with_origin("detached-counts");
    let wt = repo.worktree();
    git_in(&wt, &["switch", "-q", "--detach"]);
    fs::write(wt.join("loose"), "x").unwrap();
    git_in(&wt, &["add", "loose"]);
    git_in(&wt, &["commit", "-qm", "loose"]);
    let row = status_row(&wt);
    assert_eq!(row["ahead_behind"]["default"], counts(1, 0), "{row}");
    assert_eq!(row["ahead_behind"]["upstream"], Value::Null, "{row}");
    assert_eq!(row["upstream_gone"], Value::Null, "{row}");
}

fn changes(staged: u64, unstaged: u64, untracked: u64, conflicted: u64) -> Value {
    serde_json::json!({
        "staged": staged,
        "unstaged": unstaged,
        "untracked": untracked,
        "conflicted": conflicted,
    })
}

#[test]
fn changes_counts_what_is_uncommitted_by_kind() {
    let repo = Repo::new("changes");
    let wt = repo.worktree();
    assert_eq!(status_row(&wt)["changes"], changes(0, 0, 0, 0));
    fs::write(wt.join("staged"), "x").unwrap();
    git_in(&wt, &["add", "staged"]);
    fs::write(wt.join("README"), "edited").unwrap();
    fs::write(wt.join("loose-1"), "x").unwrap();
    fs::write(wt.join("loose-2"), "x").unwrap();
    let row = status_row(&wt);
    assert_eq!(row["changes"], changes(1, 1, 2, 0), "{row}");
    assert_eq!(row["dirty"], true);
}

#[test]
fn changes_counts_a_conflict_as_conflicted() {
    let repo = Repo::new("conflicted");
    let wt = repo.worktree();
    fs::write(wt.join("README"), "theirs").unwrap();
    git_in(&wt, &["commit", "-qam", "theirs"]);
    let main = repo.main();
    fs::write(main.join("README"), "ours").unwrap();
    git_in(&main, &["commit", "-qam", "ours"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(&wt)
        .args(["merge", "-q", "main"])
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .unwrap();
    assert!(!merge.status.success(), "the merge was meant to conflict");
    assert_eq!(status_row(&wt)["changes"], changes(0, 0, 0, 1));
}

#[test]
fn an_edit_git_status_hides_is_counted_as_unstaged() {
    let repo = Repo::new("hidden-change");
    let wt = repo.worktree();
    git_in(&wt, &["update-index", "--skip-worktree", "README"]);
    fs::write(wt.join("README"), "hidden").unwrap();
    let row = status_row(&wt);
    assert_eq!(row["dirty"], true, "{row}");
    assert_eq!(row["changes"], changes(0, 1, 0, 0), "{row}");
}

#[test]
fn last_commit_is_the_committer_date_of_head() {
    let repo = Repo::new("last-commit");
    let expected = git_in(&repo.main(), &["log", "-1", "--format=%cI", "HEAD"]);
    assert_eq!(status_row(&repo.main())["last_commit"], expected.as_str());

    // Authored long before it was committed, as a rebase or a cherry-pick leaves it.
    let wt = repo.worktree();
    fs::write(wt.join("picked"), "x").unwrap();
    git_in(&wt, &["add", "picked"]);
    let commit = Command::new("git")
        .arg("-C")
        .arg(&wt)
        .args(["commit", "-qm", "picked"])
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+00:00")
        .env("GIT_COMMITTER_DATE", "2024-06-01T12:00:00+00:00")
        .status()
        .unwrap();
    assert!(commit.success());
    let committed = git_in(&wt, &["log", "-1", "--format=%cI", "HEAD"]);
    assert!(committed.starts_with("2024-06-01T12:00:00"), "{committed}");
    let row = status_row(&wt);
    assert_eq!(row["last_commit"], committed.as_str(), "{row}");
}

#[test]
fn last_commit_is_null_on_an_unborn_branch() {
    let repo = Repo::new("unborn");
    git_in(
        &repo.main(),
        &[
            "worktree", "add", "-q", "--orphan", "-b", "fresh", "../fresh",
        ],
    );
    let row = status_row(&repo.dir.join("fresh"));
    assert_eq!(row["last_commit"], Value::Null, "{row}");
    assert!(
        row["ahead_behind"].is_object(),
        "where the work stands was read: {row}"
    );
}

/// Every reason carries `fix`, a command or null.
fn fixes(reasons: &Value) -> Vec<Value> {
    reasons
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| {
            assert!(
                reason.get("fix").is_some(),
                "a reason without fix: {reason}"
            );
            reason["fix"].clone()
        })
        .collect()
}

#[test]
fn a_lock_names_the_command_that_releases_it_and_a_choice_names_none() {
    let repo = Repo::new("fix");
    let wt = repo.worktree();
    let lock = worktree(&["lock", "--reason", "agent-7"], &wt);
    assert_eq!(lock.status.code(), Some(0));
    fs::write(wt.join("scratch"), "x").unwrap();
    let unlock = Value::from(format!(
        "worktree unlock {}",
        wt.canonicalize().unwrap().display()
    ));

    let check = document(&worktree(&["check", "--json"], &wt));
    assert_eq!(
        fixes(&check["reasons"]),
        [unlock.clone(), Value::Null],
        "{check}"
    );

    let status = status_row(&wt);
    assert_eq!(
        fixes(&status["reasons"]),
        [unlock.clone(), Value::Null],
        "{status}"
    );

    let moved = document(&worktree(&["move", "--json"], &wt));
    assert_eq!(fixes(&moved["reasons"])[0], unlock, "{moved}");
}

#[test]
fn the_main_checkout_reason_has_no_fix() {
    let repo = Repo::new("fix-main");
    let check = document(&worktree(&["check", "--json"], &repo.main()));
    assert_eq!(fixes(&check["reasons"]), [Value::Null]);
}
