#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Draw vias, wires, an inverter and transistors of every kind with FerroLayout's own commands and check them with the PDKs' rules in
# Magic and in KLayout, and an inverter made from its schematic also with LVS, and rows of the PDKs' own cells. Both are needed: Magic draws contact cuts anew when it reads a file, so it does
# not see whether they are placed right. Needs sky130A, gf180mcuD and ihp-sg13g2 in $PDK_ROOT.
#   PDK_ROOT=~/pdks scripts/pdk-rules.sh
set -eu
cd "$(dirname "$0")/.."
: "${PDK_ROOT:?set it to the folder of the PDKs}"
export PDK_ROOT
. scripts/klayout-deck.sh
cargo build --quiet --release --bin ferrolayout
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

in_magic() { # name, PDK, cell
  GDS="$work/$1.gds" CELL="$3" PDK_ROOT="$PDK_ROOT" magic -dnull -noconsole \
    -rcfile "$PDK_ROOT/$2/libs.tech/magic/$2.magicrc" scripts/drc.tcl < /dev/null
}

in_klayout() { # name, PDK, cell
  run_deck "$@"
  klayout -b -r scripts/drc-errors.rb -rd report="$work/$1.lyrdb"
}

check() { # name, PDK, edits, cell
  target/release/ferrolayout exec --pdk "$2" --commands "$3" -o "$work/$1.gds" > /dev/null
  bad=0
  for tool in magic klayout; do
    log="$work/$1.$tool.log"
    "in_$tool" "$1" "$2" "$4" > "$log" 2>&1 || true
    # Magic draws this SKY130 layer anew, and then finds its own narrow resistors side by side too narrow.
    grep '^DRC-ERROR' "$log" | grep -v 'RPM/URPM < 1.27um' > "$log.errors" || true
    if grep -q '^DRC-DONE' "$log" && [ ! -s "$log.errors" ]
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
devices() { # name, PDK
  klayout -b -r scripts/devices.rb -rd pdk="$1" > "$work/devices-$1.json"
  check "devices-$1" "$2" "$work/devices-$1.json" top
}
rings() { # PDK
  klayout -b -r scripts/rings.rb -rd pdk="$1" > "$work/rings-$1.json"
  check "rings-$1" "$1" "$work/rings-$1.json" top
}
passives() { # PDK: also their kinds and sizes, as LVS sees them
  name=passives-$1
  klayout -b -r scripts/passives.rb -rd pdk="$1" -rd netlist="$work/$name.spice" > "$work/$name.json"
  check "$name" "$1" "$work/$name.json" top || return 1
  klayout -b -r scripts/label-devices.rb -rd gds="$work/$name.gds" -rd pdk="$1" -rd netlist="$work/$name.spice"
  target/release/ferrolayout lvs "$work/$name.gds" "$work/$name.spice" --cell top --pdk "$1" \
    --pdk-root "$PDK_ROOT" --tool netgen > "$work/$name.log" 2>&1 \
    && echo "ok      $name matches in netgen" || { echo "FAILED  $name in netgen"; tail -n 12 "$work/$name.log"; return 1; }
}
row() { # PDK, library, start of its cell names, then each cell and where it goes: cells of the PDK side by side
  pdk=$1 library=$2 prefix=$3; shift 3
  steps=
  while [ $# -gt 0 ]; do
    steps="$steps${steps:+, }{\"id\": \"layout.instance.add\", \"params\": {\"of\": \"$prefix$1\", \"from\": \"$library\", \"at\": [$2, 0]}}"
    shift 2
  done
  echo "[$steps]" > "$work/row-$pdk.json"
  check "row-$pdk" "$pdk" "$work/row-$pdk.json" top
}
inverter() { # PDK: from the schematic to a layout that passes LVS too
  klayout -b -r scripts/inverter.rb -rd pdk="$1" -rd netlist="$work/$1" > "$work/inverter-$1.json"
  check "inverter-$1" "$1" "$work/inverter-$1.json" inverter || return 1
  for tool in netgen klayout; do
    target/release/ferrolayout lvs "$work/inverter-$1.gds" "$work/$1.$tool.spice" --cell inverter \
      --pdk "$1" --pdk-root "$PDK_ROOT" --tool $tool > "$work/$1.$tool.log" 2>&1 \
      && echo "ok      inverter-$1 matches in $tool" \
      || { echo "FAILED  inverter-$1 in $tool"; tail -n 12 "$work/$1.$tool.log"; return 1; }
  done
}
vias sky130A "67/20 68/20 69/20 70/20 71/20 72/20" "66/20" & a=$!
vias gf180mcuD "34/0 36/0 42/0 46/0 81/0" "30/0" & b=$!
vias ihp-sg13g2 "8/0 10/0 30/0 50/0 67/0 126/0 134/0" "5/0" & c=$!
check inverter sky130A examples/inverter-sky130A.json inverter & d=$!
devices sky130A sky130A & e=$!
devices gf180mcuD gf180mcuD & f=$!
devices gf180mcuD-5v gf180mcuD & g=$!
devices ihp-sg13g2 ihp-sg13g2 & h=$!
inverter sky130A & i=$!
inverter gf180mcuD & j=$!
inverter ihp-sg13g2 & k=$!
row sky130A sky130_fd_sc_hd sky130_fd_sc_hd__ tapvpwrvgnd_1 0 inv_1 0.46 nand2_1 1.84 inv_1 3.22 tapvpwrvgnd_1 4.6 & l=$!
row gf180mcuD gf180mcu_fd_sc_mcu7t5v0 gf180mcu_fd_sc_mcu7t5v0__ endcap 0 filltie 1.12 inv_1 2.24 nand2_1 4.48 filltie 7.28 endcap 8.4 & m=$!
row ihp-sg13g2 sg13g2_stdcell sg13g2_ fill_1 0 inv_1 0.48 nand2_1 1.92 fill_1 3.84 & n=$!
rings sky130A & o=$!
rings gf180mcuD & p=$!
rings ihp-sg13g2 & q=$!
passives sky130A & r=$!
passives gf180mcuD & s=$!
passives ihp-sg13g2 & t=$!
failed=0
for job in $a $b $c $d $e $f $g $h $i $j $k $l $m $n $o $p $q $r $s $t; do wait "$job" || failed=1; done
exit $failed
