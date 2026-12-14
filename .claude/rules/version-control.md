# Version control workflow

All changes reach `main` through a pull request. A ruleset on `main` rejects
direct pushes, requires the Check workflow to pass, and allows squash merges
only.

The user's request for a change is the user's approval of every step below
through "Submit". The user reviews and merges the pull request on GitHub.
Never merge a pull request. Never push to `main`.

## Start

- `jj git fetch`, then `jj new main`.

## Submit

- Run the check commands in `CLAUDE.md`. They must pass before each push.
- `jj commit -m "<message>"`, then `jj bookmark create <topic> -r @-`.
- `jj git push --bookmark <topic>`.
- `gh pr create --base main --head <topic>`.
- `gh pr checks <number> --watch`, then report the result and the pull request
  URL.

## Revise an open pull request

- Commit on top of the topic bookmark.
- `jj bookmark move <topic> --to @-`, then `jj git push --bookmark <topic>`.

## After the user merges

- `jj git fetch`, then `jj new main`.
- The fetch abandons the local commits of the merged branch and deletes its
  bookmark. That is expected, because `main` holds the squashed commit.
