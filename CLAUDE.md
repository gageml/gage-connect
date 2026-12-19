# Gage connect

Thin client that copies native session files to gage-server. It does not parse
sessions.

## Check

`just check` must pass before each push. It runs clippy, the format check, and
the tests. CI runs the same recipe.

## Release

The version in `Cargo.toml`, `gage-tray/Cargo.toml`, and `Cargo.lock` is that
of the next release, so the development build and the pre-release build are
named for the release they lead to: `0.3.0+dev.<commit>` and
`0.3.0+pre.<commit>`.

To release, push a tag named `v<version>` for the commit on `main` to release.
Right after it, raise the version to the one after it in a pull request: the
next patch version, unless the user names another.

`just pre-release` publishes a build of `main` for every platform, to try
before the tag. `connect-pre.sh` and `connect-pre.ps1` on gage.io install it.

## Recipes

`just` lists every recipe. A recipe that starts with `work-` is a step of the
version control workflow.
