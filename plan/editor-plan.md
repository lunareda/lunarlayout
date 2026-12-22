# Plan: layout editor for the 29 December 2026 release

Decision: [ADR 0001](./adr/0001-layout-editor.md). Progress is kept in [STATUS.md](./STATUS.md).
Each slice ends with all checks green and, where it has a UI, a pass on screen in the desktop app.

## Slices, in order

Agents do the work, so slices are sized in agent hours: writing, building, testing and checking on
screen. They follow each other without waiting for a date; the next one starts when the one before
passes its checks. The hours are estimates, corrected in [STATUS.md](./STATUS.md) as slices finish.

| # | Slice | Done when | Agent hours |
|---|---|---|---|
| 1 | **Safe core.** Lossless GDSII reading and writing; item ids; `ferrolayout-engine` with commands, selection, undo and batches; `ferrolayout exec` | Real cell libraries of three PDKs compare equal in KLayout after open and save | Done |
| 2 | **Editing on the canvas.** Select, move, stretch, copy, delete; draw boxes, polygons, paths, labels; place cells; edit in place; save, unsaved-work prompt. The same widget in the FerroLayout app and in FerroSchem | A cell is drawn from nothing, saved and opened in KLayout | Done |
| 3 | **Layout tools.** Boolean operations, paint and erase, sizing, align, vias from the technology, path routing by layer, new layout from a PDK | An inverter drawn with these passes the PDK's DRC | Done |
| 4 | **Checks.** `ferrolayout-verify` moved over; DRC, LVS and extraction in both apps; results on the canvas | The same reports in both apps | Done |
| 5 | **Live DRC** for width, spacing, enclosure and area on sky130A, gf180mcu and ihp-sg13g2 | No finding that the PDK's deck does not share on the test cells; known gaps listed | Done |
| 6 | **Schematic and layout together.** Cross-probing by net and device; place the devices of a schematic | Pick a net on one side, see it on the other | 1-2 |
| 7 | **Release pass.** Desktop on three systems, web, phone; docs; tag `v0.2.0`; switch FerroSchem | Gates below | 2-3 |

The open slices are about 3 to 5 agent hours. What takes days is the people's part, so it starts early:

- **The owner tries each slice** when it is ready, from slice 2 on. Using the editor for real layout
  work finds what tests do not, and its findings go before the next slice.
- **Approvals:** commits, pushes, the `v0.2.0` tag and the switch in FerroSchem.
- **Machines agents do not have here:** Windows, Linux and a phone.

## Gates for the release
1. No known way to lose or corrupt a file. This one has no exceptions.
2. A layout drawn in FerroLayout passes DRC and LVS with the PDK's own decks.
3. FerroSchem's full checks pass on `v0.2.0`.
4. Editing was tried on screen in both desktop apps and in the browser.

If gate 1 or 3 fails on 28 December, FerroSchem ships with `v0.1.1` and the editor follows.

## If time runs short
Drop from the end: slice 6, then slice 5, then the less used tools of slice 3. Slices 1, 2 and 4 are
the release. Quality of an earlier slice is never traded for a later one.

## After the release
Parameterised cells, OASIS, schematic-driven routing, GPU drawing, 2.5D and 3D views
([visual-plan.md](./visual-plan.md)).
