#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Compare live DRC with the PDKs' own decks on cells of the foundry libraries and on vias, whole and damaged
# at random.
# Whatever live DRC reports, the deck must report too. Needs KLayout, and sky130A, gf180mcuD and
# ihp-sg13g2 in $PDK_ROOT. Another seed takes other cells and does other damage.
#   PDK_ROOT=~/pdks scripts/live-drc.sh [seed]
set -eu
cd "$(dirname "$0")/.."
: "${PDK_ROOT:?set it to the folder of the PDKs}"
. scripts/klayout-deck.sh
seed=${1:-1}
cargo build --quiet --release --bin lunarlayout
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
echo '[{ "id": "layout.check" }]' > "$work/check.json"

compare() { # name, PDK, cells, layers to damage, more for live-drc-cells.rb
  name=$1 pdk=$2 cells=$3 layers=$4; shift 4
  klayout -b -r scripts/live-drc-cells.rb -rd input="$cells" -rd output="$work/$name.gds" \
    -rd layers="$layers" -rd seed="$seed" "$@"
  set -- "$name" "$pdk"
  target/release/lunarlayout exec "$work/$1.gds" --pdk "$2" --commands "$work/check.json" > "$work/$1.json"
  run_deck "$1" "$2" top > "$work/$1.log" 2>&1 || { tail -n 5 "$work/$1.log"; return 1; }
  echo "== $1 ($2)" > "$work/$1.txt"
  klayout -b -r scripts/live-drc-compare.rb -rd live="$work/$1.json" \
    -rd reports="$(echo "$work/$1".*lyrdb)" >> "$work/$1.txt"
  cat "$work/$1.txt"
  grep -q '^LIVE-DRC-DONE .* 0 not in the deck' "$work/$1.txt"
}
cells() { # name, PDK, library, layers
  compare "$1" "$2" "$PDK_ROOT/$2/libs.ref/$3" "$4" -rd count=60
}
# The cells use the lower layers only: for the others, vias and wires between all metals.
vias() { # name, PDK, metals, cuts
  klayout -b -r scripts/vias.rb -rd metals="$3" -rd low="" > "$work/$1.edits"
  target/release/lunarlayout exec --pdk "$2" --commands "$work/$1.edits" -o "$work/$1.whole.gds" > /dev/null
  compare "$1" "$2" "$work/$1.whole.gds" "$3 $4" -rd count=1 -rd damages=80 -rd widest=1000
}
jobs=
cells sky sky130A sky130_fd_sc_hd/gds/sky130_fd_sc_hd.gds \
  "64/20 65/20 65/44 66/20 66/44 67/20 67/44 68/20" & jobs="$jobs $!"
cells gf gf180mcuD gf180mcu_as_sc_mcu7t3v3/gds/gf180mcu_as_sc_mcu7t3v3.gds "22/0 30/0 33/0 34/0" & jobs="$jobs $!"
cells ihp ihp-sg13g2 sg13g2_stdcell/gds/sg13g2_stdcell.gds "1/0 5/0 6/0 8/0" & jobs="$jobs $!"
vias sky-vias sky130A "67/20 68/20 69/20 70/20 71/20 72/20" "67/44 68/44 69/44 70/44 71/44" & jobs="$jobs $!"
vias gf-vias gf180mcuD "34/0 36/0 42/0 46/0 81/0" "35/0 38/0 40/0 41/0" & jobs="$jobs $!"
vias ihp-vias ihp-sg13g2 "8/0 10/0 30/0 50/0 67/0 126/0 134/0" "19/0 29/0 49/0 66/0 125/0 133/0" & jobs="$jobs $!"
failed=0
for job in $jobs; do wait "$job" || failed=1; done
exit $failed
