<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<div align="center">

<img src=".github/readme/logo.svg" width="112" alt="">

# LunarLayout

**Open-source physical design and verification for integrated circuits.**

Edit GDSII layouts, check design rules, compare connectivity with a schematic and extract parasitics.<br>
Use the desktop editor, automate checks from the command line or build on the Rust libraries.

[![Checks](https://github.com/lunareda/lunarlayout/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/lunareda/lunarlayout/actions/workflows/check.yml)
[![Version](https://img.shields.io/github/v/tag/lunareda/lunarlayout?label=version&color=d3869b)](https://github.com/lunareda/lunarlayout/tags)
[![Licence: GPL-3.0-or-later](https://img.shields.io/badge/licence-GPL--3.0--or--later-fabd2f)](LICENSE)

[Guide](docs/guide.md) ·
[LunarSchem](https://github.com/lunareda/lunarschem) ·
[Report a problem](https://github.com/lunareda/lunarlayout/issues)

<img src=".github/readme/editor.webp" width="960" alt="A logic gate's schematic on the left and its layout in the LunarLayout editor on the right: a transistor is marked in both, and a thin line shows the wire still to draw">

<sub>LunarLayout inside LunarSchem, with the schematic beside the layout</sub>

</div>

In [LunarSchem](https://github.com/lunareda/lunarschem), select a transistor in the schematic to
find it in LunarLayout. The standalone editor lets you inspect and edit a layout without opening a schematic.

<div align="center">
<img src=".github/readme/app.webp" width="720" alt="The LunarLayout app with a chip open: a block of standard cells with a small output stage below it, the drawing tools at the top and the layer list at the right"><br>
<sub>The app of its own, with a finished SKY130 chip from the examples</sub>
</div>

## Draw and verify a layout

- **Draw with process rules.** Place transistors, resistors, capacitors, wires and vias using built-in
  rules for SKY130, GF180MCU or IHP SG13G2. Live design rule checks (DRC) flag width, spacing,
  area and enclosure errors while you draw.
- **Work from a schematic.** Place devices at the sizes specified in the netlist, identify missing
  connections and spot shorts as you route.
- **Check the finished layout.** Run the process design kit's DRC rules with Magic or KLayout.
  Compare layout versus schematic (LVS) with Magic and Netgen or with KLayout.
- **Extract parasitics.** Use Magic to generate an extracted netlist. In LunarSchem,
  [compare simulations with and without the layout's wiring](https://docs.lunareda.org/guides/layout/#simulate-with-the-layouts-wires).
- **Preserve GDSII records.** The writer keeps records the editor does not interpret.
- **Script edits.** The editor, command line, scripts and agents use the same undoable commands.

| Format | Read | Write |
| :--- | :---: | :---: |
| GDSII (`.gds`, `.gds.gz`) | yes | yes |
| Magic (`.mag`), LEF, DEF | yes | |
| KLayout layer colours (`.lyp`) and marker databases (`.lyrdb`) | yes | |

## Get it

Every [LunarSchem download](https://github.com/lunareda/lunarschem/releases/latest) includes LunarLayout.
To install the standalone editor from source, use [Rust](https://rustup.rs) 1.89 or newer.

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

## Project direction

The [LunarEDA roadmap](https://github.com/lunareda/.github/blob/main/ROADMAP.md) calls for
layouts that preserve matching and symmetry as device sizes change. We plan to evaluate placement
and routing suggestions against fresh extraction and post-layout simulations.

Other goals include faster loading of large GDSII files, OASIS support and routing guided by the
schematic. See the [development notes](plan/STATUS.md) for progress and the
[PDK compatibility report](https://docs.lunareda.org/reference/pdk-compatibility/) for current
verification results and known limitations.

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
