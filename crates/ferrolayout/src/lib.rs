// SPDX-License-Identifier: GPL-3.0-or-later
//! Chip layouts: reading and writing their files, what they contain and where, and how to draw it.
//!
//! Like the FerroSignal crates did before they moved out, this crate sits at layer `L0` with no `ferroschem-*` or UI
//! dependency, so it can move to a repository of its own. It never touches the file system:
//! callers pass bytes in, which also keeps it usable in the browser.
//!
//! ### Module layout
//! - [`model`]: [`Layout`], [`Cell`], [`Shape`], [`CellRef`], [`Transform`].
//! - [`edit`]: changing a layout: adding, finding and removing cells, shapes and placements.
//! - [`import`]: copying a cell with all it uses from one layout into another.
//! - [`library`]: cells from other files, and the [`CellFiles`] a host reads them with.
//! - [`gds`]: the GDSII stream reader ([`parse_gds`]), also of single cells ([`GdsLibrary`]); [`write_gds`]
//!   is the writer.
//! - [`mag`]: the Magic `.mag` reader ([`parse_mag`], [`load_mag`]).
//! - [`lefdef`]: the LEF and DEF reader for blocks from place and route ([`parse_lef`], [`parse_def`]).
//! - [`lyrdb`]: KLayout marker databases ([`parse_lyrdb`]).
//! - [`lyp`]: KLayout layer properties, for layer names and colours ([`parse_lyp`]).
//! - [`hier`]: bounding boxes and flat shape counts over the cell hierarchy.
//! - [`display`]: the bounded, culled list of shapes to draw ([`build_display`]).
//! - [`render`]: SVG and PNG output.
//! - [`net`], [`devices`], [`section`]: tracing a net, finding transistor gates, and cutting a
//!   cross-section, all over a [`DisplayList`].
//! - [`names`]: nets and instances by name, in a block whose file names them.
//! - [`region`]: union, cut and intersection of areas, and growing them.
//! - [`drc`]: width, spacing, area and enclosure checked while drawing.
//! - [`circuit`]: the nets and devices of a cell, and which of a netlist they are.
//! - [`tech`]: what each layer is ([`TechMap`]): role, stack height, and what joins what.
//!
//! Every file is treated as hostile: sizes and counts are checked, hierarchies are walked without
//! recursion, and reference loops are reported instead of followed.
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
pub mod circuit;
pub mod compare;
pub mod drc;
pub mod edit;
mod gdsii;
pub mod import;
pub mod library;
pub mod model;
mod readers;
pub mod region;
pub mod tech;
mod view;
mod writers;

use readers::xml;
pub use readers::{gds, lefdef, lyp, lyrdb, mag};
use view::geom;
pub use view::{devices, display, hier, markers, names, net, path, query, render, section};

pub use compare::{CellChange, changed_cells};
pub use devices::{Gate, Gates, find_gates};
pub use display::{DisplayItem, DisplayList, DisplayOptions, build_display, build_surroundings};
pub use gds::{GdsLibrary, MAX_GDS_BYTES, parse_gds};
pub use gdsii::Extras;
pub use hier::{ChildSummary, Hierarchy, LayerCount};
pub use import::Imported;
pub use lefdef::{LefLibrary, needed_macros, net_name, parse_def, parse_lef};
pub use library::{CellFile, CellFiles, CellTree, Libraries, ListedCell, find_cells};
pub use lyp::{LayerStyle, StipplePattern, parse_lyp};
pub use lyrdb::{Marker, MarkerDb, MarkerShape, parse_lyrdb};
pub use mag::{MagCell, load_mag, parse_mag};
pub use markers::{PlacedMarkers, place_markers};
pub use model::{
    ArraySpec, BBox, Cell, CellRef, ItemId, Layer, LayerId, Layout, PathEnds, Point, Shape,
    ShapeKind, Step, Transform,
};
pub use names::{NamesAt, find_names, names_at};
pub use net::{NetTrace, conductor_at, trace_net};
pub use path::path_outline;
pub use query::{HitResult, SpatialIndex, hit_test_display, shape_covers, snap_display};
pub use render::{LayerLook, RenderOptions, layer_looks, render_png, render_svg};
pub use section::{SectionBar, cross_section};
pub use tech::builtin::Profile;
pub use tech::generated::DeviceSize;
pub use tech::passives::{Capacitor, Resistor};
pub use tech::rules::{Overlap, ViaRule, WireRule};
pub use tech::transistors::{Tie, Transistor};
pub use tech::{Doping, LayerRole, LayerTech, TechMap};
pub use writers::{WriteOptions, check_change, gzip, write_gds};

/// Why a layout file could not be read or drawn.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LayoutError {
    /// The bytes do not follow the format; `offset` is a byte (GDSII) or line (text) position.
    #[error("{format}: {message} (at {offset})")]
    Malformed {
        format: &'static str,
        offset: usize,
        message: String,
    },
    #[error("layout limit exceeded: {0}")]
    LimitExceeded(String),
    #[error("{0}")]
    NotFound(String),
    /// Something the file format cannot hold, or an edit that makes no sense.
    #[error("{0}")]
    Invalid(String),
    #[error("render error: {0}")]
    Render(String),
}
