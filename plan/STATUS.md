# LunarLayout status

On 2026-12-26 FerroLayout became LunarLayout, FerroSchem LunarSchem, FerroSignal LunarWave and FerroMicro LunarEDA; the repository is `lunareda/lunarlayout`.

Four wrong or unhelpful check answers, found on the PDK libraries (2026-12-27): a resistor without a
model was not counted as a device; a cell without parts read "mismatch"; from GDSII, labelled nets
that Magic made no pin of caused mismatches, now retried with every label as a pin, and extraction
names them. Checked: crate tests, the full PDK suite of LunarSchem (36 of 36). Not in a release.

## Active focus
- **README:** updated `README.md` to cover standalone and integrated verification and link the
  LunarEDA 2027–2028 roadmap and PDK compatibility report.
- **Version 0.5.4, KLayout's LVS compares the pins too (2026-12-28):** the PDKs' decks pair nets by what is on them, so two swapped
  pins, a pin without a label and a label on the wrong metal were all a match. The labels are now held against the schematic's
  pins (`checks/lvs/pins.rs`), and a match with a wrong pin is a mismatch that names it. A symmetric circuit whose halves KLayout
  pairs crosswise still matches. A pin on the substrate, whose label a deck does not read (`VNB` in SKY130's cells), gets a note.
  - Filler and well tap cells no longer make every finished digital block differ: SKY130's deck dropped them from the schematic
    only. What the PDK's own netlist describes as empty is not missing.
  - A capacitor whose area is right is no longer listed among the differences, for its capacitance.
  - *Checked:* tests, clippy, and through LunarSchem's command line on Linux with KLayout 0.28 and 0.30: a SKY130 op-amp stage with
    eight kinds of wrong labels, 20 example layouts, and 16 standard cells each of SKY130 and IHP against Netgen.
    *Not checked:* macOS, Windows, on screen in this app.
  - *Known:* GF180's newest deck compares the pins of the top cell itself and does not know the well pins of its standard cells
    (`VNW`, `VPW`). IHP's newest deck reads transistors only as `M`, not as `X`, so a schematic from its symbols is "not complete";
    Netgen compares both. SKY130's deck reads labels from the label layers (`68/5`), not the pin layers (`68/16`), and a note says so.
- **Version 0.5.3, checks that agree with the tools (2026-12-28):** fixes found by checking every cell of the three
  PDKs, and a warning when Magic reads the connections of a GDSII file differently with all cells merged.
  *Checked:* the full checks here and every PDK cell on macOS. *Not checked:* Linux, Windows.
- **Connections checked by a second reading of GDSII (2026-12-27):** Magic reads one cell at a time and can short
  a net where the shapes of a contact or transistor lie in different cells (seen: IHP `sg13g2_GateDecode`, GF180 SRAM
  `lcol4_512_3v512x8m81`). Extraction, and an LVS that does not match, now read the layout again with all cells merged
  and say so when the transistor nets differ; the netlist is not changed. On by default, switched off in the app or
  with `--no-connection-check`. A KLayout LVS that compared no devices is "not complete", not a mismatch.
  *Checked:* tests, clippy, the PDK checks through LunarSchem. *Not checked:* the switch on screen in this app.
- **A stopped app left its check tool running (2026-12-27):** the time limit ended it, but not a terminated or
  interrupted run (seen: a Netgen 12 hours old holding 21 GB). On macOS and Linux a shell now waits on a pipe from
  the app and kills the tool's group when it closes (`tools/group.rs`); Windows already did with its job.
  *Checked:* macOS, terminate, Ctrl-C and forced kill of the command line. *Not checked:* Linux, quitting the desktop app.
- **Every command and option of the program tested (2026-12-27):** 70 scripted runs on Linux with Magic, Netgen, KLayout and
  SKY130, and the window's own options by hand.
  - `lvs` without `--cell` took the first circuit of the netlist, which after place and route is a standard cell. It now
    compares the block, when the netlist has a circuit of its name.
  - An option without its value, and a `--width` or `--height` that is no number, were ignored; they are errors now, and so is
    a picture that is neither `.svg` nor `.png`.
  - `--version`, `help` and `<command> --help` exist. A mistyped command is an error, where it opened a window.
  - *Not checked:* macOS, Windows, GF180MCU and IHP rules.
- **Version 0.5.2, labels that read on any background (2026-12-27):** the names on wells and other dark layers (SKY130 `VPB`, `VNB`)
  were almost the background's colour. A label keeps its layer's colour, made lighter or darker as far as reading it
  takes, on a more solid box. *Checked:* tests, clippy, and on screen in LunarSchem's desktop app on Linux.
  *Not checked:* macOS, Windows, a browser. LunarSchem needs tag `v0.5.2`.
- **Five faults in Magic checks, found by comparing with the tools run directly (2026-12-27):**
  - Extraction flattened the parts a PDK marks `device primitive` (SKY130 metal capacitors) into loose wires, so
    they were missing from the netlist. They are now kept.
  - A GDSII cell whose name the PDK tells Magic to merge (SKY130 `*_CDNS_*`) was "empty" when it was the one checked.
  - Magic locked the `.mag` files, so a second run on the same cell got them read-only; locking is off.
  - Magic DRC merged contact cells only in cells of over 100 items, so small cells got false violations; it now
    merges in every GDSII cell and checks a cell that comes out empty again as it is.
  - Extraction and LVS from GDSII dropped transistors whose contacts are in cells of their own (SKY130 high
    voltage: 112 of 138 kept on `gpio_odrvrv2`). Cells without text are now merged into their parents while read.
    LVS from GDSII compares cell by cell and, on a mismatch, flat: cell by cell a sub-cell can then lose its
    substrate connection, and flat the shared shapes of mirrored memory cells count once. A match either way counts.
  - *Checked:* on macOS with SKY130, by hand and in `scripts/pdk-checks` of LunarSchem. *Not checked:* Linux, Windows.
    LunarSchem gets them with a new tag, needed before its release.
- **LVS names the pins a layout lacks (2026-12-27):** when devices and nets are as many on both sides and Netgen fails
  only on the pins, a note names the schematic pins without a label. Tried on a GF180 bit cell array (`vdd`, `vss`).
  LunarSchem gets it with a new tag.
The layout editor for the 29 December 2026 release: [editor-plan.md](./editor-plan.md),
[ADR 0001](./adr/0001-layout-editor.md). All slices are done, and so are the ten features of its second part, tagged
`v0.4.0`. The newest tag is `v0.5.3`; `v0.5.4` follows the merge of this version.

## Version 0.5.0: the name is LunarLayout (2026-12-26)
- The repository, the crates, the program, the names on screen and the icon changed; nothing else did.
- The app starts with fresh settings, because its settings folder has the new name. LunarSchem needs tag `v0.5.0`.

## Version 0.4.7: host-configurable canvas navigation (2026-12-26)
- Added `LayoutNavigation`, `LayoutDragAction`, and `LayoutView::navigation(...)` so hosts such as
  LunarSchem can apply Canvas Navigation presets (Classic CAD, Pan-First Trackpad, Pan-First Mouse)
  and `scroll_zooms` across both viewing and editing modes.
- *Checked:* `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace` (including `canvas_navigation_settings_control_pan_select_and_scroll`),
  `cargo xtask` checks (`layers`, `brand-check`, `ui-components`, `headers`), `wasm32-unknown-unknown`
  check, and manual verification in LunarSchem desktop on macOS.

## Version 0.4.6: checks on PDK cells (2026-12-26)
- A `.mag` child cell that draws nothing and only names a GDSII file is warned about, and Magic DRC,
  extraction and LVS are then incomplete: Magic sees it as empty. A GF180 SRAM cell gave 30 devices
  instead of 275.
- A cell whose name starts with a digit is found again: Magic writes its subcircuit with an `x` in front.
- LVS of a cell without devices says so instead of "Netgen's result is not understood".
- *Checked:* workspace tests, clippy, layers. LVS was run on 2,062 PDK cells with this code.

## Version 0.4.5 (2026-12-25)
- A layer is picked automatically when drawing by two clicks or by corners, not only by dragging.
- *Checked:* all tests, and the box by two clicks in LunarSchem's web app.

## Usability and editing polish (2026-12-25)
- **Canvas navigation and shortcuts:** kept canvas shortcuts active after clicking the toolbar or
  moving the pointer outside the canvas, prevented `Shift + Space + drag` from triggering box-zoom
  while panning, added `Grab` / `Grabbing` / `Crosshair` / `Move` / `Copy` cursor feedback, locked
  horizontal two-finger trackpad swipes to pan with clamped wheel zoom, and added `Cmd/Ctrl + +/-`
  zoom shortcuts.
- **Editing flow:** auto-pick the first visible layer when starting to draw with no active layer,
  keep partial polygon/path drafts intact with a notice when pressing `Enter` too early, keep toolbar
  Undo consistent with `Cmd/Ctrl+Z` (popping draft corners first), restrict `U`/`D` via stepping to
  Path mode, hide reshape handles on tiny shapes, and show `"Copy by ..."` when holding `Alt` while
  moving.
- **Panels and dialogs:** attached layer right-click menu (`Solo` / `Show all` / `Hide all`) and PDK
  tooltip to the layer name label in edit mode, placed safe `"Save As..."` before destructive
  `"Replace"` in the overwrite prompt, switched back to `marked_cell` when stepping DRC markers,
  moved errors into a wrapped dismissible banner, explained disabled LVS when no netlist is loaded,
  and preserved the native `.app` bundle icon on macOS.
- *Checked:* `cargo fmt`, `cargo clippy --workspace --all-targets -D warnings`,
  `cargo test --workspace` (including 2 new regression tests), `cargo xtask` checks (`layers`,
  `brand-check`, `ui-components`, `headers`). *Not checked:* desktop window by hand.

## Shortcuts of the host pick no tool (2026-12-25)
Ctrl+S in LunarSchem, pressed and let go within one slow frame, also picked the Device tool, whose key is S. Every key now asks the key press
itself whether Cmd, Ctrl or Alt was held (`pressed_alone` in `view/input.rs`). It waits for the next tag.
*Checked:* the tests and on screen in LunarSchem on Ubuntu 26.04, before the merge with the polish below; after it only `fmt` and clippy.
**Still to do:** `cargo test --workspace` on the merged code.

## `v0.4.4`: extraction with parts off the chip, and older Netgen (2026-12-25)
- **Netgen before 1.5.230** (Ubuntu 26.04 has 1.5.133) writes no "Final result:", and does not say there when only the pins of the top cells
  differ. A report without it is a match only when the lines about the pins and the device classes come right before the verdict
  (`old_result` in `tools/netgen.rs`). Anything else is "not complete", with a word on the version.
  *Checked* with reports of 1.5.334 rewritten in the old form: a match, an extra pin, a renamed pin. *Not checked:* a real 1.5.133.
- **`VerifyError::WhichPdk(names)`** when more than one PDK suits the layout, so that each app can offer the names in its own way. The
  command line names `--pdk`.
- **Parts that are not on the chip** (LunarSchem issue 25): `splice_extracted` takes their names, keeps them beside the layout, and refuses one
  on a net that the layout has no pin for. `placed_subckts` says which subcircuit places which.

## `v0.4.3`: fixes from the review of `v0.4.2` (2026-12-24)
[review-0.4.2-fixes.md](./review-0.4.2-fixes.md) has every claim, how it was checked, and what was not valid.
- **No lost or wrong work:** what is typed in a field goes to the cell it was typed for, and before the button that was
  pressed. Recovery copies are kept for each window with a lock file. What a GDSII file cannot hold is refused when editing, not when saving.
  Cells that hold themselves no longer hang `ungroup`. Save As asks before it replaces a file.
- **Checks:** blocks from LEF and DEF are refused in DRC, LVS and extraction, also after an edit (`Layout::outlines_only`). Global
  supplies are found through included files and all levels. LVS results are marked as old after a change of the netlist.
- **LEF and DEF:** `VIA ITERATE`, extensions, pins and rules in any order, blocked cuts on their own layers. The chosen PDK folder is
  used, and warnings are shown in the app.
- **Devices:** resistors by their short names, arrays keep their rows and columns, devices in groups are found by name, `Q` devices and
  `$SUB=`, `$[model]` in netlists, a source tied to its drain is a short with any number of gates, rings on the grid.
- **Speed:** 16,000 shorted devices take 0.6 s in place of 7 s, live DRC of 12,100 vias 0.11 s in place of 0.28 s.
- **API:** `LayoutSource::unsaved` takes the layout, `LvsReport::find_places` the host, and `load_layout_with` a `PdkChoice`.
- *Checked:* all tests of both repositories; `pdk-rules.sh`, `library-cells.sh`, `live-drc.sh`, `roundtrip.sh` and `edit-files.sh` on
  the three PDKs. On screen in the LunarLayout app and in LunarSchem's
  desktop app (built with these changes): typing, Undo, an unsaved layout brought back after a crash, and a DEF block refused by
  DRC. In LunarSchem's web app: devices in arrays, typing, Undo, the ruler and polygons.
- *Not checked:* Linux and Windows, among it the links for paths with special letters (`tools/native.rs`).

## `v0.4.2`: LEF and DEF, and large blocks (2026-12-24)
For the digital design work in LunarSchem (its `plan/digital-plan.md`, target 6).
- **Reading LEF and DEF** (`crates/lunarlayout/src/readers/lefdef/`): `.def` shows a placed and routed block, `.lef` the cells
  and vias it describes. `load_layout` finds the LEF files beside the block and in the installed PDKs. Layers get the PDK's
  GDSII numbers by their names. Blocked areas are on a layer of their own, as they are no metal. The net of each wire and
  via is a property (`net_name`), and placed cells have their instance names.
- *Compared* with the GDSII of the same blocks from LibreLane on sky130A, gf180mcuD and ihp-sg13g2, up to 8,938 cells: every
  routing and via layer covers the same area. The 98 LEF files of the three PDKs all read.
- **Large blocks:** a cell with more than 5,000 items gets an index of where they are when it is first drawn. A block with
  42 million shapes (a DEF file of 515 MB) opens in 3.5 s. A redraw took about 380 ms however far in; it takes 0.03 ms to 28 ms
  now, after 1.2 s for the first. From afar the largest shapes are drawn, not the first ones of the file.
- **Names and places** (`view/names.rs`): `names_at` says which net and cell are at a point, `find_names` gives the outlines of
  nets and cells by name, and the view marks them with `show_found` until Esc.
- **Cells a project made itself** (`CellLibraries::choose_own`): the layouts in `layout/<name>/<name>.gds` are listed with the
  PDK's libraries, so `layout.devices.place` brings them in. A subcircuit that a netlist gives only the pins of is a cell to
  place, and no longer nothing.
- *Known limits:* LEF and DEF are only read, and not checked: the insides of the cells are not in them. A cell edited in the
  editor is looked through item by item as before. Layers of an unknown PDK have no numbers, so such a block cannot be saved
  as GDSII. In a browser a DEF opens without LEF files, so its cells and most vias are missing. `CUTPATTERN` of generated vias
  is ignored.

## `v0.4.1`: Windows, and circuits drawn end to end (2026-12-24)
Cells of the five LunarSchem examples were placed and wired by script on Windows 11, then taken through DRC, LVS and
extraction on sky130A.
- **Windows:** paths without the `\\?\` prefix, `klayout_app.exe`, no console windows, junctions where links are refused.
- **LVS:** supplies that are global in the schematic (`.GLOBAL`) are pins of the cells below the top. KLayout's sky130
  deck gets MIM capacitors, bipolar transistors and `special_nfet_01v8` in the form it measures them.
- **Magic:** GDSII cells may come in any order.
- **Placing devices:** a transistor taller than 15 um gets body contacts on both sides (latch-up rules LU.2 and LU.3).
- **Extraction:** a cell that another cell of the file places can be extracted by itself. A testbench that reads a net
  inside the cell gets a message that names it; ngspice only said "singular matrix".
- **Stopping a tool** ends every program it started on Windows too (a job, `tools/group.rs`); Magic went on for hours
  after its time limit. The message names the time limit.
- **LVS mismatch:** a note names a supply that is one net in the layout but one in each cell of the schematic, as when
  only the testbench makes it global.
- **Editor:** the filter of a layer list starts empty each time the list opens.
- *Known limits:* a label on a SKY130 metal itself (68/20) is no pin for Magic; it has to be on the pin layer (68/16).
  Magic reports `rpm.1` on single 0.35 um high-resistance poly resistors, also on its own; KLayout finds
  them correct. A finger wider than 30 um cannot meet LU.2 and LU.3: use `nf=2`.
- *Not checked:* these changes on macOS and Linux.

## `v0.4.0`: ten features for drawing without another program (2026-12-23, [ADR 0003](./adr/0003-devices-and-schematic.md))
- **Clipboard** (`commands/clip.rs`): `layout.clip.copy` gives text that `layout.clip.paste` takes in any layout,
  window or program. Cells come along; same name and contents are used again, as for library cells.
  `layout.cell.group` and `ungroup` make a cell of the selection and the reverse.
- **Devices by size** (`draw/`, `commands/device.rs`, `tech/{passives,generated}.rs`): transistors, resistors and
  capacitors. The size is in the cell's name (`nfet_01v8_w1_l0p15_nf1`), so another size can be typed later.
  Bipolar transistors are the PDKs' own cells.
- **With the schematic** (`circuit/{wiring,shorts,changes}.rs`): lines for what is not wired, a mark where two nets touch
  while you draw, devices whose size or kind
  differs, and `layout.devices.update`, which exchanges them in place and removes sizes nothing uses any more.
- **Guard rings** (`layout.ring.add`), **editing in place** (`view/edit/in_place.rs`).
- **LVS differences on the drawing** (`checks/lvs/places.rs`): the names in the tool's report are looked up in its own
  extracted netlist and in the schematic, and the shapes found from there.
- **For hosts:** `LayoutViewState::command_done` replaces `cell_placed` and `devices_placed`; `place_devices` and
  `update_devices` read the libraries first; `Editor::join_steps` and `changed_cells` let LunarSchem review and undo
  what scripts and assistants do.
- *Shorts checked:* no false one in 1,085 finished library cells, and each of 899 made on purpose was found
  (`examples/library_wiring.rs`).
- **Checked** on sky130A, gf180mcuD and ihp-sg13g2: `scripts/pdk-rules.sh` runs all rings, resistors and capacitors through
  Magic and KLayout, and the resistors and capacitors through LVS with Netgen. `library-cells.sh`, `live-drc.sh`,
  `roundtrip.sh` and `edit-files.sh` pass as before.
- *Known limits:* the bipolar cells of gf180mcuD and IHP's `npn13G2` break rules of Magic's deck as the PDK
  ships them. An update leaves wires alone; where a device that grew now touches one, the short is marked. A net that is only in
  the schematic is shown by the devices that should be on it.

## `v0.3.0` (2026-12-23)
- **Cells from the PDK's libraries and from other files** ([ADR 0002](./adr/0002-cells-from-other-files.md)): the
  Cell tool searches them, `layout.instance.add` takes `from`, `layout.library.find` lists them. Compared in
  KLayout for every cell of the 76 library files of the three PDKs (`scripts/library-cells.sh`, 21 s), and rows
  of placed cells pass the PDK's DRC (`scripts/pdk-rules.sh`). New API, hence `v0.3.0`.
- **Quit and Cmd+Q ask about unsaved work,** as closing the window does. The app has a Mac menu of its own for
  that (`apps/lunarlayout/src/mac_menu.rs`, with `muda`). Don't Save gives the work up for good.
- *Known limit:* the Dock's Quit, logging out and shutting down do not ask, because catching them needs `unsafe`
  code. The work is kept then, and offered at the next start.

## Last completed slice: 7, the release pass (2026-12-23)
The gates of [editor-plan.md](./editor-plan.md):
1. **No known way to lose or corrupt a file.** 1,647 real files open and save unchanged, compared in KLayout
   (`scripts/roundtrip.sh`). New: `scripts/edit-files.sh [seed]` edits real files at random. What it saved reads back
   the same, a command that failed changed nothing, and undo gives the file as it was: 1,638 files, 12 seeds,
   737,000 commands. KLayout reads the edited files as LunarLayout does.
   *Found and fixed:* LunarSchem saved over a layout that another program had changed since; both apps now ask,
   also for work recovered after a crash.
2. **A drawn layout passes DRC and LVS with the PDK's own decks:** `scripts/pdk-rules.sh`, for the three PDKs.
3. **LunarSchem's full checks** pass on this version.
4. **Tried on screen** in both desktop apps, and in the browser at desktop and phone size.

- The user guide is [`docs/guide.md`](../docs/guide.md).
- **Not tried:** Windows, Linux and a real phone. The `check` workflow is for Linux, but
  it has not run on this version.

## Slice 6, schematic and layout together (2026-12-22)
- **The circuit of a cell** (`crates/lunarlayout/src/circuit/`) is worked out from its shapes and paired
  with a SPICE netlist by names, sizes and connections. It finds its way with or without labels, and in a
  layout that is not finished. It is for finding things while drawing; whether both agree is for LVS to say.
- **Net tool with a schematic:** a click names the net or device in the schematic, over the whole cell. The
  other way round, what is picked in the schematic is marked and brought into view. In the LunarLayout app
  the schematic is a netlist file, listed in the Schematic panel and read again when it changes on disk.
- **Place Devices** (`layout.devices.place`): draws the transistors of the schematic that the layout does
  not have yet, with their width, length, fingers and copies, wells, implants, contacts and ties, for
  sky130A, gf180mcuD and ihp-sg13g2, and places the cells it uses. It says which devices it left out and why:
  resistors, capacitors, bipolar transistors and models without a table are not drawn. Placements keep the
  device's name, also in the file (GDSII property 61).
- **`layout.probe`** answers the same questions for scripts and agents.
- **Checked:** `examples/library_circuits.rs` pairs the cells of the foundries' libraries with their
  netlists: 423 of 425 of sky130_fd_sc_hd are found whole, and all of the logic cells of GF180 and IHP; what
  is left are probe pads and I/O cells that are not complete by themselves. `scripts/pdk-rules.sh` runs every
  kind of transistor through the PDKs' decks in Magic and KLayout, and an inverter that is placed from its
  schematic and wired also through LVS with Netgen and KLayout: all clean and matching for the three PDKs.
- **Limits:** a cell with more than 1.5 million shapes is not worked through. The match follows a big cell
  (over 60,000 shapes) only when drawing pauses.

## Slice 5, live DRC (2026-12-22)
- **Rules checked while drawing** (`crates/lunarlayout/src/drc/`): width, spacing and notches, area,
  area of holes, cut size, and enclosure, with the rule names of the decks, for sky130A, gf180mcuD and
  ihp-sg13g2. The rules have a table of their own (`drc/rules.rs`): those for drawing (`tech/rules.rs`)
  are stricter in places, and a test keeps them at least as strict.
- **In the widget**, so in both apps: the part in view is checked after every edit, some rules a frame,
  so that drawing does not wait. Errors are marked on the drawing; the switch "Live DRC" and the count
  beside it are in the editing toolbar, and a click on the count goes to the next error.
- **`layout.check`** gives the same findings for a whole cell or a box, for scripts and agents.
- **Compared with the PDKs' decks:** `scripts/live-drc.sh [seed]` damages library cells and vias of all
  metals at random and runs both. Everything live DRC reports is in the deck's report too, with one
  exception: IHP's deck says nothing of a via that lies partly or wholly beside its metal, and live
  DRC marks it. In the eight foundry libraries as they are, it marks a few cells (pads,
  taps, a fill cell); the five of them compared with the decks have the same errors there.
- Tried on screen with the local agent in both desktop apps, and in the browser at desktop and phone
  size, where it needs no bridge. That led to: rules broken at the same place are all named.

Left to the full DRC:
- *All three:* wells apart from sky130's, implants, gates, distances between different layers, density,
  antennas, latch-up, shapes off the grid, devices and memory cells.
- *sky130A:* wider spacing beside wide metal (`m1.3ab` and the like), taps, a contact not covered by li1.
- *gf180mcuD:* rules of the 5 V and 6 V devices (it checks those of 3.3 V, which ask for less), arrays of
  4x4 cuts and more, line ends (`CO.6a`), wide metal, and other metal options than D's.
- *ihp-sg13g2:* wide metal and long parallel runs (`M1.e`, `M1.f`), slanted wires, arrays of cuts, and
  distances between gates and active areas (`Gat.d`).
- With more than 30,000 shapes in and around the view it asks to zoom in.

## Slice 4, checks (2026-12-22)
- **`lunarlayout-verify`** is LunarSchem's `crates/verify`, moved here: DRC with Magic or KLayout, LVS
  with Magic and Netgen or KLayout, extraction with Magic. LunarSchem uses it from here now. The app
  that hosts it says where the programs are (`ToolLookup`); `SystemLookup` finds them, and the PDKs, in
  the environment, the login shell's and the usual folders.
- **In the app:** the Checks panel. A check runs on a copy of the drawing, saved or not, so one can go
  on drawing; it can be stopped, and a result says when the layout has changed since. A violation is
  shown on the drawing with a click. The schematic side of LVS is a SPICE netlist, chosen, dropped on
  the window or given with `--netlist`.
- **On the command line:** `lunarlayout drc`, `lvs` and `pex`, with the exit codes of LunarSchem's.
- **The same reports in both apps:** compared field by field for sky130A (clean, broken rules, a wrong
  width, extraction), gf180mcuD (LVS with KLayout) and ihp-sg13g2 (DRC with both).
- Fixed with it: markers of a `.lyrdb` file were drawn a thousand times too small and not where their
  cell is placed; a wrong path in `MAGIC_BIN` and the like is reported, no other program is used.
- Tried on screen with the local agent in both desktop apps, and in the browser over `sim-bridge`. That
  led to: extraction no longer counts a wire's capacitor with a remark behind it (`; **FLOATING`) as a
  device, and after a stopped or failed check the panel says that a listed result is from an earlier run.

Known limits: a packed
`.gds.gz` can be checked in the app, but not from the command line.

## Slice 3, layout tools (2026-12-22)
- **Polygon operations** (`crates/lunarlayout/src/region.rs`, on the `i_overlay` crate): union,
  intersection, difference, exclusive or, grow and shrink. Results stay on the grid when the shapes
  are on it, and a hole is joined to the outline by a cut. Compared with KLayout on 40 sets of random
  shapes: boxes are equal, slanted sides differ by rounding, and round path ends by their number of
  straight pieces. The comparison found that corners sharper than a right angle were cut nearer than
  the distance asked for, in growing and in the outline of paths; both now keep it.
- **Via and wire rules** of sky130A, gf180mcuD and ihp-sg13g2 (`tech/rules.rs`), for vias, arrays and
  stacks. `scripts/pdk-rules.sh` draws all of them and an inverter, and checks them with the PDKs'
  decks in Magic and KLayout; it needs both, because Magic draws the cuts anew on reading.
- **Commands:** paint, erase, merge, combine, size, combine layers, align, spread, via, wire through
  several layers, and the PDK of a layout, which also sets the drawing grid.
- **In the widget:** the tools Paint (A), Erase (E) and Via (C); a wire goes up or down a layer with U
  and D; the panel beside the drawing has the operations on shapes and on whole layers.
- `examples/inverter-sky130A.json` is an inverter drawn with these commands. It passes the sky130A
  decks in Magic and KLayout, and LVS against its circuit through LunarSchem.
- Tried on screen with the local agent in both desktop apps, and in the browser over `sim-bridge`. That
  led to: a tool without a layer says so at the first click and on the drawing, Esc in an open list
  only closes the list, the view and the toolbar keep still while drawing, and the toolbar fits a phone.
  It also found an old fault of the viewer: with a text in the layer or cell filter, that panel grew
  until no drawing was left.

Known limits: a via that no wire reaches can be smaller than the least area of its metal; a path with a
piece shorter than its width can differ from KLayout by a few nanometres at that place.

## Slice 2, editing on the canvas (2026-12-22)
- **Drawing tools in the widget** (`crates/lunarlayout-egui/src/view/edit/`): select, move, stretch,
  copy, turn, delete, boxes, polygons, paths, labels, placed cells, with snapping, previews, keys and
  touch. `LayoutView::editing` has them; `LayoutView::viewing` shows the same editor without, and going
  from one to the other keeps the view. The widget changes nothing itself: its response holds the
  commands for the host to run.
- **LunarLayout is an editor:** New, Save, Save As, Undo, Redo, a question before unsaved work is
  dropped, and recovery after a stop.
- **LunarSchem hosts the same editor** in its layout tabs (its ADR 0039), on its branch `layout-editor`,
  with DRC, LVS and extraction on unsaved layouts.
- Drawn on screen in the app, saved, and read back exactly by KLayout.

Known limits: a turned label keeps its own direction; `.mag` layouts are only viewed, because
their layers have no GDSII numbers.

## Slice 1, the safe core (2026-12-22)
- **Saving loses nothing.** `write_gds` puts back what the model has no field for: properties, label
  looks, nodes, dates, library records, Latin-1 text, KLayout's data about generated cells. An edited
  cell loses only that last part, because KLayout would build the cell again from it.
  `scripts/roundtrip.sh` opens, saves and compares in KLayout: 1,647 files are the same (the 430 of
  the three PDKs and 1,217 from LunarSchem's `reference/real_circuits`), 776 of them with generated
  cells. That run found that KLayout knows its own cell only in the first place of a file.
- **Items have ids**, cells are shared (`Arc<Cell>`), and `Hierarchy::update` measures again only
  what an edit touched.
- **`crates/lunarlayout-engine`:** `Editor` with its commands (`layout.commands` lists them): cells,
  shapes, placements, selection, move, copy, turn, delete, change layer, batches, undo and redo.
- **`lunarlayout exec [file.gds] --commands edits.json -o out.gds`** edits without a window. Files are
  replaced safely, as LunarSchem does it.
- `cargo xtask ui-components` looked in a folder of LunarWave's and so checked nothing; it now checks
  the widget, and fails when it finds no files.
- LunarSchem builds on these crates without a change, and its layout tests pass (tried in a copy). It
  stays on `v0.1.1`.

## The viewer (2026-12-20)
- Imported from LunarSchem (`lunareda/lunarschem`, branch `feat/lunarlayout-viewer`, commit
  `c14473e`), where it was built as `crates/layout-view` and `crates/layout-view-egui`. Design:
  LunarSchem's ADR 0034 and `plan/lunarlayout-plan.md`, `plan/lunarlayout-visual-plan.md`.
- `lunarlayout`: GDSII (also gzipped), Magic, `.lyp` and `.lyrdb` readers with size limits; cell
  hierarchy; bounded display list (biggest cells first, outlines for what a limit leaves out);
  spatial index; SVG/PNG export; technology profiles for sky130A, gf180mcu and ihp-sg13g2 (roles,
  doping, heights, PDK layer names) with a name-based fallback; net trace, gates and
  cross-section.
- `lunarlayout-egui`: the canvas widget (display modes Clean, Routing, Devices and PDK; focus and
  solo; rulers; Net, Gates and Section tools; DRC markers; layer list and cell tree) and the
  shared toolbar `view_tools`.
- `apps/lunarlayout`: the desktop viewer (LunarLayout mark as window icon and in the toolbar) and
  the `inspect` and `render` commands.
- Tag `v0.1.0`: the first one LunarSchem depends on.
- Tag `v0.1.1` (2026-12-22): a view that shows the whole cell fits it again when its space changes,
  as when a panel docks beside it; a view the user moved or zoomed stays as it is.

## Later
- 2.5D and 3D views (LunarSchem's visual plan items G1 and G2), after the first release.
- Stippled SVG/PNG export; `.lyp` `transparent`, `width` and `marked`.
