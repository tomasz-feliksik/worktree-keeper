# The `--json` schema

`worktree check --json`, `worktree status --json` and `worktree move --json` are the agent interface: an agent acts on a
verdict instead of parsing Git output. This is a public contract from the first release. Until then it can still change.

## Versioning

Every document carries an integer `schema_version`, currently `1`.

- **Adding** a field, or a new value of `kind`, does not change the version. Consumers must ignore fields they do not
  know, and must treat a `kind` they do not know as a refusal.
- **Removing** or renaming a field, or changing what one means, adds one to the version.

Exit statuses do not change with `--json`, so a caller can use either. Prose stays on stderr; stdout holds exactly one
JSON document. A path that is not valid UTF-8 is shown lossily, so never pass a path from this output back to a command
if it holds U+FFFD. A usage error (exit 2) is reported by `clap` and produces no document.

## `verdict`

| Value       | Means                                                               | `check` exits |
| ----------- | ------------------------------------------------------------------- | ------------- |
| `removable` | Every check ran, and every check passed                             | 0             |
| `refused`   | A check ran, and the answer is no                                   | 1             |
| `unknown`   | A check could not run, and none refused. **Never treat it as safe** | 3             |

## `check --json <path>`

```json
{
  "schema_version": 1,
  "path": "/home/me/worktrees/repo/feat-x",
  "verdict": "refused",
  "reasons": [{ "kind": "dirty", "message": "… has uncommitted changes …", "fix": null }]
}
```

`check` runs every check, as `guard` does, and `reasons` holds one entry for each that refused or could not run, in the
order they run: `locked`, `in_use`, `dirty`, `detached_commits`, `dirty_submodule`, `stranded_differs` or
`stranded_untraceable`, `unpushed_submodule`, `submodule_pointer`. `status` and `remove` add `unmerged_branch` last. A
check that needs what another could not read is skipped, and the one that could not read it is named. `reasons` is empty
only when the verdict is `removable`. `message` is for people; act on `kind`.

`fix` is always present. It is a command when one command resolves the reason with no choice to make, and `null` when
resolving it means choosing: commit or discard changes, merge or keep a branch, wait for a process or stop it. It is
never a guess. A path in it is quoted for a POSIX shell when it needs to be.

A refusal outranks a check that could not run: one "no" settles the answer, so the verdict is `refused` and the exit 1,
and the `could_not_check` entry stays listed beside it. The verdict is `unknown` only when no entry refuses.

| `kind`                 | Means                                                                         | `fix`                    |
| ---------------------- | ----------------------------------------------------------------------------- | ------------------------ |
| `not_a_directory`      | The path is not a directory                                                   | `null`                   |
| `main_worktree`        | The path is the main checkout, which is never removable                       | `null`                   |
| `locked`               | `git worktree lock` holds it                                                  | `worktree unlock <path>` |
| `in_use`               | A process has its working directory inside it                                 | `null`                   |
| `dirty`                | It has uncommitted changes                                                    | `null`                   |
| `detached_commits`     | Its detached HEAD holds commits no branch, tag or remote does                 | `null`                   |
| `submodule_pointer`    | A submodule is checked out or staged at a commit other than the one recorded  | `null`                   |
| `dirty_submodule`      | A submodule has uncommitted changes. `--force` does not cover these           | `null`                   |
| `unpushed_submodule`   | A submodule clone holds commits no remote has. `--force` does not cover these | `null`                   |
| `stranded_differs`     | A stranded submodule's files differ from its recorded commit                  | `null`                   |
| `stranded_untraceable` | A stranded submodule cannot be traced to a clone                              | `null`                   |
| `still_populated`      | A submodule would still be populated after emptying                           | `null`                   |
| `unmerged_branch`      | `status` only, and `remove`: its branch is not merged                         | `null`                   |
| `destination_exists`   | `move` only: something is already at the destination                          | `null`                   |
| `orphan`               | `status` only: its `.git` file leads nowhere                                  | `null`                   |
| `could_not_check`      | Verdict `unknown`: a check could not run                                      | `null`                   |
| `other`                | Anything else that refused                                                    | `null`                   |

## `status --json [path]`

