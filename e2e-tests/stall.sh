#!/usr/bin/env bash
# The Linux start-up stall experiment, for an Ubuntu CI
# runner after the smoke runs.
#
# Usage: bash e2e-tests/stall.sh <command.json> <out dir>
#
# <command.json> is a `--launch run` command file from smoke.R, such as
# smoke-out/linux-demo-single-system-run.command.json. Each configuration
# launches that binary once under xvfb-run, waits up to 60 s for the app
# page, then stops it. Configurations C0, C1, C2, C3, C4, C5 and C6 run in
# that order. C4 sets the window theme, so only GTK's wait is left: its first
# navigation is expected at about 25.7 s.
#
# Writes into <out dir>:
#   stall-diagnostics.txt  the session bus and portal state
#   stall-<config>.log     each launch's output
#   stall-dbus-monitor.txt the session bus traffic during C0
#   stall.tsv              <config>, <mark name>, <ms> for every mark line,
#                          plus app_page_finished (its ms, or `timeout`)
#
# It reports and never fails: it always exits 0.
set -u

if [ "$#" -ne 2 ]; then
  echo "Usage: bash e2e-tests/stall.sh <command.json> <out dir>" >&2
  exit 0
fi

out="$2"
command=$(jq -r .command "$1")
resources=$(jq -r .resources "$1")
# The step runs even when the build before it failed. Without an app to
# launch, `pgrep -f` below would match other processes and stop them.
if [ -z "$command" ] || [ "$command" = "null" ] || [ ! -x "$command" ]; then
  echo "No app to launch from $1 (command: '$command'); skipping the stall experiment"
  exit 0
fi
mkdir -p "$out"
diagnostics="$out/stall-diagnostics.txt"
tsv="$out/stall.tsv"
: > "$tsv"

sudo apt-get install -y xdg-desktop-portal xdg-desktop-portal-gtk

# Once, before the launches (SL section 4.5).
{
  echo "DBUS_SESSION_BUS_ADDRESS=${DBUS_SESSION_BUS_ADDRESS-unset} XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR-unset} XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP-unset}"
  ls -la "${XDG_RUNTIME_DIR:-/nonexistent}" || true
  systemctl --user is-system-running || true
  systemctl --user status xdg-desktop-portal.service xdg-desktop-portal-gtk.service --no-pager || true
  ps -eo pid,ppid,etimes,cmd | grep -E 'dbus|portal' | grep -v grep || true
} > "$diagnostics" 2>&1

# Wait until `$1` seconds have passed since `$2`, a value of $SECONDS.
wait_since() {
  local rest=$(( $2 + $1 - SECONDS ))
  if [ "$rest" -gt 0 ]; then
    echo "Waiting ${rest} s before the next launch"
    sleep "$rest"
  fi
}

# launch <config> <command and arguments to run inside xvfb-run>
launch() {
  local config="$1"
  shift
  local log="$out/stall-$config.log"
  echo "Launching $config"
  xvfb-run -a -s "-screen 0 1280x1024x24" "$@" > "$log" 2>&1 &
  local runner=$!

  local found=0
  for _ in $(seq 60); do
    if grep -Eq 'mark page_finished [0-9]+ms http://127\.0\.0\.1' "$log"; then
      found=1
      break
    fi
    kill -0 "$runner" 2> /dev/null || break
    sleep 1
  done

  # The newest process running the command is the app itself: xvfb-run,
  # dbus-run-session and the C0 shell name the command too, and start first.
  local pid
  pid=$(pgrep -n -f "$command")
  if [ -n "$pid" ]; then
    kill -TERM "$pid"
  fi
  for _ in $(seq 15); do
    kill -0 "$runner" 2> /dev/null || break
    sleep 1
  done
  if kill -0 "$runner" 2> /dev/null; then
    echo "$config did not stop within 15 s; killing it"
    [ -n "$pid" ] && kill -KILL "$pid" 2> /dev/null
    kill -KILL "$runner" 2> /dev/null
  fi
  wait "$runner" 2> /dev/null

  sed -nE "s/^\[shinytauri\] mark ([A-Za-z0-9_]+) ([0-9]+)ms.*/$config\t\1\t\2/p" "$log" >> "$tsv"
  if [ "$found" -eq 1 ]; then
    sed -nE "s/^\[shinytauri\] mark page_finished ([0-9]+)ms http:\/\/127\.0\.0\.1.*/$config\tapp_page_finished\t\1/p" "$log" | head -n 1 >> "$tsv"
  else
    printf '%s\tapp_page_finished\ttimeout\n' "$config" >> "$tsv"
  fi
}

base=(env SHINYTAURI_DEBUG=1 "SHINYTAURI_RESOURCES=$resources")

# C0: GTK's debug messages, with dbus-monitor on the same session bus.
c0_started=$SECONDS
launch C0 bash -c 'dbus-monitor --session > "$1" 2>&1 & monitor=$!; shift; "$@"; kill "$monitor" 2> /dev/null' \
  _ "$out/stall-dbus-monitor.txt" "${base[@]}" G_MESSAGES_DEBUG=Gtk "$command"

# C1: no session bus.
launch C1 "${base[@]}" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent "$command"

# C2: no accessibility bus; spaced from C0 for the 120 s activation model.
wait_since 125 "$c0_started"
c2_started=$SECONDS
launch C2 "${base[@]}" NO_AT_BRIDGE=1 GTK_A11Y=none "$command"

# C3: WebKit without DMA-BUF and compositing; spaced from C2 likewise.
wait_since 125 "$c2_started"
c3_started=$SECONDS
launch C3 "${base[@]}" WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 "$command"

# C4: the window theme set, so tao does not ask the portal for it; spaced
# from C3 likewise.
wait_since 125 "$c3_started"
launch C4 "${base[@]}" SHINYTAURI_THEME=dark "$command"

# C5: a private session bus.
launch C5 "${base[@]}" dbus-run-session -- "$command"

# C6: no portal at all.
journalctl --user --no-pager -n 200 >> "$diagnostics" 2>&1 || true
sudo apt-get remove -y xdg-desktop-portal-gtk xdg-desktop-portal
launch C6 "${base[@]}" "$command"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo '```'
    cat "$tsv"
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
exit 0
