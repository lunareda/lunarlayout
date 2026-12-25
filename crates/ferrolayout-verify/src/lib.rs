// SPDX-License-Identifier: GPL-3.0-or-later
//! Physical verification with the open-source layout tools.
//!
//! This crate prepares the runs of Magic, KLayout and Netgen and reads their reports. Starting the
//! programs sits behind the [`ToolHost`] trait, so everything else also compiles for the browser.
//!
//! The tools fail quietly: Magic finds "no errors" in a cell that does not exist, and Netgen prints
//! "Circuits match uniquely." above a list of wrong device sizes. Every run here therefore has three
//! outcomes, and anything that is not a complete, understood report is "did not finish".
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use thiserror::Error;

// The folders are private; every module keeps its public path through these re-exports.
mod checks;
mod inputs;
mod tools;

pub use checks::{drc, lvs, pex};
pub use inputs::{choose, files, library, pdk};
#[cfg(not(target_arch = "wasm32"))]
use tools::group;
pub use tools::{host, netgen};
#[cfg(not(target_arch = "wasm32"))]
pub use tools::{lookup, native};
use tools::{lvsdb, magic};

pub use choose::{OpenedLayout, PdkChoice, open_layout, with_pdk};
pub use drc::{DrcOptions, DrcReport, DrcRule, DrcStatus, run_klayout_drc, run_magic_drc};
pub use files::{LayoutSource, load_layout, load_layout_with};
pub use host::{
    DEFAULT_TIMEOUT_MS, FileStamp, MAX_TIMEOUT_MS, RUN_DIR, Tool, ToolHost, ToolOutput, ToolRequest,
};
pub use library::CellLibraries;
#[cfg(not(target_arch = "wasm32"))]
pub use lookup::SystemLookup;
pub use lvs::{
    LvsOptions, LvsReport, LvsStatus, MAX_NETLIST, SchematicNetlist, SideCounts, run_klayout_lvs,
    run_lvs,
};
#[cfg(not(target_arch = "wasm32"))]
pub use native::{NativeToolHost, ToolLookup};
pub use netgen::{Difference, DifferenceKind};
pub use pdk::{Pdk, find_pdk};
pub use pex::{PexOptions, PexReport, has_subckt, placed_subckts, run_pex, splice_extracted};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VerifyError {
    #[error("cannot read `{path}`: {reason}")]
    File { path: String, reason: String },
    #[error(transparent)]
    Layout(#[from] ferrolayout::LayoutError),
    #[error("{0}")]
    ToolMissing(String),
    #[error("{tool} reached the time limit of {seconds} s and was stopped")]
    Timeout { tool: String, seconds: u64 },
    /// Someone asked for the run to end; the payload names the tool.
    #[error("{0} was stopped before it finished")]
    Stopped(String),
    #[error("{0}")]
    Failed(String),
    #[error("invalid request: {0}")]
    Invalid(String),
    /// More than one installed PDK suits the layout. A host can offer these names.
    #[error("which PDK? more than one suits the layout; name the one it is drawn for: {}", .0.join(", "))]
    WhichPdk(Vec<String>),
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
}
