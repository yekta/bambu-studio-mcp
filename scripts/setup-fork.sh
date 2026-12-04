#!/bin/zsh
# Recreate the agent-enabled Bambu Studio fork: the official source at the tag our patches
# are based on, plus our commits (patches/bambu-studio). Then build deps and the app.
#   scripts/setup-fork.sh          # clone + patch
#   scripts/setup-fork.sh --build  # also build deps (long, once) and the app
set -eu
ROOT="$(cd "$(dirname $0)/.." && pwd)"
TAG=v02.09.02.62
cd "$ROOT"
if [ ! -d BambuStudio/.git ]; then
  git clone --depth 1 --branch "$TAG" https://github.com/bambulab/BambuStudio.git BambuStudio
fi
cd BambuStudio
if ! git rev-parse --verify -q agent-control >/dev/null; then
  git checkout -q -b agent-control
  git -c user.name=setup -c user.email=setup@localhost am -q "$ROOT"/patches/bambu-studio/*.patch
fi
echo "fork ready: $(git log --oneline -1)"
if [ "${1:-}" = "--build" ]; then
  [ -d deps/build/arm64/BambuStudio_deps ] || ./BuildMac.sh -d -x -t 13.3
  "$ROOT/scripts/build-app.sh"
fi
