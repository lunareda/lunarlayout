# SPDX-License-Identifier: GPL-3.0-or-later
# Commands for LunarLayout that make an inverter from its schematic: place the devices, wire them, and
# label the pins. Also writes the netlist as each LVS
# tool wants it. Used by pdk-rules.sh.
#   klayout -b -r inverter.rb -rd pdk=sky130A -rd netlist=inverter
require 'json'

# Models, gate length, metal with its label and pin layers, and the x of source, gate, drain and of the
# wire of the output; then the y of ties, sources and gate contacts, N first.
nmos, pmos, l, metal, label, pin, xs, ys = {
  'sky130A' => ['sky130_fd_pr__nfet_01v8', 'sky130_fd_pr__pfet_01v8', 0.15, '67/20', '67/5', '67/16',
                [0.125, 0.34, 0.555, 0.9], [0.205, 1.31, 2.085, 4.765, 6.09, 7.695]],
  'gf180mcuD' => ['nfet_03v3', 'pfet_03v3', 0.28, '34/0', '34/10', nil,
                  [0.18, 0.58, 0.98, 1.5], [0.18, 1.36, 2.14, 4.86, 6.14, 7.82]],
  'ihp-sg13g2' => ['sg13_lv_nmos', 'sg13_lv_pmos', 0.13, '8/0', '8/25', '8/2',
                   [0.15, 0.4, 0.66, 1.0], [0.15, 1.3, 2.03, 4.63, 5.87, 7.52]]
}.fetch($pdk)
# SkyWater's models count in micrometres. The IHP deck for KLayout wants transistors with an M.
unit, fingers = $pdk == 'sky130A' ? ['', 'nf'] : ['u', $pdk =~ /ihp/ ? 'ng' : 'nf']
netlist = lambda do |letter|
  <<~SPICE
    .subckt inverter A Y VDD VSS
    #{letter}M1 Y A VSS VSS #{nmos} L=#{l}#{unit} W=1#{unit} #{fingers}=1 m=1
    #{letter}M2 Y A VDD VDD #{pmos} L=#{l}#{unit} W=2#{unit} #{fingers}=1 m=1
    .ends
  SPICE
end
spice = netlist.('X')
File.write("#{$netlist}.netgen.spice", spice)
File.write("#{$netlist}.klayout.spice", netlist.($pdk =~ /ihp/ ? 'M' : 'X'))
source, gate, drain, out = xs
tie_n, n, pad_n, pad_p, p, tie_p = ys
steps = [
  { id: 'layout.cell.rename', params: { to: 'inverter' } },
  { id: 'layout.devices.place', params: { netlist: spice } }
]
wire = ->(*points) { steps << { id: 'layout.wire.add', params: { legs: [{ layer: metal, points: points }] } } }
wire.([source, n], [source, tie_n], [gate, tie_n])
wire.([source, p], [source, tie_p], [gate, tie_p])
wire.([gate, pad_n], [gate, pad_p])
wire.([drain, n], [out, n], [out, p], [drain, p])
{ 'VSS' => [source, n], 'VDD' => [source, p], 'A' => [gate, 3.4], 'Y' => [out, 3.4] }.each do |name, (x, y)|
  steps << { id: 'layout.shape.add', params: { layer: label, text: { at: [x, y], text: name } } }
  next unless pin
  steps << { id: 'layout.shape.add',
             params: { layer: pin, rect: [x - 0.075, y - 0.075, x + 0.075, y + 0.075].map { |v| v.round(3) } } }
end
puts JSON.generate(steps)
