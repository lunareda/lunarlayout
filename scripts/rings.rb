# SPDX-License-Identifier: GPL-3.0-or-later
# Commands for LunarLayout that put guard rings of every kind around transistors. Used by pdk-rules.sh.
#   klayout -b -r rings.rb -rd pdk=sky130A
require 'json'

# N and P transistors with their least length, for low and for high voltage.
models = {
  'sky130A' => [%w[sky130_fd_pr__nfet_01v8 sky130_fd_pr__pfet_01v8], %w[sky130_fd_pr__nfet_g5v0d10v5 sky130_fd_pr__pfet_g5v0d10v5]],
  'gf180mcuD' => [%w[nfet_03v3 pfet_03v3], %w[nfet_06v0 pfet_06v0]],
  'ihp-sg13g2' => [%w[sg13_lv_nmos sg13_lv_pmos], %w[sg13_hv_nmos sg13_hv_pmos]]
}.fetch($pdk)
steps = []
models.each_with_index do |(n, p), high|
  [[n, 'substrate', 1], [n, 'substrate', 3], [n, 'well_ring', 1], [n, 'well_ring', 2], [p, 'well', 1], [p, 'well', 5],
   [p, 'substrate', 1]].each_with_index do |(model, kind, rows), i|
    netlist = ".subckt top a b\nXM#{high}#{i} d#{high}#{i} g#{high}#{i} s#{high}#{i} b#{high}#{i} #{model} W=4 L=1 nf=2 m=1\n.ends\n"
    steps << { id: 'layout.devices.place', params: { netlist: netlist, at: [i * 40, high * 40] } }
    steps << { id: 'layout.ring.add', params: { kind: kind, rows: rows } }
  end
end
puts JSON.generate(steps)
