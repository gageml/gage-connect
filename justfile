set positional-arguments

# The main directory: the workspace that holds `.git`. A checkout without
# jj, as in CI, is its own main directory.
main := `jj workspace root --name default 2>/dev/null || pwd`

# Every workspace builds into the main directory's target, so a new
# workspace reuses what is already compiled.
export CARGO_TARGET_DIR := main / "target"

# Show this help and exit
help:
    @just -l --unsorted

# Build gage-connect
build:
    cargo build --locked

# Run gage-connect with the given arguments
run *args:
    @cargo run --quiet --locked -- "$@"

# Run tests
test:
    cargo test --locked

# Full verification gate for the current directory: clippy, fmt, tests
check:
    cargo clippy --locked --all-targets -- -D warnings
    cargo fmt --check
    cargo test --locked

# Bring the main directory to current main and create the workspace
# workspaces/<topic>.
#
# Start a change in workspaces/<topic>
work-start topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    jj git fetch
    jj new main
    mkdir -p workspaces
    jj workspace add "workspaces/$1" --name "$1" -r main

# The workspace must have no uncommitted changes. The topic bookmark
# is created at the last commit, or moved to it.
#
# Check the topic's workspace and push its bookmark
work-push topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}/workspaces/$1"
    if [ -n "$(jj diff --summary -r @)" ]; then
        echo "workspaces/$1 has uncommitted changes: run jj commit first" >&2
        exit 1
    fi
    just check
    jj bookmark set "$1" -r @-
    jj git push --bookmark "$1"

# Arguments after the topic go to `gh pr create`. With none, the title
# and body come from the commit.
#
# Open the topic's pull request and wait for its checks
work-pr topic *args: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    topic=$1
    shift
    if [ $# -eq 0 ]; then
        # gh cannot read the commit of a bookmark that git has no branch
        # for, so the text comes from jj
        description=$(jj log -r "$topic" --no-graph -T description)
        set -- --title "$(head -n 1 <<<"$description")" --body "$(tail -n +3 <<<"$description")"
    fi
    gh pr create --base main --head "$topic" "$@"
    # The main directory can hold an older justfile than this one
    "{{ just_executable() }}" --justfile "{{ justfile() }}" work-checks "$topic"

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

# Fetches, forgets and deletes the workspace, and brings the main
# directory to current main. Refuses when no pull request with this
# head is merged.
#
# Finish a merged change and delete its workspace
work-finish topic: (_topic topic)
    #!/usr/bin/env bash
    set -euo pipefail
    cd "{{ main }}"
    merged=$(gh pr list --head "$1" --state merged --json number --jq length)
    if [ "$merged" = 0 ]; then
        echo "no merged pull request has the head $1: nothing was deleted" >&2
        exit 1
    fi
    jj git fetch
    jj workspace forget "$1"
    rm -rf "workspaces/$1"
    jj new main

# List the workspaces and the open pull requests
work-list:
    @cd "{{ main }}" && jj workspace list && gh pr list

# A topic names a bookmark and a directory, so it is a plain slug
_topic topic:
    @echo "$1" | grep -Eqx '[a-z0-9][a-z0-9-]*' || { echo "topic must be lowercase letters, digits, and hyphens: $1" >&2; exit 1; }
