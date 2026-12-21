# Internals

What the code cannot tell you: who calls this tool and what they rely on, the Git facts behind its odd-looking shapes,
and how its guarantees are tested. Read it before changing a command. Scope and decisions are in
[`project-overview.md`](./project-overview.md), and work is tracked in `bd`, starting with `bd ready`.

Read the comments on a function before changing it, too. Most of them record a failure measured on a real repository.

## Who calls this tool

These contracts live in `ai-harness`, not here, and nothing in this repository would fail if they broke.

| Caller                | How it calls                                            | What it relies on                                                                                                                                                                                      |
| --------------------- | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| workmux `post_create` | `worktree provision`, in the new worktree               | **A failed submodule init must not fail it.** The hook is fail-fast, so a failure leaves a half-created worktree (measured on workmux 0.1.240).                                                        |
| workmux `pre_remove`  | `worktree guard --ignore-in-use`, in the worktree       | A non-zero exit aborts removal, even under `workmux remove --force` (measured on 0.1.262). The hook's current directory is the worktree, from outside its window and from inside (measured on 0.1.278) |
| herdr create wrapper  | `path=$(worktree create "$branch" "$base")`             | **Stdout is only the path.** Git's output and all messages go to stderr                                                                                                                                |
| herdr remove wrapper  | `worktree remove "$path"`; a key adds `--ignore-in-use` | Exit status                                                                                                                                                                                            |
| The `bd` wrapper      | `worktree actor "$dir"`, with stderr discarded          | Prints the name or nothing, and stays quiet outside Git. It must not fail on a bad directory                                                                                                           |

**`provision` and failure.** Every step warns and exits 0, and `provision_never_fails_its_caller` holds that. The one
refusal is a path that is not a directory: no real hook passes one, there is no worktree to half-create, and exit 0
would hide a caller's typo.

**Placement.** `src/placement.rs` holds the one rule, and every command asks it. Worktrees that already live elsewhere
keep working: `guard` and `remove` take a path, and `status` lists what git has registered, wherever it is.

## In-use detection

Measured on 2026-11-05 against workmux 0.1.278 and tmux 3.8, and on 2026-11-06 against herdr 0.9.5, on an isolated
server through a real client's key bindings.

- **The check runs while panes are open in some callers.** `workmux remove` from outside the window closes the panes
  first, so the hook sees nothing. From inside the window the panes stay open during `pre_remove`, so an agent in a
  sibling pane is reported. A herdr popup binding is a child of the server rather than of the pane, so even the pane's
  own shell is reported, and a plain `guard` or `remove` from a key always refuses.
- **Popups differ from panes in two more ways.** A popup sets `HERDR_ACTIVE_WORKSPACE_ID`, not `HERDR_WORKSPACE_ID`, and
  it closes when its command exits, so a refusal disappears unless the command waits.
- **So a caller decides.** The refusal is correct when nothing owns those processes. A caller that closes its own panes
  passes `--ignore-in-use`, which leaves every other check in force. `--force` does not override it, on purpose: it
  accepts losing changes already made, not pulling a directory from under a working process.
- **The override leaves a record.** `guard` and `remove` with `--ignore-in-use` ask nothing, and print
  `still running: <name> (pid <pid>)` for each process they find. Neither stops a process: that stays with whoever
  closes the panes.
- **Only the caller's own chain is exempt:** its process and ancestors. A sibling shares an ancestor with the caller,
  and is exactly what this looks for, so excluding a process group or a whole subtree would defeat it.
- **An unreadable `/proc` entry does not count.** It is normally another user's process: 543 of 1334 on the machine
  measured, so treating it as "cannot tell" would mean always exit 3. Detection instead proves it works by reading its
  own entry, and exits 3 if it cannot.
- **macOS uses `lsof` and has not been run.** Its output parser has a unit test on Linux; the rest of that path is
  untested.

## Git facts the code depends on

