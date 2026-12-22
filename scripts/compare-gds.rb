# SPDX-License-Identifier: GPL-3.0-or-later
# Compare two GDSII files with KLayout: units, layers, cells, shapes with their properties, label
# looks, placements and arrays. Used by scripts/roundtrip.sh.
# `list` names a file with one pair on each line, before and after, with a tab between them:
#   klayout -b -r scripts/compare-gds.rb -rd list=pairs.txt
def compare(before, after)
  a = RBA::Layout.new
  a.read(before)
  b = RBA::Layout.new
  b.read(after)
  diff = RBA::LayoutDiff.new
  said = 0
  # Kept for after the line that names the file.
  notes = []
  say = lambda do |what|
    notes << "  #{what}" if said < 10
    said += 1
  end
  diff.on_dbu_differs { |x, y| say.call("unit #{x} -> #{y}") }
  diff.on_layer_in_a_only { |l| say.call("layer #{l} is gone") }
  diff.on_layer_in_b_only { |l| say.call("layer #{l} is new") }
  diff.on_cell_in_a_only { |c| say.call("cell #{c.name} is gone") }
  diff.on_cell_in_b_only { |c| say.call("cell #{c.name} is new") }
  diff.on_begin_cell { |x, _| @cell = x.name }
  diff.on_polygon_in_a_only { |p, _| say.call("#{@cell}: polygon #{p} is gone") }
  diff.on_polygon_in_b_only { |p, _| say.call("#{@cell}: polygon #{p} is new") }
  diff.on_box_in_a_only { |p, _| say.call("#{@cell}: box #{p} is gone") }
  diff.on_box_in_b_only { |p, _| say.call("#{@cell}: box #{p} is new") }
  diff.on_instance_in_a_only { |i, _| say.call("#{@cell}: placement #{i} is gone") }
  diff.on_instance_in_b_only { |i, _| say.call("#{@cell}: placement #{i} is new") }
  diff.on_path_in_a_only { |p, _| say.call("#{@cell}: path #{p} is gone") }
  diff.on_path_in_b_only { |p, _| say.call("#{@cell}: path #{p} is new") }
  diff.on_text_in_a_only { |t, _| say.call("#{@cell}: label #{t} is gone") }
  diff.on_text_in_b_only { |t, _| say.call("#{@cell}: label #{t} is new") }
  same = diff.compare(a, b, RBA::LayoutDiff::Verbose)
  # Which cells KLayout still knows as generated or from a library, and from what.
  made = lambda { |l| l.each_cell.map { |c| [c.name, c.is_proxy?, c.display_title] }.sort_by(&:first) }
  (made.call(a) - made.call(b)).each do |name, _, title|
    same = false
    say.call("#{name}: is no longer #{title}")
  end
  puts "#{same ? 'same' : 'DIFFERENT'} #{before} (#{a.cells} cells, #{a.each_cell.count(&:is_proxy?)} generated)"
  puts notes
  same
end

pairs = File.readlines($list, chomp: true).map { |l| l.split("\t") }
# `map` first, so that one difference does not end the comparison.
exit(pairs.map { |x, y| compare(x, y) }.all? ? 0 : 1)
