# SPDX-License-Identifier: GPL-3.0-or-later
# Compare the cells of a layout with those of the libraries they were copied from: every shape, label,
# property, placement and array. Used by scripts/library-cells.sh.
#   klayout -b -r scripts/library-cells.rb -rd from=lib.gds -rd to=placed.gds
def lines(layout, cell)
  props = ->(o) { o.prop_id.zero? ? '' : layout.properties(o.prop_id).sort_by(&:to_s).to_s }
  shapes = layout.layer_indexes.flat_map do |li|
    info = layout.get_info(li)
    cell.shapes(li).each.map { |s| "#{info.layer}/#{info.datatype} #{s} #{props.call(s)}" }
  end
  placed = cell.each_inst.map do |i|
    # An array of one is a placement.
    array = i.na * i.nb > 1 ? "#{i.a} #{i.b} #{i.na} #{i.nb}" : ''
    "#{i.cell.name} #{i.cplx_trans} #{array} #{props.call(i)}"
  end
  (shapes + placed).sort
end

read = ->(file) { RBA::Layout.new.tap { |l| l.read(file) } }
source = read.call($from)
copy = read.call($to)
wrong = source.dbu == copy.dbu ? [] : ["unit #{source.dbu} -> #{copy.dbu}"]
same = ->(from, cell) { lines(from, cell) == lines(copy, copy.cell(cell.name)) }
source.each_cell do |cell|
  # KLayout makes an empty cell for one that is in another file.
  next if cell.is_ghost_cell?
  if copy.cell(cell.name).nil? then wrong << "#{cell.name} is missing"
  elsif !same.call(source, cell) then wrong << "#{cell.name} differs"
  end
end
own = source.each_cell.reject(&:is_ghost_cell?).map(&:name)
extra = copy.each_cell.map(&:name) - own - ['top']
unless extra.empty?
  beside = (Dir["#{File.dirname($from)}/*.gds*"] - [$from]).map(&read)
  extra.each do |name|
    found = beside.any? { |l| l.cell(name) && !l.cell(name).is_ghost_cell? && same.call(l, l.cell(name)) }
    wrong << "#{name} is from nowhere" unless found
  end
end
puts "#{wrong.empty? ? 'same' : 'DIFFERENT'} #{$from} (#{own.size} cells, #{extra.size} from beside it)"
puts wrong.first(10).map { |w| "  #{w}" }
exit(wrong.empty? ? 0 : 1)
