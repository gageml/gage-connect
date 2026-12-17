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

A worktree is a git worktree and never a `jj` workspace. VS Code shows the
pending changes of each git worktree, which is how the user reviews them, and
it does not show those of a `jj` workspace. The directory is named
`workspaces/`, but do not run `jj workspace`.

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
until the user says to ship.

## Ship

When the user says to submit, ship, or merge, run one command:

- `just work-ship <topic> "<message>"`.

It commits, runs `just check`, pushes, opens the pull request, waits for the
checks, merges, removes the worktree, and brings the main directory and the
local `main` branch to current `main`. The commit message is also the text of
the pull request. Do not run the steps one at a time, and do not ask again
between them. Report the result and the pull request URL.

When a step fails, fix the cause and run the command again. When the fix goes
beyond what the user reviewed, show it to them first.

Never push to `main`.

When the user wants a pull request left open, commit, then use `just work-push
<topic>` and `just work-pr <topic>`. `just work-comments <number>` reads
comments the user left on GitHub. When the user merged on GitHub, run `just
work-finish <topic>`.

`just work-list` shows the worktrees and the open pull requests.
