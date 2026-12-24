#!/usr/bin/env bash
#
# Install what the Tauri desktop crate needs to compile on Ubuntu (WebKitGTK and
# friends). Used by every Linux job in ci.yml and release.yml.
#
# Usage: scripts/install-linux-deps.sh [extra-package...]
#
# Bounded and retried, because this step has hung outright: on 2026-08-19 four
# Linux jobs sat in `apt-get` for six hours each while the identical step on a
# sibling runner finished in five minutes. apt has no timeout of its own, so a
# stalled mirror burns the whole job budget and reports nothing.

set -uo pipefail

# A package that wants to ask something must fail, not wait for an answer
# nobody can give.
export DEBIAN_FRONTEND=noninteractive

packages=(
  libgtk-3-dev
  libwebkit2gtk-4.1-dev
  libsoup-3.0-dev
  librsvg2-dev
  libayatana-appindicator3-dev
  "$@"
)

for attempt in 1 2 3; do
  echo "::group::apt attempt $attempt"
  # `-k 30`: apt ignores the SIGTERM `timeout` sends while it is mid-transaction,
  # so attempt 1 would "time out" without dying and keep the dpkg lock, failing
  # the next two on it. SIGKILL follows, and this repairs what it interrupted.
  if [ "$attempt" -gt 1 ]; then
    sudo dpkg --configure -a || true
  fi
  if timeout -k 30 240 sudo -E apt-get update \
     && timeout -k 30 420 sudo -E apt-get install -y "${packages[@]}"; then
    echo "::endgroup::"
    exit 0
  fi
  echo "::endgroup::"
  echo "apt attempt $attempt failed or timed out"
  sleep $((attempt * 15))
done
echo "::error::apt-get failed three times; this is an infrastructure problem, not the diff"
exit 1
