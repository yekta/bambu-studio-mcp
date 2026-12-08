#!/bin/zsh
# Restart our app and screenshot its main window: scripts/shot.sh out.png [args...]
out=${1:-/tmp/bambu-mine.png}; shift
pkill -f "target/debug/bambu-studio" 2>/dev/null; sleep 0.5
cd "$(dirname $0)/.." && (./target/debug/bambu-studio "$@" > /tmp/bambu-app.log 2>&1 &)
for i in {1..40}; do id=$(/tmp/bambu-winid bambu-studio | head -1); [ -n "$id" ] && break; sleep 0.25; done
sleep ${SHOT_DELAY:-2}
id=$(/tmp/bambu-winid bambu-studio | head -1)
screencapture -x -o -l $id "$out" && echo "$out (window $id)"
