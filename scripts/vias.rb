# SPDX-License-Identifier: GPL-3.0-or-later
# Print edits that draw every via of a PDK: with a wire on both sides, and as an array; and a wire from
# the lowest metal straight to the top one. Used by pdk-rules.sh.
#   klayout -b -r vias.rb -rd metals="8/0 10/0" -rd low="5/0"
require 'json'
metals = $metals.split
pairs = metals.each_cons(2).to_a + $low.split.map { |l| [l, metals[0]] }
y = 0
steps = pairs.flat_map do |a, b|
  y += 40
  wire = ->(legs) { { id: 'layout.wire.add', params: { legs: legs } } }
  [
    wire.([{ layer: a, points: [[-20, y], [0, y]] }, { layer: b, points: [[0, y], [0, y + 20]] }]),
    { id: 'layout.via.add', params: { lower: a, upper: b, at: [40, y], cols: 6, rows: 5 } },
    { id: 'layout.via.add', params: { lower: a, upper: b, at: [80, y], cols: 5, rows: 3, lower_along: 'y' } },
  ]
end
y += 40
steps << { id: 'layout.wire.add', params: { legs: [
  { layer: metals[0], points: [[-20, y], [0, y]] }, { layer: metals[-1], points: [[0, y], [20, y]] }
] } }
puts JSON.generate(steps)
