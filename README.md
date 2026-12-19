# Gage connect

Thin client for Gage. It sends the sessions of the coding agents on a computer
to a Gage server: Claude Code, Codex, OpenCode, and Pi.

## Install

```sh
curl -fsSL https://gage.io/connect.sh | sh
```

This installs the program in `~/.local/bin` and sets Gage up. Run it again to
upgrade. The script is served by gage-server.

## In the background

Setup offers to keep Gage running. It then runs as a service of your user:

- On Linux it is the systemd unit `gage-connect.service`. `systemctl --user
  status gage-connect` shows its state, and `journalctl --user -u gage-connect`
  its log. On a server, `loginctl enable-linger` keeps it running after you log
  out.
- On macOS it is the launchd agent `io.gage.connect`. Its log is
  `~/.gage/connect/connect.log`. It needs a user who is logged in at the screen.

On Linux there is also an icon in the system tray, which is the program
`gage-tray`. It shows on every desktop with a tray for StatusNotifierItem icons.
GNOME has one only with an extension, which Ubuntu includes. Deleting data from
the icon asks in a dialog of `zenity`, and opens your page on Gage where that is
missing.

On macOS the icon is in the menu bar. It is the application `Gage` in your own
`Applications`, which setup puts together from `gage-tray`, and the launchd agent
`io.gage.menu-bar` starts it at login.

| Command                        | What it does                                |
| ------------------------------ | ------------------------------------------- |
| `gage-connect background`        | Installs the service and the icon           |
| `gage-connect background remove` | Removes them                                |
| `gage-connect pause`, `resume`     | Stops and resumes copying                   |
| `gage-connect stop`, `start`       | Stops Gage until the next login, starts it  |
| `gage-connect history 30`        | Copies sessions of the last 30 days, or `all` |
| `gage-connect sources claude pi` | Copies from these agents alone              |
| `gage-connect config --site work` | Names this site                           |
| `gage-connect uninstall`         | Removes Gage from this computer             |

When you delete your data from Gage, copying pauses on each of your computers
until you resume it there.

## Run from source

This needs [Rust](https://rustup.rs) and [just](https://just.systems).

```sh
just build          # the applet has to be beside the program
just run init       # sets up and copies your latest sessions
just run status     # shows what is running and what is copied
just run run        # copies in this terminal, until Ctrl-C
```

`init` opens a browser to log in, and the browser is then logged in to Gage
too. Over SSH, or with `--device-code`, it shows a code to approve on GitHub in
any browser. Later commands use the server that it logged in to. For a server
other than https://gage.io, give `init` a `--server` or set `GAGE_SERVER`.

The first `just run` is the recipe, and what follows goes to `gage-connect`.
One `run` can go on at a time for each Gage home, and the service is one. To
send sessions once and exit, use `just run push`. `just run help` lists every
command.

## Configuration

The config is `config.toml` in the Gage home, which is `~/.gage` unless
`GAGE_HOME` says otherwise. Gage uses the same file.

```toml
[site]
name = "work"                 # default is user@hostname

[connect]                     # written by init
sources = ["claude", "pi"]
since = "2026-11-28T09:30:00+01:00"  # older sessions are not copied

[native]
other = "claude:/srv/claude"  # another place to find sessions
```
