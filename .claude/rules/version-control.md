# Version control workflow

All changes reach `main` through a pull request. A ruleset on `main` rejects
direct pushes, requires the Check workflow to pass, and allows squash merges
only.

The user's request for a change is the user's approval of every step below
through "Submit". The user reviews and merges the pull request on GitHub.
Never merge a pull request. Never push to `main`.

Each change is made in its own jj workspace under `workspaces/`, so that
sessions working at the same time do not share files or commits. The main
directory is the repository directory that holds `.git`. Do not edit files in
the main directory. `.gitignore` must ignore `/workspaces`.

The steps are `work-` recipes in the `justfile`. A recipe takes the topic,
which names both the bookmark and the workspace, and it runs from the main
directory or from any workspace.

## Start

- `just work-start <topic>`.

Edit files and run `just` and `jj` commands in `workspaces/<topic>`.

A workspace holds the tracked files only. An ignored file of the main
directory, such as `.local.TODO.md`, is not in it. A `just` recipe
builds into the `target` of the main directory, so two builds at the same time
wait for each other. A bare `cargo` command builds into a `target` of the
workspace, so use `just build`, `just test`, `just run`, and `just check`.

## Submit

- `jj commit -m "<message>"` in the workspace.
- `just work-push <topic>`. It runs `just check` and refuses to push when the
  check fails or the workspace has uncommitted changes.
- `just work-pr <topic>`, with `--title` and `--body` when the commit message
  is not the pull request text. It waits for the checks.
- Report the result and the pull request URL.

## Revise an open pull request

- The user comments on the pull request on GitHub and then asks for the
  comments to be addressed. Read them with `just work-comments <number>`.
- `jj commit -m "<message>"` in the workspace.
- `just work-push <topic>`, then `just work-checks <topic>`.

## After the user merges

- `just work-finish <topic>`. It refuses when no pull request with that head
  is merged.
- The fetch abandons the local commits of the merged branch and deletes its
  bookmark. That is expected, because `main` holds the squashed commit.

`just work-list` shows the workspaces and the open pull requests.
