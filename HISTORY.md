<!-- SPDX-License-Identifier: GPL-3.0-or-later -->

# LunarLayout history

This file records the private development of LunarLayout, first called FerroLayout, from
8 November to 28 December 2026, before the repository went public. It is not updated; the public
git history continues from here. Dates are the dates of the commits in the private repository
(55 commits on `main` by 28 December).

## Overview

LunarLayout is the layout viewer and editor of LunarEDA: a Rust library and app that read and
save GDSII losslessly, read LEF and DEF, edit layouts with PDK rules, and run DRC, LVS and
extraction with Magic, KLayout and Netgen. LunarSchem builds it in through git tags of this
repository. The license is GPL-3.0-or-later.

## Timeline

### 8 November and 20 December: start and import

- 8 November: the repository was created.
- 20 December: the layout viewer was imported from FerroSchem with its viewer and visual plans
  (`v0.1.0`).

### 22 December: an editor

- Lossless GDSII saving and an editing engine with undo; polygon operations, vias, wires and PDK
  rules; editing on the canvas; design rules checked while drawing; DRC, LVS and extraction run
  in FerroLayout (`v0.1.1`).

### 23 December: placing cells

- Asking about unsaved work however the app is quit, and before replacing a file that changed
  (`v0.2.0`); cells placed from the PDK's libraries and other files (`v0.3.0`); a layout drawn
  from its schematic, and a schematic's nets and devices found in the layout (`v0.4.0`).

### 24 December: LEF, DEF and Windows

- Cells that a project made itself; nets and cells found by name; LEF and DEF read and large
  blocks drawn fast; layout checks on Windows; tools stopped with everything they started
  (`v0.4.1` to `v0.4.3`).

### 25 to 26 December: polish and new names

- 25 December: FerroEDA became FerroMicro. Extraction keeps parts that are not on the chip, older
  Netgen reports are understood, canvas shortcuts and dialogs polished, a new icon (`v0.4.4`,
  `v0.4.5`).
- 26 December: LVS says which pins a layout lacks; checks say when Magic cannot see the whole
  layout (`v0.4.6`); canvas navigation set by the host app (`v0.4.7`); a trademark policy;
  FerroLayout became LunarLayout, from LunarEDA (`v0.5.0`).

### 27 to 28 December: checks that agree with the tools

- GDSII layouts compared cell by cell before flat in LVS, transistors kept when their contacts
  are in cells of their own, Magic checks that see the cell as it is (`v0.5.1`); labels readable
  on dark layers (`v0.5.2`); check answers corrected on the PDK libraries and tools ended when the
  app that started them stops (`v0.5.3`, 28 December). Fixes from testing every command line
  option, and a new readme.
- After the public start: KLayout's LVS compares the names of the pins, and filler cells are no
  difference any more (`v0.5.4`, 28 December).

## Before the public start

The history was tidied before the repository went public. Branches, tags, dates and commit
messages were kept. Commit ids changed, so a commit id quoted in an older file is not in the
public repository.

## State at the public start (28 December 2026)

- Version 0.5.3, the version LunarSchem 0.1.0 uses. Tags `v0.1.0` to `v0.5.3` are kept.
- No release workflow of its own yet; LunarSchem's installers carry the editor.
