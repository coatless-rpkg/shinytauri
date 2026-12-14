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

rpm=$(find "$dist" -maxdepth 1 -name '*.rpm')
if [ -n "$key" ]; then
  rpm --import "$key"
  rpm --checksig --verbose "$rpm"
fi
# dnf finds what the rpm requires, which is what this is for.
dnf install -y --setopt=install_weak_deps=False "$rpm" xorg-x11-server-Xvfb
installed=$(rpm -q --queryformat '%{VERSION}' "$name")
echo "Installed version $installed"
test "$installed" = "$version"

export SHINYTAURI_DEBUG=1 LIBGL_ALWAYS_SOFTWARE=1 DISPLAY=:99
Xvfb "$DISPLAY" -screen 0 1280x1024x24 -nolisten tcp &
screen=$!
"/usr/bin/$name" > /tmp/app.out 2>&1 &
app=$!

log="$HOME/.shinytauri/apps/$name/logs"
status=1
for _ in $(seq 240); do
  if grep -q 'Server ready on port ' "$log"/app-*.log 2> /dev/null; then
    status=0
    break
  fi
  kill -0 "$app" 2> /dev/null || break
  sleep 0.5
done
cat "$log"/app-*.log || true
if [ "$status" -ne 0 ]; then
  echo "The app's server was not ready. Its output:"
  cat /tmp/app.out
  exit 1
fi
kill "$app"
wait "$app" || { echo "The app ended with status $?"; exit 1; }
kill "$screen"

dnf remove -y "$name"
test ! -e "/usr/bin/$name"
echo "The rpm installed, started and went away"
