# SPDX-License-Identifier: GPL-3.0-or-later
# Write the nets of a netlist at the ends of the resistors and capacitors in a layout, so that LVS sees
# them without wires. Used by pdk-rules.sh.
#   klayout -b -r label-devices.rb -rd gds=in.gds -rd pdk=sky130A -rd netlist=nets.spice
first, text = { 'sky130A' => [[67, 20], [67, 5]], 'gf180mcuD' => [[34, 0], [34, 10]], 'ihp-sg13g2' => [[8, 0], [8, 25]] }[$pdk]
# Plate, metal below and above it, and the labels of those.
plates = {
  'sky130A' => [[[89, 44], [70, 20], [71, 20], [70, 5], [71, 5]], [[97, 44], [71, 20], [72, 20], [71, 5], [72, 5]]],
  'gf180mcuD' => [[[75, 0], [46, 0], [81, 0], [46, 10], [81, 10]]],
  'ihp-sg13g2' => [[[36, 0], [67, 0], [126, 0], [67, 25], [126, 25]]]
}[$pdk]
nets = File.read($netlist).lines.map(&:split).select { |w| w[0] =~ /^X/i }.to_h { |w| [w[0], w[1..]] }
layout = RBA::Layout.new
layout.read($gds)
top = layout.cell('top')
region = ->(cell, layer) { RBA::Region.new(cell.begin_shapes_rec(layout.layer(*layer))).merged }
# A label alone makes no pin in two of the PDKs; those have a layer for that.
pin = { 'sky130A' => 16, 'ihp-sg13g2' => 2 }[$pdk]
label = lambda do |inst, layer, at, net|
  top.shapes(layout.layer(*layer)).insert(RBA::Text.new(net, RBA::Trans.new(at)).transformed(inst.trans))
  box = RBA::Box.new(at.x - 40, at.y - 40, at.x + 40, at.y + 40).transformed(inst.trans)
  top.shapes(layout.layer(layer[0], pin)).insert(box) if pin
end
top.each_inst do |inst|
  names = nets[inst.property(61)] or next
  plate = plates.find { |p, *| !region.(inst.cell, p).is_empty? }
  if plate
    _, below, above, below_text, above_text = plate
    label.(inst, above_text, region.(inst.cell, above).bbox.center, names[0])
    label.(inst, below_text, region.(inst.cell, below).bbox.p1 + RBA::Vector.new(50, 50), names[1])
  elsif region.(inst.cell, first).count == 2
    ends = region.(inst.cell, first).each.map { |p| p.bbox.center }.sort_by(&:y)
    ends.zip(names).each { |at, net| label.(inst, text, at, net) }
  end
end
layout.write($gds)
