# Drawing a layout

The same editor is in the FerroLayout app and in FerroSchem's layout tabs, on the desktop and in the
browser. Each tool is a button; the keys are for speed.

## Start
- **FerroLayout:** `New` asks for the PDK. Files are opened from the toolbar, by dropping them on the window, or
  from the command line.
- **FerroSchem:** File > New Layout, or search for it with Ctrl/Cmd+K. A new layout takes the project's PDK. An
  opened one is only shown until you press `Edit`.

The PDKs sky130A, gf180mcuD and ihp-sg13g2 are built in: with one of them, wires, vias, transistors and Live DRC
follow its rules. Layouts for other PDKs can be drawn too, without that help.

## From a schematic
1. Turn on `Schematic`. In the FerroLayout app, choose the SPICE netlist of the schematic; in FerroSchem it
   is the open schematic.
2. `Place missing devices` draws each transistor with its size, wells and ties, and places the cells that the
   layout already has. The answer names what it left out: resistors, capacitors and bipolar transistors are
   drawn by hand.
3. Wire them. A click in the list shows a net or device in the drawing. The `Net` tool does the reverse: click a
   shape and its net or device is picked in the list, and in FerroSchem in the schematic.

What is picked in FerroSchem's schematic is marked in the layout as well. Dock the layout at the side to see
both, or use `Show in Schematic` from its tab.

## Tools
| Key | Tool | What it does |
|---|---|---|
| V | Select | Click or drag a box; to the left, the box also takes what it only touches. Drag to move, with Alt to copy. Drag a corner or an edge to change one shape |
| B | Box | Drag a box on the chosen layer |
| A, E | Paint, Erase | Drag to add to the shapes of a layer, or to cut out of them |
| O | Polygon | Click the corners; Enter or a double click ends it |
| P | Path | Click along the way. U and D change to the layer above or below, with a via |
| C | Via | Click to join two layers with as many cuts as fit |
| T | Label | Click to name a net |
| I | Cell | Place a cell of this layout, of the PDK's libraries or of another file |

| Key | Action |
|---|---|
| Q, H, J | Turn, mirror left and right, mirror top and bottom |
| Arrows | Move the selection by one step of the grid; with Shift by a bigger one |
| Delete | Delete the selection, or the last corner of what is being drawn |
| Ctrl/Cmd+A, D | Select all, copy beside |
| Ctrl/Cmd+Z, Shift+Ctrl/Cmd+Z | Undo, redo |
| F, +, - | Show all, zoom in, zoom out |
| R, N, X | Ruler, Net, Section |
| Esc | Leave what is being drawn, then the tool |

With several shapes selected, the panel beside the drawing aligns, spreads, merges, cuts and grows them.
On a phone, one finger moves the view and two zoom; drag what is selected to move it.

## Cells from the PDK and from other files
Take the Cell tool, open its list and type part of a name, such as `inv_1`. Each cell shows the library it is from. Pick
one and click to place it. `From file...` does the same for any GDSII file, such as an SRAM block or an earlier
design.

- Only the picked cell and the cells it uses are copied. One undo takes them back.
- The same cell is copied once, however often you place it.
- When the layout has a different cell of that name, both are kept: the new one gets a name such as `inv_1_2`, and
  FerroLayout says so.
- A cell drawn for another PDK is placed only after you tick `Use anyway`.
- A file whose dimensions do not fit the grid unit of the layout exactly is refused; nothing is rounded.
- The FerroLayout app finds the PDKs in `$PDK_ROOT`, FerroSchem in the folder of its Preferences too.
- In the browser, `From file...` always works. The PDK's libraries need FerroSchem's `sim-bridge` on the computer
  that has the PDK.

## Check
- **Live DRC** marks breaches of the main width, spacing, area and enclosure rules while you draw. A click on
  the count goes to the next one. It finds less than the PDK's own rules.
- **Checks** runs DRC, LVS and parasitic extraction with the PDK's rules in Magic, KLayout and Netgen, on
  what is on screen, saved or not. The programs must be installed. In the browser they run through
  FerroSchem's `sim-bridge`.

Run the full DRC and LVS before you send a layout anywhere.

## Files
- Layouts are saved as GDSII (`.gds`, `.gds.gz`). What FerroLayout does not know in a file is kept.
- Magic layouts (`.mag`) are only read: their layers have no GDSII numbers.
- Save asks first when another program changed the file since you opened it.
- Closing the window and quitting ask about unsaved work. On a Mac, the Dock's Quit, logging out and shutting
  down do not ask; the work is offered again at the next start, as after a crash.
- In the browser (inside FerroSchem), saving is a download. Unsaved layouts are kept in the browser and come
  back at the next visit, without their undo history. Choose the PDK again if the layout has only a few
  layers. FerroSchem says so when it cannot keep one, because
  it is above 16 MiB or the browser stores nothing. Save that one before you close the page.

## Without a window
Every edit is a command, for scripts and agents: see `ferrolayout --help`, and `layout.commands` for the list.
