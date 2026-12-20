# FerroLayout Engineering Rules

- **License**: GPL-3.0-or-later. Every `.rs` file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`.
- **Safety**: `unsafe_code = "forbid"`, no `unwrap`, `expect`, `panic`, `todo`, or `unimplemented` in production code.
- **Hostile inputs**: All readers cap bytes, records, polygon vertices, hierarchy depth, and expanded items; malformed files return typed errors and never crash.
- **Layering**: `ferrolayout` has zero UI dependencies and is `wasm32`-clean. `ferrolayout-egui` depends only on `egui` and `ferrolayout` and is `wasm32`-clean.
- **Brand check**: Never reference commercial EDA/CAD product names in code, comments, docs, or commit messages. Run `cargo xtask brand-check`.
- **Verification before committing**:
  ```bash
  cargo fmt --all --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  cargo xtask layers && cargo xtask brand-check && cargo xtask ui-components && cargo xtask headers
  cargo check --target wasm32-unknown-unknown -p ferrolayout -p ferrolayout-egui
  ```