Each of these was measured, and each looks wrong enough for someone to "fix" it. Dates and versions are in the comments
of [the Bash tool](#what-changed-from-the-bash-tool).

### Submodule clones

- Each linked worktree has its own clones under `<worktree gitdir>/modules`. A commit made in one exists nowhere else
  until pushed.
- `git worktree remove` refuses on the mere **existence** of that directory, even when empty. `--force` skips the
  refusal and deletes the clones unchecked. So the value of `guard` is the unpushed check, not getting past Git. **Never
  simplify it into `--force`.**
- `git submodule deinit` edits configuration **shared by every worktree**. Run in a linked worktree, it de-registers the
  main checkout's submodules. Empty the directory by hand instead.
- `submodule.recurse=true` does not initialise submodules on `git worktree add`. The test suite runs with it on, because
  real machines do.

### Finding unpushed commits

- The query is `log --oneline --all --not --remotes`. It needs `--all`, not `--branches`: a submodule normally sits on a
  detached HEAD, so its commits are on no branch, and a stash is work too.
- It needs `--work-tree=/`. After a deinit, a nested submodule's git directory keeps `core.worktree` pointing at a
  directory that no longer exists, and Git refuses to run there at all, even for `log`. This was once a silent exit 128.
- With `--work-tree=/`, Git takes the caller's directory as a path prefix, so a bare `ls-tree -r` lists **nothing**. It
  needs `--full-tree`. Missing this once emptied a modified nested submodule unchecked.
- Identify a git directory by its `objects` directory. `logs/` and `refs/` also contain files called `HEAD`.

### Finding submodules

- Use the gitlinks: mode `160000` in `git ls-files -s`. **Not `git submodule status`**, which reports a checked-out
  submodule as uninitialised when `.git/config` lacks its keys.
- "Top-level" means not inside another submodule. It does not mean "no slash in its path": `lib/shared` is top-level.
- A clone lives under the submodule's **name**, not its path. Read the name from `.gitmodules` at the relevant commit.
- Address clones with `--git-dir`, never through the submodule's `.git` file, whose relative path goes stale when a
  repository moves.

### Stranded submodules

A stranded submodule has files and a `.git` file, but the clone it points at is gone, so Git cannot run in it. An older
guard created these, so they have to be recoverable. Its files are compared against the recorded commit, read from any
other clone that holds it, through a throwaway index. Check the main checkout's clone first, then the worktree's own,
which is the only one left once main has retired the submodule. If no clone can answer, exit 3 and say how to get one.

### Pointers and removal

- Under `worktree.useRelativePaths`, each pointer is relative to the directory **holding it**, never the current
  directory: `<worktree>/.git` from the worktree, and `<admin dir>/gitdir` from the admin directory. Getting this wrong
  made `sweep --apply` unregister live worktrees.
- `git worktree prune` works on the whole repository and deletes each entry's clones. So `sweep` judges each
  registration alone, deletes a clean one's admin directory itself, and leaves locked ones alone, and `remove` does not
  prune at all.
- The worktree is detached before removal, so that `git branch -d` can delete the branch. `git worktree remove` has
  dropped the checkout by then anyway, so a mutant that skips the detach survives: see
  [mutation testing](#mutation-testing).
- **Clearing is undone if git refuses.** The guard renames `<gitdir>/modules` to `<gitdir>/modules.aside` rather than
  deleting it: git refuses removal only on the name `modules`, and deletes the copy with the git directory. Renaming
  alone is not enough, because `git worktree remove` runs `git status`, which exits 128 on a submodule whose `.git` file
  leads nowhere, so the submodules are still emptied first (measured on 2.56). If git then refuses, `remove` renames the
  clones back, rewrites each submodule's saved `.git` file and resets it to its own HEAD, parent first and without
  recursing, and points HEAD at the branch again. A stranded submodule stays empty: its clone was already gone.
- **What is set aside is still judged.** The unpushed check reads `modules.aside` too, and a guard refuses to set clones
  aside over ones already there.
- **`git rev-parse --git-dir` succeeding inside a submodule proves nothing.** In an emptied submodule directory it finds
  the superproject. Compare `--absolute-git-dir` with the clone's path.
- A remote branch is deleted last. Deleting it first and then failing locally leaves a branch with no upstream.
- A commit on a detached HEAD is held by that HEAD and its reflog, which live in the worktree's admin directory and go
  with it, and `gc` then destroys the commit. The check reads that directory rather than the worktree, so it also works
  for a stale registration whose worktree has gone. It cannot use `--all`, which counts HEAD itself.

### Moving a worktree

- `git worktree move` refuses a worktree whose submodules have clones under `<gitdir>/modules` (fatal: working trees
  containing submodules cannot be moved or removed). Uninitialised gitlinks alone do not stop it (measured on 2.56).
- The clones never move: they live in the main repository. What a rename breaks is two relative pointers per submodule,
  its `.git` file (relative from the submodule directory) and its clone's `core.worktree` (relative from the clone).
  `git worktree repair` fixes the worktree's own two links and prints `repair: gitdir incorrect`, which is expected.
  `move` reads each clone's path while the pointers still resolve, then rewrites both, relative, as git writes them, so
  a moved worktree looks like one git made there.
- A stale `core.worktree` makes `git -C <sub> status` exit 128 (cannot chdir), which is what the after-snapshot catches.
  A snapshot is the gate, not decoration: with the rewrite skipped, `move` exits 3 instead of 0.
- A stranded submodule cannot be snapshotted, so `move` exits 3 before changing anything.
- The snapshot reads only what git tracks, and ignored files can hold the old absolute path: a moved virtualenv's
  `python` still runs, but every console script keeps a shebang to the old place and fails (measured with
  `python -m venv`, 2026-11-16). So after verifying, `move` searches each ignored entry, in the worktree and each
  populated submodule, for the old path's bytes, where the next byte does not continue a name, and reports each entry
  that holds it with its first such file in name order. Symlinks are read, never followed. It changes nothing there and
  knows no tool, and a file it cannot read exits 3. A directory that holds the path stops at its first hit; one that
  does not is read whole, about 2 s for 640 MB.

### What can hide work from a check

- `status.showUntrackedFiles=no` hides untracked files from `git status`, so the check pins `--untracked-files=normal`.
- `git status` does not look at a file flagged skip-worktree or assume-unchanged. The check compares them through a
  throwaway copy of the index with the flags cleared. Each flag takes its own `update-index` run: given both, it applies
  only the first it handles (measured on 2.56). A flagged file absent from disk is normal under a sparse checkout.
- `--ignore-submodules=all` also hides a **submodule pointer** change: the submodule checked out, or staged, at a commit
  other than the recorded one. Inside the submodule nothing is wrong when that commit is pushed, so the submodule checks
  cannot see it either. A separate check reads `status --porcelain=v2 --ignore-submodules=dirty`, where `<c>` in
  `S<c><m><u>` is `C` only for an unstaged change; a staged one shows as `<hH>` differing from `<hI>` (measured on
  2.56). It is the worktree's own uncommitted change, so `--force` covers it.
- `GIT_DIR` and `GIT_WORK_TREE` outrank `-C`. `pre-commit`, `post-commit` and `post-checkout` export `GIT_DIR`, and
  `git worktree add` exports both to its hooks (measured on 2.56). With `GIT_DIR` alone, git takes the current directory
  as the work tree, which looks right, but reports the other worktree's git directory, and so its clones. So `Git::new`
  clears what ties git to one repository.

### direnv

- Its allow database is keyed by path and content, so a new worktree is never trusted just by existing.
- `direnv status` prints `Found RC allowed 0` on 2.37 and `true` on older versions. Accept both.
- Never use a `whitelist.prefix` on a worktrees directory. It trusts every future `.envrc` under that path, unseen.

### Merge detection

- The default branch is never deleted, merged or not. It is the target of the branch's remote's `HEAD`
  (`git symbolic-ref --quiet refs/remotes/<remote>/HEAD`, which exits 1 when there is none); without one, `main`,
  `master` and `init.defaultBranch` stand in. A clone sets the remote `HEAD`; `git remote set-head <remote> --auto` sets
  it on a repository that never had one.
- `git merge-tree --write-tree` exits 0 on a clean merge and 1 on a conflict. Anything else is "could not check".
- It writes the trees it makes even when asked only a question, so `GIT_OBJECT_DIRECTORY` points it at a scratch
  directory, with the real objects as an alternate. That list splits at colons unless the entry is C-quoted.
- A merge that changes nothing writes no new tree, so only an unintegrated branch shows up an object-store write.
- `git cherry` is not used: its patch ids ignore whitespace, so a branch that only fixed indentation could match a
  commit that did not, and be deleted.

### Seed files

- `.worktreeinclude` is read from the main checkout's HEAD. A branch must not be able to widen what it receives, for the
  same reason direnv trust compares bytes.
- A file is copied only if the list selects it **and** git ignores it.
  `ls-files --others --ignored --exclude-from=<list>` answers the first, and the same with `--exclude-standard` answers
  the second.
- `create_new` refuses a symlink only as the last path component. A branch can commit `config` as a symlink, so each
  parent is checked by hand.

## Packaging

The package wraps `git` and `direnv` into its `PATH`, because a hook cannot rely on the caller's, and without `direnv`
the tool would silently skip trust. They are also on `PATH` for tests run by `nix flake check`. macOS also gets `lsof`,
for in-use detection.

## Rules the code keeps

- **"Could not check" is its own type.** `probe()` exits 3 on any failure, so it cannot be mapped to success or to an
  empty result by accident. A list that comes back short because a probe failed is the exact failure this tool exists to
  prevent.
- **`git` inherits the caller's environment**, for configuration, but not what ties it to one repository. Set
  `GIT_INDEX_FILE` only on the one command that needs it.
- **Paths are bytes.** Use `OsStr` and `Path`, not `String`, for anything from Git or the filesystem. Git quotes unusual
  paths in `ls-files` output by default, so prefer `-z`.
- **`std::process::Command` output is not text.** Decode only what needs decoding, and print paths lossily only for
  humans.

## Testing

### The black-box suite

```bash
nix develop --command just black-box                  # everything
nix develop --command just black-box sweep actor      # tests whose names contain either word
```

`tests/black_box/` drives the real binary against real git, in scratch repositories with local bare remotes, so it works
offline. `cargo test`, and so `just check`, runs it too. It reports how many tests ran, and in `just black-box` a word
that matches no test fails rather than passing with none.

`nix flake check` also runs it as `checks.<system>.black-box`, in the Nix sandbox, against the wrapped package instead
of the debug binary, by setting `WORKTREE_UNDER_TEST`. That is the only place the package itself gets tested, and the
package's own build skips the suite, so that a consumer does not have to run it. `checks.<system>.wrapper` then runs
`provision` with nothing on `PATH`, to prove the wrapper supplies `git` and `direnv`. Because the wrapper comes first on
`PATH`, a test cannot fake either program there: make the real one fail instead, as `provision_never_fails_its_caller`
does.

### Guarantee table

Each row is a deliberate break that has to turn the named test red. A new guarantee gets a row, and is shown to fail:
"it passes" is not the claim; "it passes, and it fails like this when I break it" is. The rows were last re-run one by
one on 2026-11-05, when the suite was still shell. It has kept their names, and full mutation runs have been read since.
`cargo-mutants` covers what these rows do not.

| Guarantee broken by the mutant                                 | Test that must fail                                                    |
| -------------------------------------------------------------- | ---------------------------------------------------------------------- |
| Reading a clone without `--work-tree=/`                        | `nested_stale_core_worktree`                                           |
| Unpushed check that sees nothing                               | `unpushed_populated_submodule`                                         |
| Unpushed check limited to `--branches`                         | `unpushed_detached_submodule`                                          |
| Deinitialised clones not inspected                             | `unpushed_leftover_gitdir`                                             |
| Worktree's dirty state ignored                                 | `dirty_worktree`                                                       |
| Submodule's dirty state ignored                                | `dirty_submodule_refused_under_force`                                  |
| `--help` taken as a branch or path                             | `help_never_acts`                                                      |
| A failed probe swallowed instead of exit 3                     | `probe_failure_is_loud`                                                |
| The main checkout accepted as a worktree                       | `main_worktree_refused`                                                |
| "Top-level" read as "no slash in the path"                     | `top_level_submodule_in_subdirectory`                                  |
| `submodule deinit` used to empty a submodule                   | `remove_keeps_main_submodule_config`                                   |
| Stranded submodule emptied without comparing it                | `stranded_modified_refused`                                            |
| The same, for a submodule main has retired                     | `stranded_retired_modified_refused`                                    |
| Only the main checkout's clone consulted                       | `stranded_retired_submodule_recovered`                                 |
| Advising a main checkout that no longer declares the submodule | `stranded_retired_no_clone`                                            |
| `ls-tree -r` without `--full-tree`                             | `stranded_modified_refused`                                            |
| Guard leaves `<gitdir>/modules` in place                       | `guard_never_removes`                                                  |
| `GIT_DIR` and `GIT_WORK_TREE` left in git's environment        | `leaked_git_dir_and_work_tree_cannot_redirect_to_another_worktree`     |
| `GIT_DIR` alone left in git's environment                      | `leaked_git_dir_alone_judges_the_clones_of_the_worktree_named`         |
| `--untracked-files` not pinned                                 | `a_config_hiding_untracked_files_hides_nothing_from_the_check`         |
| Pointer check passes `--ignore-submodules=all`                 | `an_unstaged_submodule_pointer_change_is_refused_until_forced`         |
| A staged pointer change not compared, HEAD against index       | `a_staged_submodule_pointer_change_is_refused_until_forced`            |
| A detached HEAD's own commits not refused                      | `a_commit_on_a_detached_head_is_refused_until_something_holds_it`      |
| The detached query counts HEAD itself, with `--all`            | `a_commit_on_a_detached_head_is_refused_until_something_holds_it`      |
| The detached query ignores tags or remotes                     | `a_detached_commit_a_tag_or_remote_holds_is_removable`                 |
| Flagged edits not compared, or only one flag cleared           | `an_edit_git_status_cannot_see_is_refused`                             |
| The real index written while comparing                         | `an_edit_git_status_cannot_see_is_refused`                             |
| A flagged file absent from disk counted as edited              | `a_flagged_file_absent_from_disk_holds_no_work`                        |
| Sweep prunes a registration only its HEAD holds commits for    | `sweep_keeps_a_stale_registration_only_its_head_holds_commits_for`     |
| Actor prints nothing                                           | `actor`                                                                |
| Sweep deletes without `--apply`                                | `sweep`                                                                |
| Orphans classified as leftovers                                | `sweep`                                                                |
| Live worktrees classified as leftovers                         | `sweep_flat_layout`                                                    |
| Sweep looks beside the caller's repository, not the one named  | `sweep_repo_names_where_to_look`                                       |
| Prune ignores unpushed commits                                 | `sweep_stale_registration`                                             |
| Registration's `gitdir` read from the current directory        | `sweep_relative_paths`                                                 |
| A worktree's `.git` pointer read from the current directory    | `sweep_relative_paths`                                                 |
| An admin directory's back-pointer read raw                     | `sweep_relative_paths`                                                 |
| direnv trust given when the main checkout is not allowed       | `direnv_gate`                                                          |
| direnv trust given when the content differs                    | `direnv_gate`                                                          |
| Provision skips submodules                                     | `create_places_and_provisions`                                         |
| Unpushed submodule commits accepted under `--force`            | `unpushed_refused_under_force`                                         |
| Remote branch deleted without `--delete-remote`                | `remote_branch_deleted_last`                                           |
| Remote branch deleted before the local one                     | `remote_branch_deleted_last`                                           |
| A silent remote read as having no branch                       | `unreachable_remote_is_could_not_tell`                                 |
| The default branch deleted by `remove`                         | `remove_keeps_the_default_branch`                                      |
| An unmerged default branch counted as a refusal                | `an_unpushed_default_branch_is_kept_not_refused`                       |
| The remote HEAD not read                                       | `the_default_branch_is_what_the_remote_head_names`                     |
| No `main`/`master` fallback without a remote HEAD              | `the_default_branch_is_what_the_remote_head_names`                     |
| No `init.defaultBranch` fallback                               | `the_default_branch_is_what_the_remote_head_names`                     |
| Sweep prunes a locked registration                             | `sweep_leaves_locked_registrations`                                    |
| `move` skips the `core.worktree` rewrite                       | `move_carries_submodules_and_nested_submodules`                        |
| `verify` passes a stale `core.worktree`                        | `verification_fails_when_a_core_worktree_is_left_stale`                |
| `move` refuses after changing something                        | `move_refuses_with_nothing_changed`                                    |
| `move` skips the search of ignored entries                     | `move_names_ignored_entries_that_still_hold_the_old_path`              |
| The search skips submodules                                    | `move_names_a_submodules_ignored_entries_that_hold_the_old_path`       |
| Sweep moves a misplaced worktree                               | `sweep_lists_a_misplaced_worktree_and_never_moves_it`                  |
| A removal git refuses is not put back                          | `a_removal_git_refuses_after_clearing_puts_every_submodule_back`       |
| Clones set aside are not scanned for unpushed commits          | `an_unpushed_commit_in_a_clone_set_aside_is_refused`                   |
| Clones set aside over an earlier set                           | `a_clone_already_set_aside_is_never_overwritten`                       |
| `remove` prunes the whole repository                           | `remove_keeps_other_stale_registrations`                               |
| `create` hands back an existing path unchecked                 | `create_refuses_a_slug_collision`                                      |
| Unmerged branch found only after removal                       | `unmerged_refusal_changes_nothing`                                     |
| Unmerged check ignores the upstream                            | `unmerged_refusal_changes_nothing`                                     |
| A failed `direnv allow` fails provision                        | `provision_never_fails_its_caller`                                     |
| `check` takes optional locks, so it writes the index           | `check_changes_nothing`                                                |
| `check` clears what `guard` clears                             | `check_changes_nothing`                                                |
| A question fetches                                             | `a_question_never_fetches_or_writes`                                   |
| An unborn branch reads as could not check                      | `an_unborn_clean_worktree_is_removable_and_leaves_no_branch_to_delete` |
| `remove` detaches an unborn HEAD, or deletes its branch        | `an_unborn_clean_worktree_is_removable_and_leaves_no_branch_to_delete` |
| Any failed `merge-base` reads as no branch                     | `a_branch_that_exists_and_cannot_be_compared_is_still_could_not_check` |
| `merge-tree` writes into the repository's own object store     | `a_question_never_fetches_or_writes`                                   |
| A process inside the worktree goes unnoticed                   | `in_use_refuses_and_names_the_process`                                 |
| `--force` overrides the in-use check                           | `in_use_refuses_and_names_the_process`                                 |
| The caller's own chain counts as a holder                      | `in_use_refuses_and_names_the_process`                                 |
| `--ignore-in-use` ignored                                      | `in_use_refuses_and_names_the_process`                                 |
| `guard` takes its default path from the environment            | `guard_defaults_to_the_current_directory`                              |
| `--ignore-in-use` hides what it left running                   | `ignore_in_use_names_what_it_left_running`                             |
| `--ignore-in-use` lets uncommitted changes through             | `ignore_in_use_names_what_it_left_running`                             |
| A lock does not stop removal                                   | `lock_refuses_until_unlocked`                                          |
| A lock is passed under `--force`                               | `lock_refuses_until_unlocked`                                          |
| `assess` returns at its first refusal                          | `check_names_every_reason_a_worktree_is_refused_for`                   |
| `remove` returns at the unmerged branch                        | `remove_names_the_changes_and_the_unmerged_branch_and_changes_nothing` |
| `move` returns at its first refusal                            | `move_names_every_reason_and_changes_nothing`                          |
| A check that could not run outranks a refusal                  | `a_check_that_could_not_run_stops_no_other_and_a_refusal_outranks_it`  |
| An orphan listed as safe                                       | `status_lists_every_worktree`                                          |
| `status` exits 0 with unknown rows                             | `status_lists_every_worktree`                                          |
| A seed file's mode widened                                     | `seed_copies_only_what_is_declared_and_ignored`                        |
| A selected file copied though git does not ignore it           | `seed_copies_only_what_is_declared_and_ignored`                        |
| Every ignored file copied, chosen or not                       | `seed_copies_only_what_is_declared_and_ignored`                        |
| Seeding overwrites                                             | `seed_never_overwrites`                                                |
| The list read from the worktree                                | `seed_ignores_a_list_the_branch_changed`                               |
| Writing through a symlinked parent                             | `seed_does_not_write_through_a_symlink`                                |
| A symlink source copied                                        | `seed_skips_a_symlink_source`                                          |
| A failed copy fails the step and the rest                      | `seed_failure_warns_and_exits_zero`                                    |
| A failed copy leaves a partial file                            | `seed_failure_warns_and_exits_zero`                                    |
| The seed step's failure fails provision                        | `seed_failure_warns_and_exits_zero`                                    |

### Mutation testing

Run it with `nix develop --command just mutants`. It stays out of the sandbox, because it needs hundreds of incremental
builds and its survivors are read rather than gated on. It runs broken builds of a tool that deletes things as your own
user, so `tests/black_box/` keeps every path inside its scratch directory.

`cargo-mutants` reports mutants that fail to compile as `unviable`, separately from `caught`. Read those as "not
tested", never as a pass. Here they are generated replacements that have no value of the right type, such as
`Ok(Default::default())` for a type with no default. The functions they target are covered by mutants that did run.

A full run takes about six minutes. Every survivor is killed or explained here. These are explained rather than killed:

- `paths.rs`, the symlink counter's `+=` as `*=`: a timeout, which is a detection. The counter stays at zero, so a
  symlink cycle never ends, and `cycle` tests hang rather than fail.
- `submodules.rs`, `is_populated` as always true: can time out under the 60s limit. Without the limit it is caught, in
  about two minutes.
- `remove.rs`, the detach's `!` deleted in `remove_or_restore`: the detach is redundant today, because
  `git worktree remove` has dropped the checkout before `git branch -d` runs. It stays as a guard against that order
  changing.
- `stale.rs`, the read size `64 * 1024` as `64 + 1024`: smaller pieces give the same answer, because a match whose next
  byte has not arrived is kept for the next piece.

## What consumers need

`ai-harness` fetches this public repository with no credential, and its evaluation disables import-from-derivation and
aborts on warnings. **This flake must stay evaluable under those settings**, which is why it uses fenix's `stable`
rather than `fromToolchainFile`. Test Nix changes from a shell with this set. CI's `test` job sets the same two.

```bash
export NIX_CONFIG=$'abort-on-warn = true\nallow-import-from-derivation = false'
nix flake check
```

The `bd` wrapper and its tests live in `ai-harness`, because this tool knows nothing about `bd`. So do the workmux and
herdr hooks and their unit checks, which are the integration proof. A caller that closes its own panes passes
`--ignore-in-use`, and no other does: see [in-use detection](#in-use-detection).

## What changed from the Bash tool

This tool replaced a Bash script, which was removed once a real host ran the Rust version. Tag `v0.1.2` is the last that
has it, frozen from `ai-harness` commit `2be0a66`. Its comments record the failure behind most of the shapes above, so
read them before removing something that looks unnecessary:

```bash
git show v0.1.2:reference/bash/worktree.sh
```

These defects were fixed, each in its own commit with a regression test:

| Behaviour                         | Bash                                                            | Rust                                          |
| --------------------------------- | --------------------------------------------------------------- | --------------------------------------------- |
| `create` on a path already in use | Exit 0, printing it, whichever branch is there                  | Exit 1, naming both branches                  |
| `remove` on an unmerged branch    | Removes the worktree, then exit 1                               | Exit 1 first, with nothing changed            |
| `remove` and other registrations  | Prunes the repository, deleting other entries' clones unchecked | Removes only its own                          |
| `remove` and a silent remote      | Reads it as having no such branch, then deletes locally         | Reads it before deleting anything, and exit 3 |
| `provision`, any failing step     | A failed `direnv allow` exits non-zero and fails workmux's hook | Warns and exits 0                             |

And these differences were chosen on purpose:

| Behaviour                    | Bash                                                 | Rust                                                          | Why                                          |
| ---------------------------- | ---------------------------------------------------- | ------------------------------------------------------------- | -------------------------------------------- |
| `--help`                     | Exit 2, usage on stderr                              | Exit 0, help on stdout                                        | `clap`, and the normal convention            |
| Unknown option, any command  | Exit 2 or 1, by command, with a hand-written message | Exit 2, `clap`'s message                                      | `clap`; exit 2 means usage anyway            |
| A branch starting with `-`   | Refused by hand                                      | Rejected by `clap` as an option                               | Same result                                  |
| Placement                    | `<root>/<repo>/<slug>`, from a configured root       | `<parent>/<repo>.worktrees/<slug>`, with nothing to configure | See below                                    |
| `status`, `sweep` default    | The configured root, across repositories             | The current repository; refused outside one                   | There is no root any more                    |
| `sweep --repo`, no directory | The configured root                                  | Beside each repository named, from anywhere                   | There is no root any more                    |
| Where `create` can run       | Any repository                                       | Refused unless the git directory is named `.git`              | Elsewhere the path is wrong or inside `.git` |
| Paths with spaces            | Split by `awk`, so misread                           | Read with `-z` and split at the tab                           | The limit was never intended                 |
| A probe's stderr             | Mixed into some parsed output                        | Never part of what is parsed                                  | Parsing a warning is a wrong answer          |
| A failed `git worktree add`  | Git's own status, such as 128                        | Exit 1                                                        | The exit contract has no 128                 |
| Unreadable directory entry   | A short list                                         | Exit 3                                                        | A short list is what this tool prevents      |
| `guard` with no path         | `$WM_WORKTREE_PATH`, then the current directory      | The current directory                                         | workmux runs its hook in the worktree anyway |
