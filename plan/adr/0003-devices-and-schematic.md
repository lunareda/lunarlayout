# ADR 0003: Devices drawn by size, and kept in step with the schematic

Status: Accepted (2026-12-23). Extends [ADR 0001](./0001-layout-editor.md) and
[ADR 0002](./0002-cells-from-other-files.md).

## Context
Placing a schematic's transistors was one-way and one-time. Resistors and capacitors had to be drawn by hand, a
changed size in the schematic went unnoticed until LVS, and LVS answered with names instead of places.

## Decision
1. **A device is a plain cell whose name says its size:** `<model>_w<um>_l<um>[_nf<n>]`. Any program can open the file,
   and nothing beside the GDSII file is needed to know the size again. A cell that was changed by hand keeps its
   name but is not taken for the drawn one: the next device of that size gets a cell of its own.
2. **What the PDK has fixed is not drawn again.** Bipolar transistors, and cells the schematic names, come from the
   PDK's libraries. An NPN cell is copied as `<name>_cell`, because Netgen cannot compare a device that sits in a
   cell of its own name.
3. **The schematic is the netlist.** Devices are matched by the name of the placement (GDSII property 61), then by
   connections. What differs is reported by `layout.probe` as `changed` and `extra`. `layout.devices.update` exchanges
   the cell of a placement and leaves its place, direction and name. It moves no wire and deletes no device.
4. **What is to be wired follows from the placed devices,** not from finished wiring: each pin is on the net the
   schematic says. The two ends of a transistor or resistor can be swapped, so there wires already drawn decide.
   This guides drawing; whether both agree is for LVS to say.
5. **A short is shown while drawing,** where one part of the drawing holds pins of two nets. It follows from the placed
   devices, as the lines do, and says nothing about shapes that reach no pin. It is called a short, never LVS.
6. **An LVS difference gets its place from names,** looked up in the netlist the tool extracted and in the schematic. No
   place is shown when none is found for sure.
7. **Rings, resistors and capacitors take their dimensions from tables of our own** (`tech/passives.rs`, `drc/rules.rs`),
   written from the PDKs' published rules and checked by running their decks. No code was taken from Magic, KLayout or
   the PDKs' generators.

## Consequences
- New API for hosts, so the next version is `v0.4.0`.
- A model without a table is placed only when a library has a cell of that name.
