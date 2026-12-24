# Fix plan for the review of `v0.4.2`

Status: **all slices are fixed and checked** (2026-12-24) in `v0.4.3`. What was found and left out is under "Open points".

Every claim of the outside review of `v0.4.2`, and those of the `v0.4.0` review it carries on, was checked against `fa58c70`
(FerroLayout) and `934ed76` (FerroSchem). Numbers are those of the reviews; `M1` to `M9` are the list "Medium & Low".

How each was checked:
- **Reproduced:** a small program or test showed it, in a copy of the repository.
- **Read:** the code says so, but it was not made to happen.

## Not valid, or not worth a fix

| Claim | Why |
|---|---|
| 3.2 KLayout LVS fails clean symmetric circuits | Wrong. KLayout 0.30.14 reports the devices of a symmetric circuit as a plain match. Only the nets get a warning, and we ignore that already. |
| M4 tall PMOS rows break well spacing | Wrong. Wells of W = 20 um rows are 21 um apart; the rules ask for 1.8 um at most. The opposite is true: P rows waste the height of a transistor (slice D). |
| N6, `+ MASK` after the width of a special wire | Not DEF. The grammar allows only `+ SHAPE` and `+ STYLE` there. The forms that DEF has (`MASK 1` before a point, `+ MASK 1 + RECT`) are read correctly. |
| 5.3 viewport becomes NaN at scale 0 | The view is fitted before input is read, so the scale is above zero. |
| 5.11 paste keeps an older child cell | The pasted cell is as it was when copied, which is right. |
| 5.12 device preview cache | The review withdrew it, apart from a flicker of one frame. |

## Valid, but smaller than the review says

| Claim | What is true |
|---|---|
| 1.1 field and button in one frame | Only when press and release arrive in one frame, as a trackpad tap can do. A slower click is fine. The damage is real: see slice A. |
| 1.2 recovery never tries again | It tries again at the next edit. Not at exit, and not without another edit. |
| 2.4 inverted boxes in guard rings | Only with a `gap` typed in and something smaller than about 1.2 um inside. |
| 3.1 the window hangs for minutes | Shorts: 2.6 s to 7.2 s for 6,000 to 16,000 shorted devices. Live DRC: 0.28 s for 12,100 vias. |
| 3.3 short across an odd number of gates | Missed only while source and drain have no labels. |
| N4 `BEGINEXT` | Only when nothing stands between it and `COMPONENTS`. |
| N5 PDK folder ignored | Only for a PDK that neither `PDK_ROOT` nor the usual folders lead to. |
| N6 `VIA ITERATE` | A real parse error, but no LEF file of the three PDKs has it. |

## Slice A: no lost or wrong work

| Claim | Checked | Fix |
|---|---|---|
| 1.1 | Reproduced: a tap on Undo is taken back at once and Redo is gone; a tap on Up overwrote a box in the cell above | Commands of a field carry the cell and state they are for, and go before those of buttons |
| 5.4 | Reproduced: choosing the PDK does not bring up Width, Length and Gates | The form also remembers the cell and the PDK |
| 1.2 | Read (FerroSchem) | A copy that failed is tried again; the old copy stays until the new one is written, and the user is told |
| 1.4 | Reproduced: work is not offered within 60 s of a crash | Lock files, as FerroSchem has them; no clock and no reuse of process numbers |
| 1.5 | Read | `keep_now` says whether it worked; only then is the old copy deleted. Clear after a save during a write |
| 1.3 | Reproduced: hangs for good | Refuse cells that hold themselves |
| 1.6 | Reproduced: array past the limit, name of 70,000 letters, `Ω` in an older file, all accepted and then not savable | Check these when editing |
| 1.7 | Reproduced (`BOX`), read (the rest) | Write a boundary when it is no rectangle; ask before Save As replaces a file; keep `v1.2` in a name; keep at least one cell |

## Slice B: checks that can be trusted

| Claim | Checked | Fix |
|---|---|---|
| **N1** | Reproduced with the real tools: KLayout's DRC calls `pwm.def` **clean** (256 rules), though its cells are only outlines | The layout remembers that it is from LEF or DEF, also after an edit; every check refuses it, in both apps |
| N7 | Reproduced: included cells lose their global supply; `PULSE(0 1.8 0 ...)` and `ac` give a false pin `0`; `$SUB=VDD` is missed | Join the includes first; read sources and `$SUB=` properly |
| N8 | Reproduced: `X1 a mid / inv` stays on a net that is gone | Count the nets before `/` |
| M6 | Reproduced: `W=7000n` and `7e-6` give wrong or no capacitor area | One reader for numbers with units; ignore case; `C1` stays `C1` |
| M5, M7 | Reproduced (M5), read (M7) | Follow supplies through all levels, no hint for ordinary inner nets; look only at the cell of an `X` card |
| N9 | Read; needs Windows to try | Hand both paths to `mklink` quoted, through variables |
| 3.4 | Read | Mark LVS as old when the netlist changes; find names with `/`; Stop also ends the search for places |

