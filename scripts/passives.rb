# SPDX-License-Identifier: GPL-3.0-or-later
# Commands for LunarLayout that place resistors and capacitors of every kind a PDK has, in several sizes, and
# their netlist for LVS. Used by pdk-rules.sh.
#   klayout -b -r passives.rb -rd pdk=sky130A -rd netlist=passives.spice
require 'json'

# Nodes, model, and sizes as the PDK's symbols write them, in micrometres.
sky = ->(w, l) { "W=#{w} L=#{l}" }
sky_l = ->(_, l) { "L=#{l}" }
gf = ->(w, l) { "r_width=#{w}u r_length=#{l}u" }
gf_c = ->(w, l) { "c_width=#{w}u c_length=#{l}u" }
ihp = ->(w, l) { "w=#{w}u l=#{l}u" }
devices = {
  'sky130A' => [
    *%w[0p35 0p69 1p41 2p85 5p73].flat_map { |w| %w[high xhigh].map { |k| [3, "sky130_fd_pr__res_#{k}_po_#{w}", sky_l, [[0, 3]]] } },
    [2, 'sky130_fd_pr__res_generic_po', sky, [[0.33, 2], [1, 5]]],
    [2, 'sky130_fd_pr__cap_mim_m3_1', sky, [[1, 1], [3, 4], [20, 10]]],
    [2, 'sky130_fd_pr__cap_mim_m3_2', sky, [[2, 2], [3, 4], [20, 10]]]
  ],
  'gf180mcuD' => [
    *%w[ppolyf_u npolyf_u ppolyf_s npolyf_s].map { |m| [3, m, gf, [[0.8, 1], [2, 6]]] },
    [3, 'ppolyf_u_1k', gf, [[1, 1], [2, 6]]],
    [2, 'cap_mim_2f0fF', gf_c, [[5, 5], [10, 20]]]
  ],
  'ihp-sg13g2' => [
    *%w[rsil rppd].map { |m| [3, m, ihp, [[0.5, 0.5], [2, 6]]] },
    [3, 'rhigh', ihp, [[0.5, 0.96], [2, 6]]],
    [2, 'cap_cmim', ihp, [[1.15, 1.15], [7, 7], [20, 10]]]
  ]
}.fetch($pdk)
lines = devices.flat_map { |nodes, model, words, sizes| sizes.map { |w, l| [nodes, model, words.(w, l)] } }
# All of them are over the substrate, which has no pin.
substrate = $pdk =~ /ihp/ ? 'sub' : 'VSUBS'
# All of them are over the substrate, which has no pin.
substrate = $pdk =~ /ihp/ ? 'sub' : 'VSUBS'
lines = lines.each_with_index.map do |(nodes, model, size), i|
  nets = (1..nodes).map { |n| n == 3 ? substrate : "n#{i}_#{n}" }
  "X#{i + 1} #{nets.join(' ')} #{model} #{size}"
end
pins = lines.flat_map { |line| line.scan(/n\d+_\d/) }
netlist = ".subckt top #{pins.join(' ')}\n#{lines.join("\n")}\n.ends\n"
File.write($netlist, netlist)
puts JSON.generate([{ id: 'layout.devices.place', params: { netlist: netlist } }])
