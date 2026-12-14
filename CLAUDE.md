# Gage connect

Thin client that copies native session files to gage-server. It does not parse
sessions.

## Check

These commands must pass before each push. CI runs the same commands.

```
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --check
cargo test --locked
```
