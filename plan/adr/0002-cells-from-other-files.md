# ADR 0002: Cells from PDK libraries and other files

Status: Accepted (2026-12-23). Extends [ADR 0001](./0001-layout-editor.md).

## Context
The Cell tool placed only what the open file already held. A PDK's standard cells, pads and memories, and
the user's own earlier blocks, had to be brought in with another program.

## Decision
1. **One command.** `layout.instance.add` has a new parameter `from`: a library of the layout's PDK
   (`sky130_fd_sc_hd`, or `sky130_fd_io/sky130_ef_io` where a library has several files) or the path of a GDSII
   file. The copy and the placement are one undo step. `layout.library.find` lists cells and changes nothing.
2. **Only what is used is copied:** the cell and the cells below it, with all that the GDSII writer keeps
   (properties, label looks, paths, arrays, unknown records).
3. **Same name, same contents: the cell that is there is used again.** The order of shapes and the corner an
   outline starts at do not count. **Same name, other contents: both are kept.** The new one is called
   `name_2`, `name_3` and so on, the answer lists it in `renamed`, and the window says it. Nothing that is there
   is ever replaced, and a sub-cell is never exchanged for another one of its name. The same cell placed again finds its
   renamed copy.
4. **Units are converted exactly or not at all.** When a coordinate does not fall on the layout's database unit, the
   command is refused and nothing is changed.
5. **A cell for another PDK is refused** unless `other_pdk` is given (`Use anyway` in the window). The PDK is
   told from the layers of the whole file, so a file with few layers can pass unnoticed.
6. **Incomplete cells are refused.** Some PDK files use cells that are only in the file beside them; these are taken
   from the same library folder. A cell missing there too, or one that holds itself, is an error that names it.
7. **The engine asks, the host reads.** `CellFiles` (in `ferrolayout`) is what the engine needs.
   `CellLibraries` (in `ferrolayout-verify`) answers it from the PDK folder, `<pdk>/libs.ref/<library>/gds/`,
   with the readers and size limits used for opening a file, and remembers what it read. The host can also hand
   it files, lists and cells, which is how the browser works.
8. **The window does not wait.** The widget returns what it needs as `CellAsk`; the app reads in a thread and
   answers with `answer_cells`. By the click, the cell is already there.

## Consequences
- New public API in all crates, so the version is `v0.3.0`.
- Libraries that a PDK has only as Magic files (`sky130_ml_xx_hd`) are not listed.
- A copy stays as it was when its library changes later. There is no link back to the file.
- `Place missing devices` placed only cells that the layout has, until [ADR 0003](./0003-devices-and-schematic.md).

## Checked
`scripts/library-cells.sh` inserts every cell of every library of sky130A, gf180mcuD and ihp-sg13g2 and compares it with
its source in KLayout: 76 files, all the same. `scripts/pdk-rules.sh` runs the PDK's DRC on rows of placed
cells.
