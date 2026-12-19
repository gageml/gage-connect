#!/bin/sh
# Installs Gage Connect for the current user and sets it up:
#
#   curl -fsSL https://gage.io/connect.sh | sh
#
# Run it again to upgrade. Set GAGE_INSTALL_DIR to install in a directory
# other than ~/.local/bin.
#
# gage-server serves its own copy of this file. This one is for testing.

set -eu

RELEASES="${GAGE_RELEASES:-https://github.com/gageml/gage-connect/releases}"
BIN="gage-connect"
# Which build to install: `release` is the latest release, `pre` is the
# pre-release build of every platform, and `dev` is the build of the latest
# commit on main, for Linux on x86_64. gage-server serves this file with
# `pre` here at https://gage.io/connect-pre.sh, and with `dev` at
# https://gage.io/connect-dev.sh.
CHANNEL="release"
# The applet
TRAY="gage-tray"

info() {
    printf '%s\n' "$*" >&2
}

err() {
    info "error: $*"
    exit 1
}

detect_target() {
    os="$(uname -s)"
    arch="$(uname -m)"
    # Under Rosetta 2, uname reports x86_64 on Apple Silicon.
    if [ "$os" = Darwin ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then
        arch=arm64
    fi
    case "$os/$arch" in
        Linux/x86_64 | Linux/amd64) echo x86_64-unknown-linux-gnu ;;
        Linux/aarch64 | Linux/arm64) echo aarch64-unknown-linux-gnu ;;
        Darwin/arm64) echo aarch64-apple-darwin ;;
        Darwin/x86_64) echo x86_64-apple-darwin ;;
        *) err "Gage Connect does not run on $os $arch" ;;
    esac
}

# The tag of the latest release, from where its page redirects to. The GitHub
# API would limit how many people on one network can install in an hour.
latest_tag() {
    url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$RELEASES/latest")"
    case "$url" in
        */tag/v*) echo "${url##*/}" ;;
        *) err "the latest release was not found" ;;
    esac
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1"
    else
        shasum -a 256 "$1"
    fi
}

# In a function, so that a download of this script that is cut off runs nothing.
main() {
    target="$(detect_target)"
    # One release holds the pre-release build, and another the development
    # build. Each build replaces the one before it.
    case "$CHANNEL" in
        pre) tag=pre ;;
        dev)
            tag=dev
            [ "$target" = x86_64-unknown-linux-gnu ] \
                || err "the development build is for Linux on x86_64 alone"
            ;;
        *) tag="$(latest_tag)" ;;
    esac
    name="$BIN-${tag#v}-$target"
    dir="${GAGE_INSTALL_DIR:-$HOME/.local/bin}"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT

    info "Installing Gage Connect $tag to $dir"
    curl -fsSL -o "$tmp/$name.tar.gz" "$RELEASES/download/$tag/$name.tar.gz"
    curl -fsSL -o "$tmp/SHA256SUMS" "$RELEASES/download/$tag/SHA256SUMS"
    expected="$(awk -v f="$name.tar.gz" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")"
    actual="$(sha256 "$tmp/$name.tar.gz")"
    [ -n "$expected" ] && [ "${actual%% *}" = "$expected" ] || err "the download is damaged"

    tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
    mkdir -p "$dir"
    # The applet first, since the program starts it. Each is put in place in
    # one step, so that one that runs is not written to.
    for program in "$TRAY" "$BIN"; do
        if [ -f "$tmp/$name/$program" ]; then
            install -m 0755 "$tmp/$name/$program" "$dir/.$program.new"
            mv -f "$dir/.$program.new" "$dir/$program"
        fi
    done
    rm -rf "$tmp"
    trap - EXIT

    case ":$PATH:" in
        *":$dir:"*) ;;
        *) info "Your shell does not find programs in $dir. Add it to your PATH to run $BIN by name." ;;
    esac
    # The input of this script is the script itself, so the questions are read
    # from the terminal.
    if (exec </dev/tty) 2>/dev/null; then
        exec "$dir/$BIN" installed </dev/tty
    fi
    info "Installed. To set it up, run:"
    info ""
    info "  $dir/$BIN init"
}

main "$@"
