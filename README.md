# Gage connect

Thin client for Gage. It sends the sessions of the coding agents on a computer
to a Gage server: Claude Code, Codex, OpenCode, and Pi.

## Run from source

This needs [Rust](https://rustup.rs) and [just](https://just.systems).

```sh
just run init       # sets up and starts copying, until Ctrl-C
just run status     # shows what is running and what is copied
just run run        # starts copying again
```

`init` opens a browser to sign in, and the browser is then signed in to Gage
too. Over SSH, or with `--device-code`, it shows a code to approve on GitHub in
any browser. Later commands use the server that it signed in to. For a server
other than https://gage.io, give `init` a `--server` or set `GAGE_SERVER`.

The first `just run` is the recipe, and what follows goes to `gage-connect`.

`gage-connect run` stays in the foreground. At first it sends every session of
the agents chosen in `init`. To send fewer, name the sources or limit the age,
as in `just run run claude --days 7`. It can be stopped at any time, and
continues where it was when it is run again. One can run at a time for each Gage
home.

To keep it running on a server after you log out:

```sh
nohup just run run > run.log 2>&1 &
```

To send sessions once and exit, use `just run push`, which takes the same
`--days`. `just run help` lists every command.

## Configuration

The config is `config.toml` in the Gage home, which is `~/.gage` unless
`GAGE_HOME` says otherwise. Gage uses the same file.

```toml
[site]
name = "work"                 # default is user@hostname

[connect]                     # written by init
sources = ["claude", "pi"]

[native]
other = "claude:/srv/claude"  # another place to find sessions
```
