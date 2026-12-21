# worktree-keeper

Keeps agent git worktrees safe to create, inspect and remove. It refuses to delete anything it cannot prove is
disposable, including commits that exist only in a worktree's own submodule clones.

Each linked worktree has its own submodule clones, so a commit made in one exists nowhere else until it is pushed. Plain
`git worktree remove` refuses whenever those clones exist, and `--force` deletes them without looking. `worktree remove`
looks first.

## Use

```bash
worktree create feat/x            # add ../<repo>.worktrees/feat-x, set it up, print its path
worktree status                   # every worktree of this repository, and whether it could go (also: list)
worktree check <path>             # is its content safe to lose, and if not, why? Changes nothing
worktree remove <path>            # check, then remove the worktree and its merged branch
worktree sweep                    # list leftovers; deletes only with --apply
```

`check` judges what the worktree holds, as the removal hook does. Only `status` and `remove` also judge its branch, so
`check` can pass where `remove` refuses an unmerged branch.

**Gitignored files count as disposable.** They go with the worktree, without a warning, so build output never blocks a
removal. Keep anything you cannot regenerate outside them.

`worktree status` shows each checkout on one line, the main checkout first, and every reason a worktree could not go
beneath it:

```text
VERDICT    BRANCH      CHANGES  MAIN    UPSTREAM  AGE  PATH
main       main        clean    ↑0 ↓0   ↑0 ↓0     2h   /home/me/code/repo
removable  feat/done   clean    landed  gone      3d   /home/me/code/repo.worktrees/feat-done
refused    feat/x      2M 1?    ↑4 ↓1   ↑1 ↓0     5m   /home/me/code/repo.worktrees/feat-x
    ✗ dirty: … has uncommitted changes — commit them, or discard them with 'worktree remove --force …'
       M src/lib.rs
       M src/main.rs
      ?? notes.txt
```

`CHANGES` counts staged (`S`), modified (`M`), untracked (`?`) and conflicted (`!`) paths. `MAIN` says whether the work
has `landed` on the default branch, or how far ahead (`↑`) and behind (`↓`) of it it is; `UPSTREAM` says the same of the
branch's upstream, or `gone` when it was deleted. Both are as of the last fetch: nothing is fetched. `AGE` is the time
since the last commit. `—` means a fact does not apply, and `?` that it could not be read. A reason that one command
resolves has it beneath, as `fix:`. Everything shown is in `--json` as well (`docs/json-schema.md`).

`worktree --help` lists the rest. `status` and `check` take `--json`, for agents to act on a verdict instead of parsing
Git's output.

| Exit | Meaning                                |
| ---- | -------------------------------------- |
| 0    | Done                                   |
| 1    | Refused, and it says why               |
| 2    | Usage                                  |
| 3    | Could not check. This never means safe |

`--force` accepts losing the worktree's own uncommitted changes, its unmerged branch and any commits on its detached
HEAD. An unpushed commit in a submodule is still refused. `--ignore-in-use` removes while processes are running there,
and names each one it left.

## Install

```bash
nix run github:tomasz-feliksik/worktree-keeper -- --help    # try it
cargo install --git https://github.com/tomasz-feliksik/worktree-keeper    # needs git on PATH
```

With Home Manager, import `homeModules.default`: see [Setup](./docs/setup.md#the-home-manager-module).

## Documentation

- [Project overview](./docs/project-overview.md): what it is, what it adds beyond Git, and the decisions behind it
- [Internals](./docs/internals.md): callers, the Git facts behind the code, and how each guarantee is tested
- [JSON schema](./docs/json-schema.md): the output of `status --json` and `check --json`
- [Setup](./docs/setup.md): working on the repository, and releasing it

## Licence

[MIT](./LICENSE)
