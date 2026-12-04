#!/bin/zsh
# Build the forked Bambu Studio (incremental). Serialized with a lock so several
# people/agents can call it; prints the last errors. Usage: scripts/build-app.sh
set -u
ROOT="$(cd "$(dirname $0)/.." && pwd)"
LOCK=/tmp/bambu-app-build.lock
until mkdir "$LOCK" 2>/dev/null; do sleep 2; done
trap 'rmdir "$LOCK"' EXIT
cd "$ROOT/BambuStudio"
if [ ! -f build/arm64/build.ninja ]; then
  ./BuildMac.sh -s -x -t 13.3 > /tmp/bambu-app-build.log 2>&1
else
  cmake --build build/arm64 --config Release --target all > /tmp/bambu-app-build.log 2>&1 && \
  ./BuildMac.sh -s -x -t 13.3 -b >> /tmp/bambu-app-build.log 2>&1
fi
st=$?
grep -E "error:|FAILED" /tmp/bambu-app-build.log | head -40
echo "build exit: $st (full log /tmp/bambu-app-build.log); app: $ROOT/BambuStudio/build/arm64/BambuStudio/BambuStudio.app"
exit $st
