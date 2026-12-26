# SPDX-License-Identifier: GPL-3.0-or-later
# Commands for LunarLayout that place transistors of every kind a PDK has, in several sizes: the least,
# wide, long, and many gates. Used by pdk-rules.sh.
#   klayout -b -r devices.rb -rd pdk=sky130A
require 'json'

# Model, least width and least length in micrometres.
models = {
  'sky130A' => [['sky130_fd_pr__nfet_01v8', 0.42, 0.15], ['sky130_fd_pr__nfet_01v8_lvt', 0.42, 0.15],
                ['sky130_fd_pr__pfet_01v8', 0.42, 0.15], ['sky130_fd_pr__pfet_01v8_lvt', 0.42, 0.35],
                ['sky130_fd_pr__pfet_01v8_hvt', 0.42, 0.15],
                ['sky130_fd_pr__nfet_g5v0d10v5', 0.42, 0.5], ['sky130_fd_pr__pfet_g5v0d10v5', 0.42, 0.5]],
  'gf180mcuD' => [['nfet_03v3', 0.22, 0.28], ['pfet_03v3', 0.22, 0.28],
                  # A layout is either for 5 V or for 6 V.
                  ['nfet_06v0', 0.3, 0.7], ['pfet_06v0', 0.3, 0.55]],
  'gf180mcuD-5v' => [['nfet_05v0', 0.3, 0.6], ['pfet_05v0', 0.3, 0.5]],
  'ihp-sg13g2' => [['sg13_lv_nmos', 0.15, 0.13], ['sg13_lv_pmos', 0.15, 0.13],
                   ['sg13_hv_nmos', 0.3, 0.45], ['sg13_hv_pmos', 0.3, 0.4]]
}.fetch($pdk)

lines = []
models.each do |model, w, l|
  body = model =~ /pfet|pmos/ ? 'VDD' : 'VSS'
  sizes = [[w, l, 1, 1], [1, l, 1, 1], [5, l, 1, 1], [2 * w, l, 2, 1], [8, l, 4, 2], [3, 2, 1, 1], [w, 1, 3, 1]]
  sizes.each do |width, length, fingers, copies|
    width = w * fingers if width / fingers.to_f < w
    lines << "XM#{lines.size + 1} d#{lines.size} g#{lines.size} s#{lines.size} #{body} #{model} " \
             "W=#{width} L=#{length} nf=#{fingers} m=#{copies}"
  end
  # Another well.
  lines << "XM#{lines.size + 1} d g s other #{model} W=1 L=#{l}" if body == 'VDD'
end
netlist = ".subckt top VDD VSS\n#{lines.join("\n")}\n.ends\n"
puts JSON.generate([{ id: 'layout.devices.place', params: { netlist: netlist } }])
