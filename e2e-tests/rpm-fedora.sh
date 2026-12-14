#!/usr/bin/env bash
# Install the test app's rpm on Fedora, start it, and remove it. Run it as root
# in a container made for that, such as
#
#   docker run --rm --shm-size 1g -v "$PWD:/repo:ro" -v <dist>:/dist:ro \
#     registry.fedoraproject.org/fedora:44 bash /repo/e2e-tests/rpm-fedora.sh \
#     /dist shinytauri-test-app 1.0.0 /dist/signer.pub
#
# Arguments: the folder that holds the rpm, the package's name, its version,
# and the public key that signed it, if any.
#
# The app must be one with the shinylive strategy, since there is no R here.
set -euo pipefail

dist=$1 name=$2 version=$3 key=${4:-}
out=/tmp/app.out
log="$HOME/.shinytauri/apps/$name/logs"
failed=0
fail() {
  echo "FAILED: $1"
  failed=1
}

rpm=$(find "$dist" -maxdepth 1 -name '*.rpm')
if [ -n "$key" ]; then
  { rpm --import "$key" && rpm --checksig --verbose "$rpm"; } || fail "the signature"
fi
# dnf finds what the rpm requires, which is what this is for.
dnf install -y --setopt=install_weak_deps=False "$rpm" xorg-x11-server-Xvfb
installed=$(rpm -q --queryformat '%{VERSION}' "$name")
echo "Installed version $installed"
[ "$installed" = "$version" ] || fail "the version is not $version"

# The app fails at once without a display, so the display must be there first.
export SHINYTAURI_DEBUG=1 LIBGL_ALWAYS_SOFTWARE=1 DISPLAY=:99
Xvfb "$DISPLAY" -screen 0 1280x1024x24 -nolisten tcp > /tmp/xvfb.out 2>&1 &
screen=$!
for _ in $(seq 100); do
  [ -S /tmp/.X11-unix/X99 ] && break
  sleep 0.1
done
[ -S /tmp/.X11-unix/X99 ] || { fail "the display"; cat /tmp/xvfb.out; }

"/usr/bin/$name" > "$out" 2>&1 &
app=$!

# The server answers without the window, so the app has started only when the
# window has loaded the app's page too.
ready() { grep -q 'Server ready on port ' "$log"/app-*.log 2> /dev/null; }
loaded() { grep -Eq 'mark page_finished [0-9]+ms http://127\.0\.0\.1:' "$out"; }
started=0
for _ in $(seq 240); do
  if ready && loaded; then
    started=1
    break
  fi
  kill -0 "$app" 2> /dev/null || break
  sleep 0.5
done
echo "The app's log:"
cat "$log"/app-*.log || true
if [ "$started" -eq 0 ]; then
  ready || fail "the app's server is not ready"
  loaded || fail "the window did not load the app's page"
  echo "The app's output:"
  cat "$out"
  echo "The processes:"
  ps -ef || true
  echo "The windows:"
  { dnf install -y xwininfo > /dev/null 2>&1 && xwininfo -root -tree; } || true
fi
kill "$app" 2> /dev/null || true
status=0
wait "$app" || status=$?
[ "$status" -eq 0 ] || fail "the app ended with status $status"
kill "$screen" || true

dnf remove -y "$name" || fail "the removal"
[ ! -e "/usr/bin/$name" ] || fail "/usr/bin/$name is still there"
[ "$failed" -eq 0 ] || exit 1
echo "The rpm installed, started and went away"
