# FerroLayout status

## Active focus
The layout editor for the 29 December 2026 release: [editor-plan.md](./editor-plan.md),
[ADR 0001](./adr/0001-layout-editor.md).

## Last completed slice: 1, the safe core (2026-12-22, not committed yet)
- **Saving loses nothing.** `write_gds` puts back what the model has no field for: properties, label
  looks, nodes, dates, library records, Latin-1 text, KLayout's data about generated cells. An edited
  cell loses only that last part, because KLayout would build the cell again from it.
  `scripts/roundtrip.sh` opens, saves and compares in KLayout: 1,647 files are the same (the 430 of
  the three PDKs and 1,217 from FerroSchem's `reference/real_circuits`), 776 of them with generated
  cells. That run found that KLayout knows its own cell only in the first place of a file.
- **Items have ids**, cells are shared (`Arc<Cell>`), and `Hierarchy::update` measures again only
  what an edit touched.
- **`crates/ferrolayout-engine`:** `Editor` with 23 commands (`layout.commands` lists them): cells,
  shapes, placements, selection, move, copy, turn, delete, change layer, batches, undo and redo.
- **`ferrolayout exec [file.gds] --commands edits.json -o out.gds`** edits without a window. Files are
  replaced safely, as FerroSchem does it.
- `cargo xtask ui-components` looked in a folder of FerroWave's and so checked nothing; it now checks
  the widget, and fails when it finds no files.
- FerroSchem builds on these crates without a change, and its layout tests pass (tried in a copy). It
  stays on `v0.1.1`.

Known limits: `.mag` layouts cannot be saved yet, because their layers have no GDSII numbers (the
error says so); a turned label keeps its own direction; stretching comes with slice 2.

## Next: slice 2, editing on the canvas
1. `LayoutView` takes a revision from the host: `Identity` in `view.rs` tells layouts apart by address
   and cell count, so after an edit it would either miss the change or start the view over.
2. Tools on the canvas that call `Editor::execute`: select, move, stretch, box, polygon, path, label,
   place cell; previews; touch as well as mouse.
3. `apps/ferrolayout`: hold an `Editor` instead of a `LoadedLayout`; New, Save, Save As, Undo, Redo,
   and a question before unsaved work is closed.
4. FerroSchem: the engine's `layout.*` passes edits to the same `Editor`; unsaved layouts in tabs,
   recovery and review-before-apply.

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