```json
{
  "schema_version": 1,
  "worktrees": [
    {
      "role": "linked",
      "path": "/home/me/worktrees/repo/feat-x",
      "repo": "/home/me/code/repo",
      "branch": "feat/x",
      "dirty": false,
      "changes": { "staged": 0, "unstaged": 0, "untracked": 0, "conflicted": 0 },
      "unpushed": false,
      "merged": true,
      "landed": false,
      "ahead_behind": {
        "default": { "ahead": 3, "behind": 1 },
        "upstream": { "ahead": 1, "behind": 0 }
      },
      "upstream_gone": false,
      "last_commit": "2026-12-21T13:55:31+01:00",
      "locked": null,
      "in_use": [{ "pid": 4242, "name": "claude" }],
      "verdict": "refused",
      "reasons": [{ "kind": "in_use", "message": "…", "fix": null }]
    }
  ]
}
```

| Field           | Type                              | `null` means                                                                  |
| --------------- | --------------------------------- | ----------------------------------------------------------------------------- |
| `role`          | string                            | Never null: `main`, `linked` or `orphan`                                      |
| `path`          | string                            | Never null                                                                    |
| `repo`          | string or null                    | Could not be read                                                             |
| `branch`        | string or null                    | Detached, or could not be read                                                |
| `dirty`         | boolean or null                   | Could not be read                                                             |
| `changes`       | object or null                    | Could not be read, or an orphan row                                           |
| `unpushed`      | boolean or null                   | Could not be read                                                             |
| `merged`        | boolean or null                   | Could not be read, no branch or one with no commits yet, or the main checkout |
| `landed`        | boolean or null                   | Does not apply, or could not be read: see below                               |
| `ahead_behind`  | object or null                    | Could not be read, or an orphan row                                           |
| `upstream_gone` | boolean or null                   | Detached, could not be read, or an orphan row                                 |
| `last_commit`   | string or null                    | Unborn branch, could not be read, or an orphan row                            |
| `locked`        | string or null                    | Not locked. A string is the lock's reason, and can be empty                   |
| `in_use`        | array or null                     | Could not be read. An empty array means nothing is running there              |
| `verdict`       | as above                          | Never null. Any field that could not be read makes it `unknown`               |
| `reasons`       | array of `{ kind, message, fix }` | Never null                                                                    |

With no path, the first row is the repository's main checkout, from the main checkout and from a linked worktree alike.
It shows its branch and state like any other row, with verdict `refused` and the reason `main_worktree`, because the
main checkout is never removed; it does not change the exit status. The linked worktrees and any orphans follow, sorted
by path. `role` says which a row is: `main`, `linked`, or `orphan` for a directory whose `.git` file points at a git
directory that is gone.

`merged` is true for a branch `worktree remove` would delete without `--force`: one that `git branch -d` accepts, or one
with nothing its target lacks, because it was squashed or rebased.

`landed` answers a different question: is this work on the repository's default branch? It is true when HEAD's commit,
on a branch or detached, is an ancestor of the default branch, or merging it there would change nothing, by the same
tree test. The default branch is the remote's, as last fetched: the target of `refs/remotes/<remote>/HEAD`, where
`<remote>` is the branch's own remote, or `origin`. Without one it is the local `init.defaultBranch`, `main` or
`master`, the first that exists. Nothing is fetched, so `landed` is as fresh as the last fetch. A branch pushed to its
upstream and never merged shows `merged: true` and `landed: false`: removal would not lose it, and it has not landed.

`unpushed` is about submodules only: it is true when a submodule clone of this worktree holds commits no remote has,
which removing the worktree would lose. A branch's own commits that its upstream lacks are counted in
`ahead_behind.upstream.ahead`, and a branch with no upstream at all shows `ahead_behind.upstream: null`; whether its
work is safe anywhere is `landed`, or `merged` for what removal would delete.

`changes` counts what `dirty` saw, from the same `git status` call, so the same rules decide both: untracked files count
whatever `status.showUntrackedFiles` says, and an edit hidden by `skip-worktree` or `assume-unchanged` counts as
`unstaged`. `staged` and `unstaged` count paths with a change in the index and in the working tree, and a path changed
in both counts in both; `conflicted` counts unmerged paths. `dirty` is true exactly when a count is not zero.

