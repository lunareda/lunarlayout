// SPDX-License-Identifier: GPL-3.0-or-later
//! The outside tools: starting them and reading what they report.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod group;
pub mod host;
#[cfg(not(target_arch = "wasm32"))]
pub mod lookup;
pub(crate) mod lvsdb;
pub(crate) mod magic;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
pub mod netgen;
