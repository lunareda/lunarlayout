#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Draw vias, wires and an inverter with FerroLayout's own commands and check them with the PDKs' rules in
# Magic and in KLayout. Both are needed: Magic draws contact cuts anew when it reads a file, so it does
# not see whether they are placed right. Needs sky130A, gf180mcuD and ihp-sg13g2 in $PDK_ROOT.
#   PDK_ROOT=~/pdks scripts/pdk-rules.sh
set -eu
cd "$(dirname "$0")/.."
: "${PDK_ROOT:?set it to the folder of the PDKs}"
cargo build --quiet --release --bin ferrolayout
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

in_magic() { # name, PDK, cell
  GDS="$work/$1.gds" CELL="$3" PDK_ROOT="$PDK_ROOT" magic -dnull -noconsole \
    -rcfile "$PDK_ROOT/$2/libs.tech/magic/$2.magicrc" scripts/drc.tcl < /dev/null
}

in_klayout() { # name, PDK, cell
  decks="$PDK_ROOT/$2/libs.tech/klayout"
  case $2 in
    sky130*) deck="$decks/drc/sky130A_mr.drc"; set -- "$@" -rd feol=true -rd beol=true -rd offgrid=true ;;
    ihp*) deck="$decks/tech/drc/ihp-sg13g2.drc" ;;
    gf180*)
      # The deck is written for Ruby 3, and KLayout may have an older one: spell out the short methods.
      cp -R "$decks/tech/drc" "$work/$1.deck"
      for file in "$work/$1.deck"/*.rb; do
        sed -E 's/^( *)def ([A-Za-z_.?!]+(\([^)]*\))?) = (.+)$/\1def \2; \4; end/' "$file" > "$work/$1.rb"
        cp "$work/$1.rb" "$file"
      done
      deck="$work/$1.deck/gf180mcu.drc"; set -- "$@" -rd variant=D ;;
  esac
  name=$1 cell=$3; shift 3
  klayout -b -r "$deck" -rd input="$work/$name.gds" -rd report="$work/$name.lyrdb" -rd topcell="$cell" "$@"
  klayout -b -r scripts/drc-errors.rb -rd report="$work/$name.lyrdb"
}

check() { # name, PDK, edits, cell
  target/release/ferrolayout exec --pdk "$2" --commands "$3" -o "$work/$1.gds" > /dev/null
  bad=0
  for tool in magic klayout; do
    log="$work/$1.$tool.log"
    "in_$tool" "$1" "$2" "$4" > "$log" 2>&1 || true
    if grep -q '^DRC-DONE' "$log" && ! grep '^DRC-ERROR' "$log" > "$log.errors"
    then echo "ok      $1 in $tool"
    else echo "FAILED  $1 in $tool"; cat "$log.errors" 2> /dev/null; tail -n 3 "$log"; bad=1
    fi
  done
  return $bad
}
vias() { # PDK, metals, other layers with a contact
  klayout -b -r scripts/vias.rb -rd metals="$2" -rd low="$3" > "$work/$1.json"
  check "vias-$1" "$1" "$work/$1.json" top
}
vias sky130A "67/20 68/20 69/20 70/20 71/20 72/20" "66/20" & a=$!
vias gf180mcuD "34/0 36/0 42/0 46/0 81/0" "30/0" & b=$!
vias ihp-sg13g2 "8/0 10/0 30/0 50/0 67/0 126/0 134/0" "5/0" & c=$!
check inverter sky130A examples/inverter-sky130A.json inverter & d=$!
failed=0
for job in $a $b $c $d; do wait "$job" || failed=1; done
exit $failed
