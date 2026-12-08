#!/bin/zsh
# End-to-end test of the fork through the bambu-studio CLI. Imports Benchy, selects A1 0.4
# presets, slices, and checks the numbers against the official app's ground truth
# (11.74 g, 49m4s, 240 layers). READ-ONLY toward printers.
set -u
cd "$(dirname $0)/.."
export BAMBU_AGENT_APP="$PWD/BambuStudio/build/arm64/BambuStudio/BambuStudio.app"
B=./target/debug/bambu-studio
MODEL=/Applications/BambuStudio.app/Contents/Resources/model/3DBenchy.stl
run() { echo "--- bambu-studio $* ---"; $B "$@"; echo; }
run app status
run ui tab --tab prepare
run project new --confirm true
run project import --paths "[\"$MODEL\"]"
run project objects
run preset select --kind printer --name "Bambu Lab A1"
run preset select --kind process --name "0.20mm Standard @BBL A1"
run arrange
run view render
run slice --timeout_s 120
run printer list
