# FerroLayout

A fast, pure-Rust IC layout viewer, growing into an editor. It reads GDSII (`.gds`, `.gds.gz`), Magic
(`.mag`), KLayout layer properties (`.lyp`), and KLayout marker databases (`.lyrdb`), and writes GDSII
without losing anything it read.

Part of the FerroEDA suite alongside FerroSchem and FerroWave.

## Workspace layout
- `crates/ferrolayout` — core layout model, bounded readers, GDSII writer, cell hierarchy, display list,
  spatial index / hit-testing / snapping, and headless SVG/PNG export (`wasm32`-clean).
- `crates/ferrolayout-engine` — editing: one command registry with selection, undo and batches, for
  the canvas, scripts and agents alike (`wasm32`-clean).
- `crates/ferrolayout-egui` — reusable `egui` layout canvas widget with KLayout stipple fills,
  adaptive micrometre grid, scale bar, box-zoom, interactive distance rulers, shape inspector,
  searchable layer panel, and cell hierarchy browser (`wasm32`-clean).
- `apps/ferrolayout` — standalone desktop viewer and headless CLI (`inspect` / `render` / `exec`).
- `xtask` — workspace maintenance checks (`layers`, `brand-check`, `ui-components`, `headers`).

## Quick start
```bash
# Launch the desktop viewer
cargo run --release --bin ferrolayout -- path/to/chip.gds

# Headless inspection (JSON summary)
cargo run --release --bin ferrolayout -- inspect path/to/chip.gds

# Headless render to SVG or PNG
cargo run --release --bin ferrolayout -- render path/to/chip.gds -o chip.svg

# Headless editing: a JSON list of commands, done as a whole or not at all
echo '[{"id":"layout.cell.add","params":{"name":"top"}},
  {"id":"layout.shape.add","params":{"layer":"68/20","rect":[0,0,1,0.5]}}]' > edits.json
cargo run --release --bin ferrolayout -- exec --commands edits.json -o new.gds
```

Editing on the canvas is being built: see [`plan/editor-plan.md`](plan/editor-plan.md).

## Where it is going
FerroLayout started as a fast read-only viewer and grows toward a physical layout editor for open
silicon. Goals:
- Interactive design-rule feedback while drawing, on spatial indexing in safe Rust.
- Streaming load of large GDSII and OASIS files.
- GPU-accelerated navigation on desktop and in the browser.
- Cross-probing with [FerroSchem](https://github.com/ferro-eda/ferroschem): pick a net, pin or
  device in the schematic and see its geometry here.
- One command engine for people, scripts and agents, as in FerroSchem.

Inspired by the open-source pioneers of physical design: Magic (interactive, continuous DRC and
direct layout editing) and KLayout (fast, precise stream handling).

## License
GPL-3.0-or-later. See `LICENSE`, `NOTICE`, and `TRADEMARK.md`.
