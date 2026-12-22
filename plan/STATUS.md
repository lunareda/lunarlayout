# FerroLayout status

## Active focus
The layout editor for the 29 December 2026 release: [editor-plan.md](./editor-plan.md),
[ADR 0001](./adr/0001-layout-editor.md).

## Last completed slice: 2, editing on the canvas (2026-12-22)
- **Drawing tools in the widget** (`crates/ferrolayout-egui/src/view/edit/`): select, move, stretch,
  copy, turn, delete, boxes, polygons, paths, labels, placed cells, with snapping, previews, keys and
  touch. `LayoutView::editing` has them; `LayoutView::viewing` shows the same editor without, and going
  from one to the other keeps the view. The widget changes nothing itself: its response holds the
  commands for the host to run.
- **FerroLayout is an editor:** New, Save, Save As, Undo, Redo, a question before unsaved work is
  dropped, and recovery after a stop.
- **FerroSchem hosts the same editor** in its layout tabs (its ADR 0039), on its branch `layout-editor`,
  with DRC, LVS and extraction on unsaved layouts.
- Drawn on screen in the app, saved, and read back exactly by KLayout.

Known limits: a double-click opens the cell itself, not in place among its surroundings; no paste from
one cell into another; a turned label keeps its own direction; `.mag` layouts are only viewed, because
their layers have no GDSII numbers; quitting from the macOS menu does not ask, the work is offered at
the next start.

## Slice 1, the safe core (2026-12-22)
- **Saving loses nothing.** `write_gds` puts back what the model has no field for: properties, label
  looks, nodes, dates, library records, Latin-1 text, KLayout's data about generated cells. An edited
  cell loses only that last part, because KLayout would build the cell again from it.
  `scripts/roundtrip.sh` opens, saves and compares in KLayout: 1,647 files are the same (the 430 of
  the three PDKs and 1,217 from FerroSchem's `reference/real_circuits`), 776 of them with generated
  cells. That run found that KLayout knows its own cell only in the first place of a file.
- **Items have ids**, cells are shared (`Arc<Cell>`), and `Hierarchy::update` measures again only
  what an edit touched.
- **`crates/ferrolayout-engine`:** `Editor` with its commands (`layout.commands` lists them): cells,
  shapes, placements, selection, move, copy, turn, delete, change layer, batches, undo and redo.
- **`ferrolayout exec [file.gds] --commands edits.json -o out.gds`** edits without a window. Files are
  replaced safely, as FerroSchem does it.
- `cargo xtask ui-components` looked in a folder of FerroWave's and so checked nothing; it now checks
  the widget, and fails when it finds no files.
- FerroSchem builds on these crates without a change, and its layout tests pass (tried in a copy). It
  stays on `v0.1.1`.

## Next: slice 3, layout tools
Boolean operations, paint and erase, sizing, align, vias from the technology, path routing by layer,
new layout from a PDK. See [editor-plan.md](./editor-plan.md).
Also from slice 2: an opened file snaps to its own unit (1 nm), while the PDKs want 5 nm; take the
grid from the technology.

## The viewer (2026-12-20)
- Imported from FerroSchem (`ferro-eda/ferroschem`, branch `feat/ferrolayout-viewer`, commit
  `c14473e`), where it was built as `crates/layout-view` and `crates/layout-view-egui`. Design:
  FerroSchem's ADR 0034 and `plan/ferrolayout-plan.md`, `plan/ferrolayout-visual-plan.md`.
- `ferrolayout`: GDSII (also gzipped), Magic, `.lyp` and `.lyrdb` readers with size limits; cell
  hierarchy; bounded display list (biggest cells first, outlines for what a limit leaves out);
  spatial index; SVG/PNG export; technology profiles for sky130A, gf180mcu and ihp-sg13g2 (roles,
  doping, heights, PDK layer names) with a name-based fallback; net trace, gates and
  cross-section.
- `ferrolayout-egui`: the canvas widget (display modes Clean, Routing, Devices and PDK; focus and
  solo; rulers; Net, Gates and Section tools; DRC markers; layer list and cell tree) and the
  shared toolbar `view_tools`.
- `apps/ferrolayout`: the desktop viewer (FerroLayout mark as window icon and in the toolbar) and
  the `inspect` and `render` commands.
- Tag `v0.1.0`: the first one FerroSchem depends on.
- Tag `v0.1.1` (2026-12-22): a view that shows the whole cell fits it again when its space changes,
  as when a panel docks beside it; a view the user moved or zoomed stays as it is.

## Later
- 2.5D and 3D views (FerroSchem's visual plan items G1 and G2), after the first release.
- Stippled SVG/PNG export; `.lyp` `transparent`, `width` and `marked`.
