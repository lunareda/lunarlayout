# LunarLayout: instructions for agents

LunarLayout is an open-source, pure-Rust IC layout viewer, growing into an editor. It is an app of its
own and a set of crates that LunarSchem hosts. The rules follow LunarSchem's `AGENTS.md`.

License: **GPL-3.0-or-later**. Every `.rs` file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`.

## Start and end of a session
1. Read `plan/STATUS.md`, then the slice in `plan/editor-plan.md` and the decisions in `plan/adr/`.
2. When a slice is done, update `plan/STATUS.md` with what works and the exact next step.
3. A decision that changes an ADR gets a new ADR.

## Git
- **Never commit, push, tag or rewrite history without the user's explicit approval in the current
  turn.** Leave finished work in the working tree and ask.
- One meaningful commit per finished slice, not many small fixups.

## Never lose a design
A crash or a bad save loses a user's work. This outranks features.
- `unsafe_code = "forbid"`; no `unwrap`, `expect`, `panic`, `todo`, `unimplemented` or
  `unreachable` outside tests. Errors are typed `Result`s.
- Files are hostile: readers cap bytes, records, vertices, depth and expanded items; use `get()`,
  not `[i]`.
- **Saving loses nothing.** What a reader does not understand is kept and written back. What a
  writer cannot express is an error that names it.
- Every fix of a crash or a lost shape lands with a regression test.

## Non-negotiables
- **Everything is a command.** A layout changes only through `Editor::execute(id, json)` in
  `crates/lunarlayout-engine`: a dotted id under `layout.`, a JSON schema, tests. The canvas, the
  command line, LunarSchem, scripts and agents call the same commands, and none opens a dialog.
- **An agent's batch is one undo step**, and a batch that fails changes nothing.
- **Layers** (`cargo xtask layers`): L0 `lunarlayout` → L1 `lunarlayout-verify`, `lunarlayout-engine` →
  L2 `lunarlayout-egui` → apps. Only L2 and the apps use egui. No crate depends on `lunarschem-*`.
- **Web first-class:** everything below the apps compiles for `wasm32-unknown-unknown`, without
  threads, files, clocks or processes; the host supplies those.
- **Desktop, web and phone:** no essential action may need hover, right-click or a keyboard.
- **One program on every system.** macOS, Linux, Windows and the web behave the same, and a fix for one must
  not change the others. Keep a real difference in one small helper behind `cfg`. Take the `\\?\` prefix off
  paths from `canonicalize`, build paths with `join`, and compare them as `Path`. `plan/STATUS.md` names any
  system a change to paths, tool lookup or starting programs has not been checked on.
- **Host look:** the widget draws with the host's colours (`LayoutViewStyle`); `cargo xtask
  ui-components` fails on raw windows, areas and colours elsewhere.
- **Dependencies** must be GPL-3.0-or-later compatible.

## Code from other projects
Magic and KLayout may be read and ported. A ported file keeps the original copyright notice under
the SPDX line, and `ATTRIBUTION.md` gets a row. Never copy icons, artwork or text, and never copy
anything from commercial tools. Never name commercial EDA or CAD products anywhere, commit
messages included (`cargo xtask brand-check`).

## Style
- Files of about 150 to 650 lines, each with one job. Comments say why, in plain words.
- **Few, meaningful tests:** one protects user data, prevents a crash, guards a bug that happened, or
  checks the main behaviour of a feature. Never test colours, pixels or wording. Normally 3 to 6 per
  slice and 1 per bug fix, in the existing test file for the area.

## Checks before finishing
```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask layers && cargo xtask brand-check && cargo xtask ui-components && cargo xtask headers
cargo check --target wasm32-unknown-unknown -p lunarlayout -p lunarlayout-verify -p lunarlayout-engine -p lunarlayout-egui
```
