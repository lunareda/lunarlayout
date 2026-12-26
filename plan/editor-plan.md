# Plan: layout editor for the 29 December 2026 release

Decision: [ADR 0001](./adr/0001-layout-editor.md). Progress is kept in [STATUS.md](./STATUS.md).
Each slice ends with all checks green and, where it has a UI, a pass on screen in the desktop app.

## Slices, in order

Agents do the work, so slices are sized in agent hours: writing, building, testing and checking on
screen. They follow each other without waiting for a date; the next one starts when the one before
passes its checks. The hours are estimates, corrected in [STATUS.md](./STATUS.md) as slices finish.

| # | Slice | Done when | Agent hours |
|---|---|---|---|
| 1 | **Safe core.** Lossless GDSII reading and writing; item ids; `lunarlayout-engine` with commands, selection, undo and batches; `lunarlayout exec` | Real cell libraries of three PDKs compare equal in KLayout after open and save | Done |
| 2 | **Editing on the canvas.** Select, move, stretch, copy, delete; draw boxes, polygons, paths, labels; place cells; edit in place; save, unsaved-work prompt. The same widget in the LunarLayout app and in LunarSchem | A cell is drawn from nothing, saved and opened in KLayout | Done |
| 3 | **Layout tools.** Boolean operations, paint and erase, sizing, align, vias from the technology, path routing by layer, new layout from a PDK | An inverter drawn with these passes the PDK's DRC | Done |
| 4 | **Checks.** `lunarlayout-verify` moved over; DRC, LVS and extraction in both apps; results on the canvas | The same reports in both apps | Done |
| 5 | **Live DRC** for width, spacing, enclosure and area on sky130A, gf180mcu and ihp-sg13g2 | No finding that the PDK's deck does not share on the test cells; known gaps listed | Done |
| 6 | **Schematic and layout together.** Cross-probing by net and device; place the devices of a schematic | Pick a net on one side, see it on the other | Done |
| 7 | **Release pass.** Desktop on three systems, web, phone; docs; tag `v0.2.0`; switch LunarSchem | Gates below | Done, except the machines below |

What is left is the people's part:

- **The owner tries each slice** when it is ready, from slice 2 on. Using the editor for real layout
  work finds what tests do not, and its findings go before the next slice.
- **Approvals:** commits, pushes, the `v0.2.0` tag and the switch in LunarSchem.
- **Machines agents do not have here:** Windows, Linux and a phone.

## Gates for the release
1. No known way to lose or corrupt a file. This one has no exceptions.
2. A layout drawn in LunarLayout passes DRC and LVS with the PDK's own decks.
3. LunarSchem's full checks pass on `v0.2.0`.
4. Editing was tried on screen in both desktop apps and in the browser.

If gate 1 or 3 fails on 28 December, LunarSchem ships with `v0.1.1` and the editor follows.

## If time runs short
Drop from the end: slice 6, then slice 5, then the less used tools of slice 3. Slices 1, 2 and 4 are
the release. Quality of an earlier slice is never traded for a later one.

## Second part, added on 23 December
The aim: nobody needs another program to draw a layout. The final DRC, LVS and extraction stay with Magic,
KLayout and Netgen, whose rule files fabs and the community trust.

| # | Feature | State |
|---|---|---|
| 1 | LunarSchem asks before it replaces a schematic file that another program changed | Done |
| 2 | Copy and paste between cells and files, group and ungroup | Done |
| 3 | `Place missing devices` also takes cells from the PDK's libraries | Done |
| 4 | Lines that show what is still to be wired | Done |
| 5 | Guard rings | Done |
| 6 | Edit a cell in place | Done |
| 7 | Resistors and capacitors drawn by size, bipolar transistors from the libraries | Done |
| 8 | LVS differences shown on the drawing | Done |
| 9 | Changed devices found and updated from the schematic | Done |
| 10 | Scripts and assistants edit layouts in LunarSchem, with review | Done |

After these, if there is time: shorts marked while drawing, and "Make a subcircuit from the selection" with its
reverse in the schematic. New features stop on 27 December; 28 December is for the full tests and the tag.

## After the release
- **January:** Live LVS, that is differences from the schematic marked while drawing.
- **February:** help with wiring, matched patterns, the cost of a wire (resistance and capacitance) while it is
  drawn, comparing two layouts by eye, and more for scripts and assistants.
- **Then:** OASIS, fill and density, antenna help, faster drawing of big layouts, 2.5D and 3D views
  ([visual-plan.md](./visual-plan.md)).
