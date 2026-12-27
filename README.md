<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<div align="center">

<img src=".github/readme/logo.svg" width="112" alt="">

# LunarLayout

**An IC layout editor for open-source silicon.**

Draw a chip layout with the rules of an open PDK, compare it with its schematic, and check it with DRC, LVS and extraction.<br>
A desktop app, a command line and a set of Rust crates.

[![Checks](https://github.com/lunareda/lunarlayout/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/lunareda/lunarlayout/actions/workflows/check.yml)
[![Version](https://img.shields.io/github/v/tag/lunareda/lunarlayout?label=version&color=d3869b)](https://github.com/lunareda/lunarlayout/tags)
[![Licence: GPL-3.0-or-later](https://img.shields.io/badge/licence-GPL--3.0--or--later-fabd2f)](LICENSE)

[Guide](docs/guide.md) ·
[LunarSchem](https://github.com/lunareda/lunarschem) ·
[Report a problem](https://github.com/lunareda/lunarlayout/issues)

<img src=".github/readme/editor.webp" width="960" alt="A logic gate's schematic on the left and its layout in the LunarLayout editor on the right: a transistor is marked in both, and a thin line shows the wire still to draw">

<sub>LunarLayout inside LunarSchem, with the schematic beside the layout</sub>

</div>

LunarLayout is the layout editor inside [LunarSchem](https://github.com/lunareda/lunarschem), and it also works on its own.

<div align="center">
<img src=".github/readme/app.webp" width="720" alt="The LunarLayout app with a chip open: a block of standard cells with a small output stage below it, the drawing tools at the top and the layer list at the right"><br>
<sub>The app of its own, with a finished SKY130 chip from the examples</sub>
</div>

## What it does

- **Draws with the PDK's rules.** Wires, vias, transistors, resistors and capacitors follow SKY130, GF180MCU or
  IHP SG13G2, which are built in. Live DRC marks width, spacing, area and enclosure errors while you draw.
- **Works from the schematic.** Place the devices of a netlist with their sizes, see which nets still need a wire, and
  spot shorts as they happen. In LunarSchem, pick a transistor in the schematic and it is marked in the layout.
- **Runs the full checks.** DRC with Magic or KLayout, LVS with Magic and Netgen or with KLayout, and parasitic extraction
  with Magic, all with the PDK's own rules.
- **Saves without loss.** What it does not understand in a GDSII file is kept and written back.
- **Scripts well.** Every edit is a command, so the command line, scripts and agents can do what the mouse does, and undo it.

| Format | Read | Write |
| :--- | :---: | :---: |
| GDSII (`.gds`, `.gds.gz`) | yes | yes |
| Magic (`.mag`), LEF, DEF | yes | |
| KLayout layer colours (`.lyp`) and marker databases (`.lyrdb`) | yes | |

## Get it

LunarLayout is built into every [LunarSchem download](https://github.com/lunareda/lunarschem/releases/latest). The app of
its own is built from source, with [Rust](https://rustup.rs) 1.89 or newer.

```sh
cargo install --git https://github.com/lunareda/lunarlayout lunarlayout-app
```

## Use it

```sh
lunarlayout chip.gds                        # open it in the window
lunarlayout inspect chip.gds                # a JSON summary: cells, layers, sizes
lunarlayout render chip.gds -o chip.svg     # or .png
```

Draw from a script: a JSON list of commands is done as a whole, or not at all.

```sh
echo '[{"id":"layout.cell.add","params":{"name":"top"}},
  {"id":"layout.shape.add","params":{"layer":"68/20","rect":[0,0,1,0.5]}}]' > edits.json
lunarlayout exec --commands edits.json -o new.gds
```

An inverter in SKY130, drawn from [`examples/`](examples) and checked with the PDK's rules. The checks need Magic and Netgen,
and `$PDK_ROOT` set to the folder of your PDKs:

```sh
lunarlayout exec --pdk sky130A --commands examples/inverter-sky130A.json -o inverter.gds
cat > inverter.spice <<'EOF'
.subckt inverter A Y VPWR VGND
X1 Y A VPWR VPWR sky130_fd_pr__pfet_01v8 w=1 l=0.15
X2 Y A VGND VGND sky130_fd_pr__nfet_01v8 w=0.65 l=0.15
.ends
EOF
lunarlayout drc inverter.gds --tool magic           # without --tool, KLayout does it
lunarlayout lvs inverter.gds inverter.spice
lunarlayout pex inverter.gds -o extracted.spice     # the netlist with its parasitic capacitors
```

The [guide](docs/guide.md) shows how to draw, wire and check a layout in the window, with all the tools and keys.

## The code

| Crate | What it holds |
| :--- | :--- |
| [`lunarlayout`](crates/lunarlayout) | The layout model, readers and the GDSII writer, live DRC, the match with a netlist, SVG and PNG export |
| [`lunarlayout-engine`](crates/lunarlayout-engine) | Editing: one set of commands with selection, undo and batches |
| [`lunarlayout-verify`](crates/lunarlayout-verify) | DRC, LVS and extraction through Magic, KLayout and Netgen |
| [`lunarlayout-egui`](crates/lunarlayout-egui) | The layout canvas and its tools as an egui widget |

## What comes next

Faster loading of very large GDSII files, OASIS files, and wires that follow the schematic.
[`plan/STATUS.md`](plan/STATUS.md) says where the work stands.

## Contributing

Bug reports and fixes are welcome. [`AGENTS.md`](AGENTS.md) holds the rules of the code, for people and agents alike, and the
checks that every change passes.

## Licence

LunarLayout is free software under [GPL-3.0-or-later](LICENSE); see [`NOTICE`](NOTICE) and [`ATTRIBUTION.md`](ATTRIBUTION.md).
Its interactive rule checks and stream handling learn from Magic and KLayout. The LunarEDA names and logos follow the
[trademark policy](TRADEMARK.md).

<div align="center"><br><sub>Part of <a href="https://github.com/lunareda">LunarEDA</a>:
<a href="https://github.com/lunareda/lunarschem">LunarSchem</a> · <a href="https://github.com/lunareda/lunarwave">LunarWave</a> ·
<b>LunarLayout</b></sub></div>