`ahead_behind.default` counts the commits HEAD has that the default branch lacks (`ahead`) and the reverse (`behind`),
against the same default branch as `landed`; it is `null` when there is no default branch or the branch is unborn.
`ahead_behind.upstream` counts the same against the branch's upstream as last fetched; it is `null` when detached, when
no upstream is configured, and when the upstream is gone. `upstream_gone` is true when an upstream is configured and its
remote-tracking ref no longer exists, which is what a request merged and deleted on the forge leaves behind after a
fetch with pruning; false when none is configured; `null` when detached.

`last_commit` is the committer date of HEAD's commit, on a branch or detached, in ISO 8601 as git writes it. It is only
the commit's time: no file is looked at, so the question costs one git call however large the worktree is.

`landed` is `null` on the default branch itself, on an unborn branch, when no default branch can be found, and on an
orphan row. When it could not be read, it is `null` and the verdict is `unknown`.

The verdict answers "would `worktree remove`, with no options, succeed?", so unlike `check` it counts an unmerged branch
as a refusal. The default branch is the exception: `remove` keeps it, so whether it is merged decides nothing. `status`
exits 0 if every worktree could be read, and 3 if any is `unknown`. A refusal is a normal answer to a question about
many worktrees, so it does not change the exit status.

## `move --json <path> [destination]`

```json
{
  "schema_version": 1,
  "moved": {
    "from": "/home/me/code/worktrees/repo/feat-x",
    "to": "/home/me/code/repo.worktrees/feat-x",
    "stale": [{ "entry": ".venv/", "file": ".venv/bin/pytest" }]
  },
  "reasons": []
}
```

A caller that follows a move with steps of its own, such as moving an agent's history, chains them on `moved`.

`stale` lists what git ignores, in the worktree and its submodules, that still names the old absolute path: each entry
as `git ls-files --others --ignored --directory` gives it, and the first file in it, by name, that holds the path. Both
are relative to the new path. `move` changed none of them and knows nothing of what made them, so remaking them (a
virtualenv, a build directory, a path-keyed approval) is the caller's step. An empty array means none does.

| `moved`            | `reasons`   | Exit | Means                                                                                                                                                          |
| ------------------ | ----------- | ---- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `{ "from", "to" }` | empty       | 0    | Moved, and every check after the move matched the snapshot before it                                                                                           |
| `null`             | empty       | 0    | Already there; nothing changed                                                                                                                                 |
| `null`             | one or more | 1    | Refused before anything changed: `main_worktree`, or each of `locked`, `in_use`, `destination_exists` that applies, in that order                              |
| `null`             | one entry   | 3    | `could_not_check`. Before the move: nothing changed. After it: the worktree may be at the new path, and the message names it and where both snapshots are kept |

## For agents

- **One call holds the picture.** `worktree status --json`, run anywhere in the repository, lists the main checkout and
  every linked worktree with every fact the text view shows. There is nothing to gain from parsing the text view or
  calling `git` per worktree.
- **Act on `verdict`, `kind` and `fix`, never on `message`.** `message` is for people and its wording changes. A `kind`
  you do not know is a refusal. A `fix` that is a string is a command to run as it stands; `null` means resolving the
  reason is a choice, which `message` describes.
- **`refused` beats `unknown` beats `removable`.** A worktree is `removable` only when every check ran and none refused.
  Several reasons can stand together; they are listed in the order the checks run.
- **`null` is either "does not apply" or "could not be read", and the reasons tell them apart.** A row with no
  `could_not_check` reason read everything it shows, so each of its `null`s does not apply, for the reason given beside
  the field above. A row with one may hold either, whatever its verdict: a refused row still names what it could not
  read. Never read a `null` as `false` or `0`.
- **Nothing is fetched.** `landed`, `ahead_behind` and `upstream_gone` are as fresh as the repository's last fetch;
  fetch first when that matters.
- **Exit statuses carry the same answer.** `status` exits 0 when every worktree was read, refusals included, and 3 when
  any is `unknown`; `check` exits 0, 1 or 3 with its verdict.
