# FerroLayout status

## Where it stands (2026-12-20)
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

## Next
- 2.5D and 3D views (FerroSchem's visual plan items G1 and G2), after the first release.
- Stippled SVG/PNG export; `.lyp` `transparent`, `width` and `marked`.
