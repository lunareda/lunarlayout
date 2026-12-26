#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Edit GDSII files at random in memory, save, undo and redo, and look for anything lost. Another seed
# makes other edits. The files themselves are only read.
#   find "$PDK_ROOT" -name '*.gds' | scripts/edit-files.sh [seed]
set -eu
cd "$(dirname "$0")/.."
cargo build --quiet --release -p lunarlayout-engine --example edit_files
tr '\n' '\0' | xargs -0 -n 20 -P 8 target/release/examples/edit_files "${1:-1}" -
