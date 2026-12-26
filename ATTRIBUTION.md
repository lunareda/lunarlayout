# Attribution

LunarLayout is licensed GPL-3.0-or-later. This file records code, data, formats and ideas taken
from other projects. Add a row whenever ported or copied material lands in the repo.

| Area in LunarLayout | Source project | Source files | License | Notes |
|---|---|---|---|---|
| Built-in technology profiles (`crates/lunarlayout/src/tech/builtin.rs`, `tech/rules.rs`, `tech/devices.rs`, `tech/transistors.rs`, `drc/rules.rs`, `tech/pdk_names/`) | SkyWater Open Source PDK (sky130A), GlobalFoundries gf180mcu PDK, IHP Open PDK (sg13g2) | Each PDK's KLayout layer properties (`.lyp`) and 2.5D stack (`.lyd25`) files, and its design rules | Apache-2.0 | Facts only: GDS layer and datatype numbers, layer names (`tech/pdk_names/*.txt`, one `layer/datatype name` per line), layer roles and approximate layer heights and thicknesses, the least sizes, spaces and overlaps of wires, vias and transistors, and the layers and model names that tell the devices apart. No PDK file is copied or shipped whole. |
| LunarLayout mark (`apps/lunarlayout/assets/lunarlayout.svg`, the window icons beside it, `apps/lunarlayout/src/brand.rs`) | LunarEDA website (`lunareda/lunareda.org`) | `brand/lunarlayout.svg`, `brand/lunarlayout-favicon.svg` | LunarEDA brand and trademark policy (`TRADEMARK.md`) | LunarEDA's own product mark; the PNGs are drawn from the SVG by LunarSchem's `cargo xtask icons`. Forks replace it as the trademark policy says. |
