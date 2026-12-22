# SPDX-License-Identifier: GPL-3.0-or-later
# Put cells of a library side by side, whole and with random damage: sides moved, shapes shifted, corners
# cut, shapes left out. Used by live-drc.sh.
#   klayout -b -r live-drc-cells.rb -rd input=cells.gds -rd output=out.gds -rd layers="68/20 68/44" \
#     -rd count=100 -rd seed=1 -rd damages=5 -rd widest=60
srand(($seed || 1).to_i)
from = RBA::Layout.new
from.read($input)
out = RBA::Layout.new
out.dbu = from.dbu
top = out.create_cell('top')
layers = $layers.split.map { |l| l.split('/').map(&:to_i) }
grid = (0.005 / from.dbu).round
cells = from.top_cells.reject { |c| c.bbox.empty? || c.bbox.width * from.dbu > ($widest || 60).to_f }
cells = cells.sort_by(&:name).shuffle(random: Random.new(($seed || 1).to_i)).first($count.to_i)
gap = (6 / from.dbu).round
nudge = -> { (rand(1..20) * grid) * [-1, 1].sample }

damage = lambda do |shapes|
  shape = shapes.sort_by { |s| s.bbox.to_s }.sample
  polygon = shape.polygon
  next if polygon.nil?

  b = polygon.bbox
  case rand(10)
  when 0 then shape.delete
  when 1..4 then shape.polygon = polygon.moved(*[nudge.call, 0].shuffle)
  when 5..8
    next unless polygon.is_box?

    sides = [b.left, b.bottom, b.right, b.top]
    sides[rand(4)] += nudge.call
    shape.box = RBA::Box.new(*sides) if sides[0] < sides[2] && sides[1] < sides[3]
  else
    cut = [b.width, b.height].min / grid / 2 * grid
    next unless polygon.is_box? && cut.positive?

    corner = RBA::Polygon.new([RBA::Point.new(b.right - cut, b.top), RBA::Point.new(b.right, b.top),
                               RBA::Point.new(b.right, b.top - cut)])
    shape.polygon = (RBA::Region.new(polygon) - RBA::Region.new(corner)).merged[0]
  end
end

y = 0
cells.each do |cell|
  x = 0
  4.times do |copy|
    one = out.create_cell("#{cell.name}_#{copy}")
    from.layer_indexes.each do |index|
      info = from.get_info(index)
      target = out.layer(info.layer, info.datatype)
      RBA::Region.new(cell.begin_shapes_rec(index)).merged.each { |p| one.shapes(target).insert(p) }
    end
    if copy.positive?
      ($damages || 5).to_i.times do
        layer = out.layer(*layers.sample)
        found = one.shapes(layer).each.to_a
        damage.call(found) unless found.empty?
      end
    end
    top.insert(RBA::CellInstArray.new(one.cell_index, RBA::Trans.new(x - cell.bbox.left, y - cell.bbox.bottom)))
    x += cell.bbox.width + gap
  end
  y += cell.bbox.height + gap
end
top.flatten(true)
out.write($output)
