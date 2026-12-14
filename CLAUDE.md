# Gage connect

Thin client that copies native session files to gage-server. It does not parse
sessions.

## Check

`just check` must pass before each push. It runs clippy, the format check, and
the tests. CI runs the same recipe.

`just` lists every recipe. A recipe that starts with `work-` is a step of the
version control workflow.
