# SPDX-License-Identifier: GPL-3.0-or-later
# Compare what live DRC found with what the PDK's own deck found at the same places. Everything live DRC
# reports must be in the deck's report; what the deck finds more is counted, not wrong. One thing is only
# counted too: IHP's deck says nothing of a via wholly or partly beside its metal. Used by live-drc.sh.
#   klayout -b -r live-drc-compare.rb -rd live=live.json -rd reports="a.lyrdb b.lyrdb"
require 'json'

# The deck splits some rules that live DRC checks as one.
ALIASES = {
  'MR_licon.SP.1' => 'licon.2', '791_m1.4' => 'm1.4', 'm1.5' => 'm1.4', 'via.5a' => 'via.4a',
  'm2.5' => 'm2.4', 'via2.5' => 'via2.4', 'via3.5' => 'via3.4', 'PL.1a_LV' => 'PL.1', 'PL.1a_MV' => 'PL.1',
  'via3.4_a' => 'via3.4',
  # Beside wide metal the deck asks for more, and reports only that.
  'm1.3ab' => 'm1.2', 'm2.3ab' => 'm2.2', 'm3.3cd' => 'm3.2', 'm4.5ab' => 'm4.2',
  'CO.6a' => 'CO.6', 'CO.6b' => 'CO.6', 'Cnt.h' => 'M1.c', 'CntB.h' => 'M1.c', 'CntB.a' => 'Cnt.a',
  'CntB.a1' => 'Cnt.a', 'CntB.b' => 'Cnt.b', 'CntB.b2' => 'Cnt.b', 'CntB.c' => 'Cnt.c', 'CntB.d' => 'Cnt.d',
  'CntB.g' => 'Cnt.g', 'CntB.h1' => 'M1.c'
}.freeze

def rules_for(name)
  known = ALIASES[name]
  return Array(known) if known

  # IHP reports a cut with a slanted side by itself: via1_drw_Angle90.
  slanted = name.match(/^(cont|via|topvia)(\d?)_\w+_Angle90$/i)
  return ["#{{ 'cont' => 'Cnt', 'via' => 'V', 'topvia' => 'TV' }[slanted[1].downcase]}#{slanted[2]}.a"] if slanted

  short = name.sub(/_[a-zA-Z]+$/, '')                      # difftap.1_a, DF.1a_LV
  short = short.sub(/^(V\d\.[34])[a-d]$/, '\1')            # V1.3a to V1.3d
  [short.sub(/^((?:V|M|TV)\d\.[cd])1$/, '\1')]             # V1.c1
end

deck = Hash.new { |h, k| h[k] = [] }
$reports.split.each do |file|
  db = RBA::ReportDatabase.new
  db.load(file)
  db.each_item do |item|
    boxes = item.each_value.map do |v|
      shape = v.is_box? ? v.box : v.is_polygon? ? v.polygon : v.is_edge_pair? ? v.edge_pair : v.is_edge? ? v.edge : nil
      shape&.bbox
    end.compact
    next if boxes.empty?

    box = boxes.reduce(:+)
    rules_for(db.category_by_id(item.category_id).name).each { |rule| deck[rule] << [box, false] }
  end
end

wrong = 0
off_metal = 0
live = JSON.parse(File.read($live))['results'].flat_map { |r| r['findings'] || [] }.group_by { |f| f['rule'] }
puts format('%-12s %8s %8s %8s', 'rule', 'live', 'shared', 'deck saw')
live.keys.sort.each do |rule|
  alone = live[rule].reject do |f|
    near = RBA::DBox.new(*f['box']).enlarged(0.006, 0.006)
    same = deck[rule].select { |box, _| box.touches?(near) }
    same.each { |d| d[1] = true }
    same.any?
  end
  off, alone = alone.partition { |f| f['fault'] == 'enclosure' && f['found'].nil? && rule =~ /^(T?V|M)\d\.[cd]$/ }
  off_metal += off.size
  seen = deck[rule].count { |_, hit| hit }
  puts format('%-12s %8d %8d %5d of %d', rule, live[rule].size, live[rule].size - alone.size - off.size, seen, deck[rule].size)
  alone.first(4).each { |f| puts "  NOT IN THE DECK  #{f['text']}  at #{f['box'].map { |v| v.round(4) }}" }
  wrong += alone.size
end
missed = deck.reject { |rule, _| live.key?(rule) }.sort_by { |_, items| -items.size }
puts "only the deck: #{missed.map { |rule, items| "#{rule} #{items.size}" }.join(', ')}"
puts "LIVE-DRC-DONE #{live.values.sum(&:size)} findings, #{off_metal} vias off their metal, #{wrong} not in the deck"
