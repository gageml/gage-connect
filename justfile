set positional-arguments

# The main directory: the checkout that holds `.git`. A change is made
# in a git worktree under its .claude/worktrees.
main := `dirname "$(git rev-parse --path-format=absolute --git-common-dir)"`

# Every worktree builds into the main directory's target, so a new
# worktree reuses what is already compiled.
export CARGO_TARGET_DIR := main / "target"

# Show this help and exit
help:
    @just -l --unsorted

# Build gage-connect and the applet
build:
    cargo build --locked --workspace

# Run gage-connect with the given arguments
run *args:
    @cargo run --quiet --locked -- "$@"

# Run tests
test:
    cargo test --locked --workspace

# Full verification gate for the current directory: clippy, fmt, tests
check:
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo fmt --all --check
    cargo test --locked --workspace

# Fetches, brings the main directory and the local main branch to
# current main, and creates the worktree .claude/worktrees/<topic> on a
# new branch <topic>.
#
# Start a change in .claude/worktrees/<topic>
work-start topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    git fetch --prune origin
    git checkout --quiet --detach origin/main
    git fetch --quiet . origin/main:main
    git worktree add --no-track -b "$1" ".claude/worktrees/$1" origin/main

# Commits with the message, pushes, opens the pull request, waits for its
# checks, merges it, removes the worktree, and brings main to what was
# merged. It stops at the first step that fails. Run it again to go on
# from there, without a message when there is nothing left to commit.
#
# Take the topic's change from the worktree to main
work-ship topic message="": (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}/.claude/worktrees/$1"
    if [ -n "$(git status --porcelain)" ]; then
        if [ -z "${2:-}" ]; then
            echo ".claude/worktrees/$1 has uncommitted changes: give a message" >&2
            exit 1
        fi
        git add -A
        git commit --quiet -m "$2"
    fi
    just work-push "$1"
    if [ "$(gh pr list --head "$1" --json number --jq length)" = 0 ]; then
        just work-pr "$1"
    else
        just work-checks "$1"
    fi
    just work-merge "$1"

# The worktree must have no uncommitted changes.
#
# Check the topic's worktree and push its branch
work-push topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}/.claude/worktrees/$1"
    if [ -n "$(git status --porcelain)" ]; then
        echo ".claude/worktrees/$1 has uncommitted changes: commit them first" >&2
        exit 1
    fi
    just check
    git push --set-upstream origin "$1"

# Arguments after the topic go to `gh pr create`. With none, the title
# and body come from the commits.
#
# Open the topic's pull request and wait for its checks
work-pr topic *args: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}/.claude/worktrees/$1"
    topic=$1
    shift
    if [ $# -eq 0 ]; then set -- --fill; fi
    gh pr create --base main --head "$topic" "$@"
    just work-checks "$topic"

# Wait for the checks of the topic's pull request and print its URL
work-checks topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    # A run takes a few seconds to appear after a push
    for _ in $(seq 30); do
        report=$(gh pr checks "$1" 2>&1 || true)
        if ! grep -q "no checks reported" <<<"$report"; then break; fi
        sleep 5
    done
    gh pr checks "$1" --watch --interval 10
    gh pr view "$1" --json url --jq .url

# Show the review comments on a pull request: conversation and inline
work-comments number:
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    gh pr view "$1" --comments
    gh api "repos/{owner}/{repo}/pulls/$1/comments" \
        --jq '.[] | "\(.path):\(.line // .original_line) \(.user.login): \(.body)"'

# Squash-merge the topic's pull request and finish the change
work-merge topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    gh pr merge "$1" --squash
    "{{ just_executable() }}" --justfile "{{ justfile() }}" work-finish "$1"

# Removes the worktree and the branch, and brings the main directory and
# the local main branch to current main. Refuses when no pull request
# with this head is merged, or when the worktree has uncommitted changes.
#
# Finish a merged change and remove its worktree
work-finish topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    merged=$(gh pr list --head "$1" --state merged --json number --jq length)
    if [ "$merged" = 0 ]; then
        echo "no merged pull request has the head $1: nothing was removed" >&2
        exit 1
    fi
    git worktree remove ".claude/worktrees/$1"
    # The squashed commit on main replaces the branch's commits, so git
    # does not see the branch as merged
    git branch --quiet -D "$1"
    git fetch --prune origin
    git checkout --quiet --detach origin/main
    git fetch --quiet . origin/main:main

# List the worktrees and the open pull requests
work-list:
    @cd "{{ main }}" && git worktree list && gh pr list

# A topic names a branch and a directory, so it is a plain slug
_topic topic:
    @echo "$1" | grep -Eqx '[a-z0-9][a-z0-9-]*' || { echo "topic must be lowercase letters, digits, and hyphens: $1" >&2; exit 1; }
