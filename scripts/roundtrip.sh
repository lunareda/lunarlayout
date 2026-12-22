#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Open and save GDSII files with FerroLayout and compare them in KLayout: nothing may be lost.
#   find "$PDK_ROOT" -name '*.gds' | scripts/roundtrip.sh
set -eu
cd "$(dirname "$0")/.."
cargo build --quiet --release --bin ferrolayout
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
echo '[]' > "$work/none.json"
export work
# One KLayout for some files at a time: starting it takes longer than most comparisons.
tr '\n' '\0' | xargs -0 -n 24 -P 6 sh -c '
  part=$(mktemp -d "$work/part.XXXXXX")
  failed=0 n=0
  for file do
    n=$((n + 1))
    if target/release/ferrolayout exec "$file" --commands "$work/none.json" -o "$part/$n.gds" > /dev/null
    then printf "%s\t%s\n" "$file" "$part/$n.gds" >> "$part/pairs"
    else echo "NOT SAVED $file"; failed=1
    fi
  done
  if [ -s "$part/pairs" ]; then
    klayout -b -r scripts/compare-gds.rb -rd list="$part/pairs" || failed=1
  fi
  rm -rf "$part"
  exit $failed
' sh
