# SPDX-License-Identifier: GPL-3.0-or-later
# Print the rules a KLayout report found broken, without the ones about the density of a whole chip.
# Used by pdk-rules.sh.
#   klayout -b -r drc-errors.rb -rd report=drc.lyrdb
db = RBA::ReportDatabase.new
db.load($report)
density = /dens|coverage|^(DCF|PL\.8|M\dF?\.4|MT\.3)/i
db.each_category do |c|
  next if c.num_items.zero? || "#{c.name} #{c.description}" =~ density
  puts "DRC-ERROR #{c.name}: #{c.num_items}"
end
puts 'DRC-DONE'
