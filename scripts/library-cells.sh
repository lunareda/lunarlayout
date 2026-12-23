#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Place every cell of the libraries of a PDK in new layouts, one for each file, and compare the copies with
# the libraries in KLayout. Needs jq.
#   PDK_ROOT=~/pdks scripts/library-cells.sh sky130A gf180mcuD ihp-sg13g2
set -eu
cd "$(dirname "$0")/.."
: "${PDK_ROOT:?set it to the folder of the PDKs}"
export PDK_ROOT
cargo build --quiet --release --bin ferrolayout
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export work
echo '[{"id": "layout.library.find", "params": {"limit": 100000}}]' > "$work/find.json"
for pdk; do
  target/release/ferrolayout exec --pdk "$pdk" --commands "$work/find.json" > "$work/$pdk.json"
  # One file with commands for each library: all cells that no other cell of it uses.
  jq -r '.results[0].problems[]' "$work/$pdk.json"
  jq -c '.results[0].cells | map(select(.top)) | group_by(.from)[] | {from: .[0].from, steps: (to_entries
    | map({id: "layout.instance.add", params: {of: .value.cell, from: .value.from, at: [.key * 10, 0]}}))}' \
    "$work/$pdk.json" | while read -r line; do
    from=$(printf '%s' "$line" | jq -r .from)
    name="$pdk.$(printf '%s' "$from" | tr / .)"
    printf '%s' "$line" | jq .steps > "$work/$name.steps"
    case $from in
      */*) file="${from%%/*}/gds/${from#*/}.gds" ;;
      *) file="$from/gds/$from.gds" ;;
    esac
    printf '%s\0%s\0%s\0' "$pdk" "$name" "$PDK_ROOT/$pdk/libs.ref/$file"
  done
done > "$work/all"
xargs -0 -n 3 -P 6 sh -c '
  target/release/ferrolayout exec --pdk "$1" --commands "$work/$2.steps" -o "$work/$2.gds" > /dev/null \
    || { echo "NOT PLACED $3"; exit 1; }
  klayout -b -r scripts/library-cells.rb -rd from="$3" -rd to="$work/$2.gds"
  status=$?
  rm -f "$work/$2.gds"
  exit $status
' sh < "$work/all"
