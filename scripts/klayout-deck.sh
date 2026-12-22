# SPDX-License-Identifier: GPL-3.0-or-later
# Run a PDK's own KLayout deck. Read by pdk-rules.sh and live-drc.sh, which set $work and $PDK_ROOT.

# KLayout can lock up with its own threads now and then: end it after three minutes, and try once more.
limited() {
  for attempt in 1 2; do
    status=0
    perl -e 'alarm shift; exec @ARGV or exit 127' 180 "$@" || status=$?
    [ "$status" = 142 ] || return "$status"
    echo "stopped after 180 s: $*" >&2
  done
  return 1
}

run_deck() { # name, PDK, cell: checks $work/name.gds, the findings go to $work/name.*lyrdb
  decks="$PDK_ROOT/$2/libs.tech/klayout"
  extra=
  case $2 in
    sky130*) deck="$decks/drc/sky130A_mr.drc"; set -- "$@" -rd feol=true -rd beol=true -rd offgrid=true ;;
    ihp*)
      deck="$decks/tech/drc/ihp-sg13g2.drc"
      # The PDK's own runner checks these rules too, unless told not to.
      extra="$decks/tech/drc/rule_decks/sg13g2_maximal.drc" ;;
    gf180*)
      # The deck is written for Ruby 3, and KLayout may have an older one: spell out the short methods.
      cp -R "$decks/tech/drc" "$work/$1.deck"
      for file in "$work/$1.deck"/*.rb; do
        sed -E 's/^( *)def ([A-Za-z_.?!]+(\([^)]*\))?) = (.+)$/\1def \2; \4; end/' "$file" > "$work/$1.rb"
        cp "$work/$1.rb" "$file"
      done
      deck="$work/$1.deck/gf180mcu.drc"; set -- "$@" -rd variant=D -rd threads=1 ;;
  esac
  name=$1 cell=$3; shift 3
  limited klayout -b -r "$deck" -rd input="$work/$name.gds" -rd report="$work/$name.lyrdb" -rd topcell="$cell" "$@"
  if [ -n "$extra" ]; then
    limited klayout -b -r "$extra" -rd input="$work/$name.gds" -rd report="$work/$name.extra.lyrdb" \
      -rd topcell="$cell" -rd log="$work/$name.extra.log"
  fi
}
