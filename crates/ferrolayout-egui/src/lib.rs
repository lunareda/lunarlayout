// SPDX-License-Identifier: GPL-3.0-or-later
//! An egui widget that shows and edits a chip layout, with the markers of a design rule check
//! drawn over it.
//!
//! Like the FerroSignal viewer widget, this crate knows nothing of FerroSchem: it depends only on
//! egui and the layout crates below it, and takes its chrome colours from the host.
//!
//! ### Use
//! Keep a [`LayoutViewState`] per view and draw a [`LayoutView`] each frame:
//!
//! ```ignore
//! let shown = LayoutView::new(&layout, &hierarchy, "top")
//!     .styles(&styles)
//!     .markers(&markers)
//!     .show(ui, &mut state);
//! ```
//!
//! To edit, draw [`LayoutView::editing`] with an [`Editor`](ferrolayout_engine::Editor) and run the
//! commands of the response on it. [`edit_tools`] and [`item_panel`] are the controls beside it.
//!
//! Drag to pan, scroll to zoom about the pointer, right-drag (or Shift+drag) to box-zoom,
//! double-click or press `F` to see the whole cell. [`LayoutViewState::zoom_to_um`] shows one
//! place, such as a violation.
//!
//! ### Module layout
//! - [`chrome`]: host-widget boundary (`LayoutViewStyle`, `ControlSink`, `LayoutEvent`).
//! - [`view`]: the widget, its state, input handling, and what it reports.
//! - [`overlay`]: adaptive micrometre grid, origin axes, scale bar, and box-zoom marquee.
//! - [`tess`]: polygons into triangles, kept between frames.
//! - [`stipple`]: repeating 8x8 stipple textures and layer swatches.
//! - [`layers`]: a searchable list of layers with stipple swatches, hide-empty, and solo controls.
//! - [`hierarchy`]: a searchable cell hierarchy tree browser.
//! - [`schematic`]: the nets and devices of the schematic beside the layout, to find and place.
//! - [`ruler`]: interactive point-to-point distance rulers with vertex/edge snapping.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod chrome;
pub mod controls;
pub mod hierarchy;
pub mod layers;
pub mod look;
pub mod overlay;
pub mod ruler;
pub mod schematic;
pub mod stipple;
pub mod tess;
pub mod view;

pub use chrome::{
    ControlSink, LayoutDragAction, LayoutEvent, LayoutNavigation, LayoutViewStyle, NoopControlSink,
};
pub use controls::{Tool, view_tools};
pub use hierarchy::{HierarchyPanelState, cell_tree};
pub use layers::{LayerPanelState, layer_list, layer_list_with_counts};
pub use look::DisplayMode;
pub use ruler::{Ruler, RulerState};
pub use schematic::{place_devices, schematic_list, update_devices};
pub use stipple::StippleAtlas;
pub use view::{
    AnalysisState, Angles, CellAnswer, CellAsk, Click, CrossProbe, DifferencePlace, Differences,
    EditState, EditTool, LayoutCommand, LayoutView, LayoutViewResponse, LayoutViewState, LiveDrc,
    Mark, Object, Placing, SectionState, ViaChoice, cell_tools, edit_tools, item_panel,
};
