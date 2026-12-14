# Version control workflow

All changes reach `main` through a pull request. A ruleset on `main` rejects
direct pushes, requires the Check workflow to pass, and allows squash merges
only.

The pull request is a gate and a record. The user reviews a change before it
is submitted, in the worktree on their machine, and not on GitHub.

Each change is made in its own git worktree under `workspaces/`, on a branch
named for the topic, so that sessions working at the same time do not share
files. The main directory is the checkout that holds `.git`. Do not edit files
in the main directory. `.gitignore` must ignore `/workspaces`.

The steps are `work-` recipes in the `justfile`. A recipe takes the topic and
runs from the main directory or from any worktree. Use `git` commands in a
worktree.

## Start

- `just work-start <topic>`.

A worktree holds the tracked files only. An ignored file of the main
directory, such as `.local.TODO.md`, is not in it. A `just` recipe builds into
the `target` of the main directory. A bare `cargo` command builds into a
`target` of the worktree, so use `just build`, `just test`, `just run`, and
`just check`.

## Review

The user's request for a change approves the edits in the worktree and nothing
more. Make the edits, then tell the user where the change is and how to run
it: `just run <arguments>` in `workspaces/<topic>`.

The user reads the diff in their editor, runs the code, and gives feedback in
the conversation or edits the files. Revise in place. Do not commit or push
until the user says to submit.

## Submit

When the user says to submit:

- `git add -A`, then `git commit -m "<message>"` in the worktree.
- `just work-push <topic>`. It runs `just check` and refuses to push when the
  check fails or the worktree has uncommitted changes.
- `just work-pr <topic>`, with `--title` and `--body` when the commit message
  is not the pull request text. It waits for the checks.
- Report the result and the pull request URL.

A change to a submitted pull request goes the same way: edit, review in the
worktree, then on the user's word commit, `just work-push <topic>`, and
`just work-checks <topic>`. `just work-comments <number>` reads comments the
user left on GitHub.

## Merge

Merge only when the user says to merge: `just work-merge <topic>`. It
squash-merges the pull request and then finishes the change. Never push to
`main`.

When the user merged on GitHub, run `just work-finish <topic>`. It removes the
worktree and the branch, and brings the main directory to current `main`.

`just work-list` shows the worktrees and the open pull requests.