## Slice C: large blocks, LEF and DEF

| Claim | Checked | Fix |
|---|---|---|
| N2 | Reproduced: a box drawn in an empty cell never shows in a parent of 5,001 items | Forget the index of every cell above a changed one; follow cells by name when their number changes |
| N3 | Reproduced: of two blocks side by side the second is not drawn, not even as an outline | Outline what found no room |
| N4 | Reproduced | Skip extensions, as the main reader does |
| N5 | Reproduced: 5 cells instead of 33, and no warning | Pass the PDK folder and project on; warn when cells have no LEF |
| N6 | Reproduced (`ITERATE`, layers), read (32-bit count, search order) | Read `ITERATE`; count in 64 bits; blocked areas of cuts and of gf180mcu on their own layers; technology LEF always and first |
| M1 to M3 | Reproduced (M1), read (M2, M3) | All copies of an array; exact bit names; true outline of slanted wires; marks go with another layout or marker |
| M8 | Read | The metal after a via without LEF; pin order; `;#`; capitals; a rule after the wires |

## Slice D: devices and the schematic

| Claim | Checked | Fix |
|---|---|---|
| 2.1 | Reproduced: all 13 sky130 resistors fail in the Device tool and when resized; an update leaves the old cell behind | Know them by their short names |
| 2.2 | Reproduced: `w=1000u` is read as 0.001 um; `width: 500000` draws 0.5 um | Keep whether a unit was given |
| 2.3 | Reproduced: a 2x2 array becomes 4x1; a cell called `amp_w10_l2` stops the whole update | Keep the rows and columns; pass over names of no PDK device |
| 2.4 | Reproduced: a ring lands off the 5 nm grid | Snap outwards to the grid; check the hole against the widest mark |
| 2.6 | Reproduced: `Q1 ... npn13G2` finds no cell; `R1 a b 10k $SUB=s $[rhigh]` is taken for a model `10k` | Read both, and comments after `$` |
| 3.3, 3.4 | Reproduced (odd gates, doubled resistor, name given twice, device in a group), read (the rest) | See each; a net that is too big is passed over instead of ending the list |
| 2.5, M9 | Read (2.5), reproduced (`my_project` counts as a PDK library) | Checked sums; look at the library's folder name only |
| *Ours* | Reproduced: P rows of W = 20 um leave 21 um free | Take the height once |

## Slice E: speed and the canvas

| Claim | Checked | Fix |
|---|---|---|
| 3.1 | Measured, above | Look shapes up by place; do the search for shorts in steps |
| 5.1 | Reproduced: after Esc in Paste, Q no longer turns the selection | Esc drops what was to be pasted |
| 5.2 | Reproduced: 2x1 cannot become 2x2 | Offer the cell's height as the first row step |
| 5.5 | Reproduced: closing a polygon takes two clicks when the last corner is not in line | Compare with the pointer itself |
| 5.7 | Reproduced: with the ruler, arrows move and Delete deletes the selection | No editing keys with a view tool |
| 5.8 | Reproduced: a rename loses the way back up | Follow the new name |
| 5.6, 5.9, 5.10, 5.13 | Read | Keys of a field stay there; devices go to the cell they were asked for; no busy waiting; a refused wire stays in hand |

## Slice F: the release pass

1. All checks of `AGENTS.md`, and `pdk-rules.sh`, `library-cells.sh`, `live-drc.sh`, `roundtrip.sh` and `edit-files.sh`.
2. On screen in both desktop apps and in the browser, with the local agent.
3. `plan/STATUS.md` and the guide; then, once approved, `v0.4.3` and FerroSchem pinned to it.

Each fix of a lost shape, a crash or a wrong result gets one regression test, in the test file of its area.

## Pinning FerroSchem to the new version

It needs four one-line changes that do not build with `v0.4.2`. They were tested in a copy of FerroSchem with the changed
FerroLayout: all its tests pass.

| File | Change |
|---|---|
| `crates/engine/src/verification/layout/edit.rs` | `LayoutSource::unsaved(.., l.layout())`: outlines are not checked after an edit either (N1) |
| `crates/engine/src/verification/check_run.rs` | `find_places(.., host)`: Stop also ends the search (3.4) |
| `crates/engine/src/simulation/hdl_links.rs` | `load_layout_with(host, &source, self.pdk_choice(params)?)` (N5) |
| `crates/engine/src/verification/layout.rs` | `load_layout_with(host, &source, choice)` in place of `load_layout` (N5) |

The fixes of 1.2 and M9 in FerroSchem do not need them.

## Open points

- **A DEF block saved as GDSII** cannot be told from a real one when it is opened again. The window says so while it is open.
- **N9** was not tried: it needs Windows.
- An array whose rows or columns the user changed keeps them when its number of copies in the schematic changes only if it still
  has as many; else it becomes one row.
