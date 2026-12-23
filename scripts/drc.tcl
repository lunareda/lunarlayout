# SPDX-License-Identifier: GPL-3.0-or-later
# Run Magic's full DRC on the cell CELL of the file GDS. Used by pdk-rules.sh.
gds read $env(GDS)
load $env(CELL)
select top cell
drc euclidean on
drc style drc(full)
drc check
drc catchup
foreach {rule boxes} [drc listall why] { puts "DRC-ERROR $rule: [lrange $boxes 0 3]" }
puts "DRC-DONE"
quit -noprompt
