# Patterns and rules come from Gage

Gage (https://github.com/gageml/gage, checked out beside this repository at
`../gage` from the main directory) is the reference for how code here is
structured and written. Its architecture, coding practices, and rules took a
lot of work to settle. Use them here in place of new designs.

## Before writing code

- Read the rules in Gage's `CLAUDE.md` that cover the work. The sections that
  apply here are "Rust Rules" and "CLI rules". Follow them as if they were
  written in this repository.
- Find the Gage code that does the same kind of thing, and build from its
  structure, names, and comments. `gage-cli` is the reference for commands,
  dialogs, errors, and help text.
- Copy code in. Do not add a dependency on a Gage crate.
- Copy only what the change uses. Unused code fails the check here.

The Gage rules about the store schema, data access, the TUI, scanners, and
Rune do not apply, because this repository has none of those.

## The rules are open to change

A Gage rule or pattern is a starting point and not a fixed requirement.
Applying one afresh here is an occasion to evaluate it.

- When a rule or pattern fits poorly here, or a better form is apparent, say
  so to the user with the proposed change before departing from it.
- Record each agreed departure under "Departures" below, with its reason.
- When the improvement would also serve Gage, say that too. The user decides
  whether Gage changes.

## Borrowed so far

| Here | From Gage |
|---|---|
| `src/error.rs` | `gage-cli/src/error.rs` |
| `src/dialog.rs` | `gage-cli/src/dialog.rs` |
| `src/style.rs` | `gage-cli/src/style.rs`, `gage-core/src/style.rs` |
| `exit_code` in `src/main.rs` | `gage-cli/src/main.rs` |
| `src/cmd_init.rs` (the structure of a command) | `gage-cli/src/cmd_init.rs` |

## Departures

- `dialog::ask` is new. Gage's confirmation cancels the dialog when the user
  declines. `ask` returns the answer, for a question where declining selects
  a path and the dialog continues. `confirm_prompt` is built on it.
- `just check` runs `cargo fmt --check`, and Gage's runs `cargo fmt`. The
  check here is also the CI gate, so it must not rewrite files.
