#!/usr/bin/env bash
# Installs gage-connect and the icon on macOS, as a user does, and goes through
# what the user can do with them. The programs are those in BUILD_DIR.
#
#   ci/macos.sh BUILD_DIR
#
# It changes the programs and agents of the user it runs as, so it is for a
# computer of the CI alone.
set -euo pipefail

[ "${CI:-}" = true ] || { echo "this is for the CI alone" >&2; exit 1; }
build="$(cd "$1" && pwd)"
repo="$(cd "$(dirname "$0")/.." && pwd)"
work="$(mktemp -d)"
port=3917
url="http://127.0.0.1:$port"
domain="gui/$(id -u)"
service="$domain/io.gage.connect"
icon="$domain/io.gage.menu-bar"
agents="$HOME/Library/LaunchAgents"
app="$HOME/Applications/Gage Connect.app"

# A name with a space shows what is not quoted.
export GAGE_HOME="$work/gage home" CLAUDE_CONFIG_DIR="$work/claude"
export CODEX_HOME="$work/codex" PI_CODING_AGENT_DIR="$work/pi" XDG_DATA_HOME="$work/data"
export GAGE_INSTALL_DIR="$work/bin" GAGE_RELEASES="$url/releases"
export PATH="$work/bin:$PATH"

step() { printf '\n== %s\n' "$*"; }

server=
finish() {
    status=$?
    if [ "$status" -ne 0 ]; then
        echo "-- FAILED"
        launchctl print "$service" 2>&1 | head -40 || true
        launchctl print "$icon" 2>&1 | head -40 || true
        cat "$GAGE_HOME"/connect/{connect.log,activity.json,control.json} 2>/dev/null || true
    fi
    [ -z "$server" ] || kill "$server"
}
trap finish EXIT

# Wait until a command works, for 30 seconds.
until_ok() {
    for _ in $(seq 60); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.5
    done
    echo "this did not come true: $*" >&2
    return 1
}

not() { ! "$@"; }
has_sessions() { [ "$(curl -fsS "$url/test/sessions")" = "{\"sessions\": $1, \"whole\": $1}" ]; }
is_phase() { grep -q "\"name\": \"$1\"" "$GAGE_HOME/connect/activity.json"; }
pid_of() { launchctl print "$1" 2>/dev/null | awk '$1 == "pid" { print $3; exit }'; }
is_running() { [ -n "$(pid_of "$1")" ]; }
# Write a session that was last changed some hours ago.
session() {
    local id file
    id="$(uuidgen | tr '[:upper:]' '[:lower:]')"
    file="$CLAUDE_CONFIG_DIR/projects/-app/$id.jsonl"
    printf '{"type":"user","message":{"content":"session %s"}}\n' "$1" >"$file"
    touch -mt "$(date "-v-${2:-0}H" +%Y%m%d%H%M.%S)" "$file"
}

step "A release and a server"
version="$("$build/gage-connect" --version | awk '{ print $2 }')"
name="gage-connect-$version-$(uname -m | sed s/arm64/aarch64/)-apple-darwin"
mkdir -p "$work/release" "$work/$name" "$CLAUDE_CONFIG_DIR/projects/-app" "$GAGE_HOME/connect"
cp "$build/gage-connect" "$build/gage-tray" "$work/$name/"
tar -C "$work" -czf "$work/release/$name.tar.gz" "$name"
(cd "$work/release" && shasum -a 256 ./*.tar.gz | sed 's| \./| |' >SHA256SUMS)
python3 "$repo/ci/server.py" "$port" "$work/release" "$version" &
server=$!
until_ok curl -fsS "$url/test/sessions"
for n in $(seq 120); do session "$n" "$n"; done
printf '{"server":"%s","secret":"test-secret"}' "$url" >"$GAGE_HOME/connect/credential.json"

step "Install without a terminal"
sh "$repo/scripts/connect.sh" </dev/null
[ -x "$work/bin/gage-connect" ] && [ -x "$work/bin/gage-tray" ]

step "Set up"
gage-connect init --yes
has_sessions 100
until_ok is_running "$service"
until_ok is_phase up_to_date
until_ok is_running "$icon"
gage-connect status
launchctl print "$service" | head -30

step "The icon stays"
sleep 5
is_running "$icon"
plutil -lint "$app/Contents/Info.plist" "$agents"/io.gage.*.plist
ps -o args= -p "$(pid_of "$icon")" | grep -qx "$app/Contents/MacOS/Gage Connect"

step "A new session is copied"
session new
until_ok has_sessions 101

step "Pause and resume"
gage-connect pause
until_ok is_phase paused
session paused
sleep 7
has_sessions 101
gage-connect resume
until_ok has_sessions 102

step "All of the history"
gage-connect history all
until_ok has_sessions 122

step "A failure starts it again, and the user's stop does not"
old="$(pid_of "$service")"
kill -KILL "$old"
until_ok is_running "$service"
[ "$(pid_of "$service")" != "$old" ]
gage-connect stop
not is_running "$service"
not is_running "$icon"
is_phase stopped
sleep 12
not is_running "$service"
gage-connect start
until_ok is_running "$service"
until_ok is_phase up_to_date

step "Open the application, as after it was quit"
open "$app"
until_ok pgrep -f "$app/Contents/MacOS/Gage Connect"
grep -q "$(pgrep -f "$app/Contents/MacOS/Gage Connect")" "$GAGE_HOME/connect/applet.lock"

step "Upgrade while it runs, in a terminal"
old="$(pid_of "$service")"
script -q "$work/upgrade.log" sh "$repo/scripts/connect.sh" </dev/null
cat "$work/upgrade.log"
grep -q "is installed" "$work/upgrade.log"
until_ok is_running "$service"
[ "$(pid_of "$service")" != "$old" ]
until_ok is_running "$icon"
[ "$(pgrep -f "$app/Contents/MacOS/Gage Connect" | wc -l)" -eq 1 ]

step "Deleted data is not sent again"
curl -fsS -X POST "$url/test/delete"
session after
until_ok is_phase deleted
has_sessions 0
gage-connect resume
until_ok has_sessions 123

step "Uninstall"
gage-connect uninstall --yes
not is_running "$service"
not is_running "$icon"
not pgrep -f "$app/Contents/MacOS/Gage Connect"
for left in "$app" "$agents"/io.gage.*.plist "$work/bin/gage-connect" "$work/bin/gage-tray" \
    "$GAGE_HOME/connect/credential.json"; do
    [ ! -e "$left" ] || { echo "left behind: $left" >&2; exit 1; }
done

step "It all worked"
