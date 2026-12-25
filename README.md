# FerroLayout

A fast, pure-Rust IC layout viewer and editor. It reads GDSII (`.gds`, `.gds.gz`), LEF and DEF
(`.lef`, `.def`), Magic (`.mag`), KLayout layer properties (`.lyp`), and KLayout marker databases (`.lyrdb`), and writes GDSII
without losing anything it read.

Part of the FerroMicro suite alongside FerroSchem and FerroSignal.

## Workspace layout
- `crates/ferrolayout` — core layout model, bounded readers, GDSII writer, cell hierarchy, display list,
  spatial index / hit-testing / snapping, live DRC, the circuit drawn in a cell and its match with a
  netlist, and headless SVG/PNG export (`wasm32`-clean).
- `crates/ferrolayout-engine` — editing: one command registry with selection, undo and batches, for
  the canvas, scripts and agents alike (`wasm32`-clean).
- `crates/ferrolayout-verify` — DRC, LVS and extraction through Magic, KLayout and Netgen with the PDKs' own
  rules (all but the runner is `wasm32`-clean).
- `crates/ferrolayout-egui` — reusable `egui` layout canvas widget with drawing tools, KLayout stipple fills,
  adaptive micrometre grid, scale bar, box-zoom, interactive distance rulers, shape inspector,
  searchable layer panel, and cell hierarchy browser (`wasm32`-clean).
- `apps/ferrolayout` — standalone desktop editor and headless CLI (`inspect` / `render` / `exec` / `drc` / `lvs` / `pex`).
- `xtask` — workspace maintenance checks (`layers`, `brand-check`, `ui-components`, `headers`).

## Quick start
```bash
# Launch the desktop app
cargo run --release --bin ferrolayout -- path/to/chip.gds

# Headless inspection (JSON summary)
cargo run --release --bin ferrolayout -- inspect path/to/chip.gds

# Headless render to SVG or PNG
cargo run --release --bin ferrolayout -- render path/to/chip.gds -o chip.svg

# Headless editing: a JSON list of commands, done as a whole or not at all
echo '[{"id":"layout.cell.add","params":{"name":"top"}},
  {"id":"layout.shape.add","params":{"layer":"68/20","rect":[0,0,1,0.5]}}]' > edits.json
cargo run --release --bin ferrolayout -- exec --commands edits.json -o new.gds

# An inverter with the wires and vias of sky130A
cargo run --release --bin ferrolayout -- exec --pdk sky130A \
  --commands examples/inverter-sky130A.json -o inverter.gds

# An inverter from its netlist: its transistors drawn with their sizes and placed, then wired
klayout -b -r scripts/inverter.rb -rd pdk=sky130A -rd netlist=inverter > place.json
cargo run --release --bin ferrolayout -- exec --pdk sky130A --commands place.json -o placed.gds

# The main width, spacing, area and enclosure rules, as the app checks them while one draws
echo '[{"id":"layout.check"}]' > check.json
cargo run --release --bin ferrolayout -- exec inverter.gds --commands check.json

# Checks with the PDK's own rules; Magic, KLayout and Netgen must be installed, and $PDK_ROOT set
cargo run --release --bin ferrolayout -- drc inverter.gds
cargo run --release --bin ferrolayout -- lvs inverter.gds inverter.spice
cargo run --release --bin ferrolayout -- pex inverter.gds -o extracted.spice
```

How to draw, wire and check a layout: [`docs/guide.md`](docs/guide.md). Plans: [`plan/editor-plan.md`](plan/editor-plan.md).

## Where it is going
FerroLayout started as a fast read-only viewer and is now a layout editor for open silicon. Goals:
- Streaming load of large GDSII and OASIS files.
- GPU-accelerated navigation on desktop and in the browser.
- Layout and schematic as one with [FerroSchem](https://github.com/ferromicro/ferroschem): a net or device
  picked in one is shown in the other (done), and wires that follow the schematic (to come).
- One command engine for people, scripts and agents, as in FerroSchem.

Inspired by the open-source pioneers of physical design: Magic (interactive, continuous DRC and
direct layout editing) and KLayout (fast, precise stream handling).

## License
GPL-3.0-or-later. See `LICENSE`, `NOTICE`, and `TRADEMARK.md`.
