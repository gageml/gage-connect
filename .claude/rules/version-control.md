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

## Start

From the main directory:

- `jj git fetch`.
- `mkdir -p workspaces`, then
  `jj workspace add workspaces/<topic> --name <topic> -r main`.

Edit files and run `cargo` and `jj` commands in `workspaces/<topic>`.

## Submit

- Run the check commands in `CLAUDE.md` in the workspace. They must pass
  before each push.
- `jj commit -m "<message>"`, then `jj bookmark create <topic> -r @-`.
- `jj git push --bookmark <topic>`.
- Run `gh` commands from the main directory, because a workspace has no
  `.git` directory.
- `gh pr create --base main --head <topic>`.
- `gh pr checks <number> --watch`, then report the result and the pull request
  URL.

## Revise an open pull request

- The user comments on the pull request on GitHub and then asks for the
  comments to be addressed. Read them with `gh pr view <number> --comments`
  and `gh api repos/{owner}/{repo}/pulls/<number>/comments`.
- Commit on top of the topic bookmark in the workspace.
- `jj bookmark move <topic> --to @-`, then `jj git push --bookmark <topic>`.

## After the user merges

From the main directory:

- `jj git fetch`. The fetch abandons the local commits of the merged branch
  and deletes its bookmark. That is expected, because `main` holds the
  squashed commit.
- `jj workspace forget <topic>`, then delete `workspaces/<topic>`.
- `jj new main`, so that the main directory holds the current rules.
