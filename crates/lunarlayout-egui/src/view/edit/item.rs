// SPDX-License-Identifier: GPL-3.0-or-later
//! The numbers of what is selected, to read and to type exactly.

use egui::{ComboBox, DragValue, Grid, PopupCloseBehavior, Response, RichText, TextEdit, Ui};
use lunarlayout::{
    ArraySpec, CellRef, DeviceSize, ItemId, LayerId, LayerStyle, Layout, PathEnds, Shape, ShapeKind,
};
use lunarlayout_engine::{Editor, shape_params};
use serde_json::{Value, json};

use super::super::LayoutViewState;
use super::bar::{layer_label, layer_list};
use super::shapes;
use crate::chrome::ControlSink;

/// The fields as they are being changed. They become a command when a field is left, so that one
/// change is one undo step.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Form {
    of: FormOf,
    numbers: Vec<f64>,
    text: String,
}

/// What the fields of a [`Form`] were filled from. Items of different cells have the same numbers, and
/// the PDK decides which fields there are.
#[derive(Debug, Clone, PartialEq)]
struct FormOf {
    edits: u64,
    cell: String,
    pdk: Option<&'static str>,
    item: ItemId,
}

impl FormOf {
    fn new(editor: &Editor, item: ItemId) -> Self {
        Self {
            edits: editor.edits(),
            cell: editor.cell().to_owned(),
            pdk: editor.tech().map(|t| t.name),
            item,
        }
    }
}

/// Whether the user is done with a field.
fn done(r: &Response) -> bool {
    r.drag_stopped() || r.lost_focus()
}

/// A whole number from one on.
fn count(ui: &mut Ui, label: &str, value: &mut f64) -> bool {
    ui.label(RichText::new(label).small());
    let field = DragValue::new(value).speed(0.1).range(1.0..=1e4);
    let r = ui.add(field.fixed_decimals(0));
    *value = value.round();
    ui.end_row();
    done(&r)
}

fn number(ui: &mut Ui, label: &str, value: &mut f64, step: f64, suffix: &str) -> bool {
    ui.label(RichText::new(label).small());
    let r = ui.add(
        DragValue::new(value)
            .speed(step)
            .max_decimals(4)
            .suffix(suffix),
    );
    ui.end_row();
    done(&r)
}

/// The selected item's layer, place and size as fields, what can be done with several, and below that
/// the tools for whole layers.
pub fn item_panel(
    ui: &mut Ui,
    editor: &Editor,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    sink: &mut dyn ControlSink,
) {
    let Some(cell) = editor.open_cell() else {
        return;
    };
    let mut ids = editor.selection().iter();
    let Some(&id) = ids.next() else {
        state.edit.form = None;
        shapes::layer_tools(ui, editor, styles, state, sink);
        return;
    };
    let shown = ui.scope(|ui| {
        if ids.next().is_some() {
            let title = format!("{} items", editor.selection().len());
            ui.label(RichText::new(title).strong());
            let shapes = editor
                .selection()
                .iter()
                .filter_map(|id| cell.shape(*id))
                .map(|s| s.layer);
            let mut layers: Vec<_> = shapes.collect();
            layers.sort_unstable();
            layers.dedup();
            let label = match layers.as_slice() {
                [] => return,
                [one] => label_of(editor.layout(), *one, styles),
                _ => "Several layers".to_owned(),
            };
            layer_field(ui, editor, styles, state, &label);
            return;
        }
        if let Some(shape) = cell.shape(id) {
            shape_fields(ui, editor, styles, state, shape);
        } else if let Some(r) = cell.cell_ref(id) {
            placement_fields(ui, editor, state, r);
        }
    });
    sink.register_rect("layout.item", shown.response.rect);
    shapes::selection_tools(ui, editor, styles, state, sink);
    shapes::layer_tools(ui, editor, styles, state, sink);
}

fn label_of(layout: &Layout, id: LayerId, styles: &[LayerStyle]) -> String {
    layout
        .layer(id)
        .map_or_else(String::new, |l| layer_label(l, styles))
}

fn layer_field(
    ui: &mut Ui,
    editor: &Editor,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    label: &str,
) {
    let combo = ComboBox::from_id_salt("layout.item_layer")
        .selected_text(label)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| layer_list(ui, editor, styles));
    if let Some(Some(key)) = combo.inner {
        state
            .edit
            .push("layout.edit.layer", json!({ "layer": key }));
    }
}

/// The fields kept from the last frame, or filled anew when the item or the layout changed.
fn form_for(
    state: &mut LayoutViewState,
    of: FormOf,
    fill: impl FnOnce() -> (Vec<f64>, String),
) -> Form {
    match state.edit.form.take() {
        Some(form) if form.of == of => form,
        _ => {
            let (numbers, text) = fill();
            Form { of, numbers, text }
        }
    }
}

fn shape_fields(
    ui: &mut Ui,
    editor: &Editor,
    styles: &[LayerStyle],
    state: &mut LayoutViewState,
    shape: &Shape,
) {
    let dbu = editor.layout().dbu_um;
    let step = f64::from(editor.grid()) * dbu;
    let um = |v: i32| f64::from(v) * dbu;
    let title = match &shape.kind {
        ShapeKind::Rect(..) => "Box",
        ShapeKind::Polygon(_) => "Polygon",
        ShapeKind::Path { .. } => "Path",
        ShapeKind::Text { .. } => "Label",
    };
    ui.label(RichText::new(title).strong());
    let label = label_of(editor.layout(), shape.layer, styles);
    layer_field(ui, editor, styles, state, &label);
    let mut form = form_for(state, FormOf::new(editor, shape.id), || match &shape.kind {
        ShapeKind::Rect(a, b) => (
            vec![um(a.x), um(a.y), um(b.x) - um(a.x), um(b.y) - um(a.y)],
            String::new(),
        ),
        ShapeKind::Path { width, .. } => (vec![um(*width)], String::new()),
        ShapeKind::Text { at, text } => (vec![um(at.x), um(at.y)], text.clone()),
        ShapeKind::Polygon(_) => (Vec::new(), String::new()),
    });
    let mut left = false;
    let mut new: Option<Value> = None;
    Grid::new("layout.item_fields")
        .num_columns(2)
        .show(ui, |ui| match (&shape.kind, form.numbers.as_mut_slice()) {
            (ShapeKind::Rect(..), [x, y, w, h]) => {
                left |= number(ui, "Left", x, step, " um");
                left |= number(ui, "Bottom", y, step, " um");
                left |= number(ui, "Width", w, step, " um");
                left |= number(ui, "Height", h, step, " um");
                new = Some(json!({ "rect": [*x, *y, *x + *w, *y + *h] }));
            }
            (ShapeKind::Path { points, ends, .. }, [width]) => {
                left |= number(ui, "Width", width, step, " um");
                let mut ends = *ends;
                ui.label(RichText::new("Ends").small());
                ui.horizontal(|ui| {
                    for (kind, name) in [
                        (PathEnds::Flush, "Flush"),
                        (PathEnds::Square, "Square"),
                        (PathEnds::Round, "Round"),
                    ] {
                        let r = ui.selectable_value(&mut ends, kind, RichText::new(name).small());
                        left |= r.changed();
                    }
                });
                ui.end_row();
                let kind = ShapeKind::Path {
                    points: points.clone(),
                    width: 0,
                    ends,
                };
                let (key, mut path) = shape_params(&kind, dbu);
                if let Some(path) = path.as_object_mut() {
                    path.insert("width".to_owned(), json!(*width));
                }
                new = Some(json!({ key: path }));
            }
            (ShapeKind::Text { .. }, [x, y]) => {
                ui.label(RichText::new("Text").small());
                let r = ui.add(TextEdit::singleline(&mut form.text).desired_width(120.0));
                left |= r.lost_focus();
                ui.end_row();
                left |= number(ui, "X", x, step, " um");
                left |= number(ui, "Y", y, step, " um");
                new = Some(json!({ "text": { "at": [*x, *y], "text": form.text } }));
            }
            (ShapeKind::Polygon(points), _) => {
                ui.label(RichText::new("Corners").small());
                ui.label(RichText::new(points.len().to_string()).small());
                ui.end_row();
            }
            _ => {}
        });
    // Leaving a field without a change gives the shape it already has, which is no edit.
    if left && let Some(mut params) = new {
        if let Some(p) = params.as_object_mut() {
            p.insert("id".to_owned(), json!(shape.id.0));
        }
        state.edit.push_first("layout.shape.set", params);
    } else {
        state.edit.form = Some(form);
    }
}

fn placement_fields(ui: &mut Ui, editor: &Editor, state: &mut LayoutViewState, r: &CellRef) {
    let dbu = editor.layout().dbu_um;
    let step = f64::from(editor.grid()) * dbu;
    ui.label(RichText::new("Cell").strong());
    ui.horizontal(|ui| {
        ui.label(RichText::new(&r.cell).small());
        if editor.layout().cell(&r.cell).is_some()
            && ui
                .small_button("Open")
                .on_hover_text("Edit this cell (or double-click it)")
                .clicked()
        {
            state.descend(editor, r, None);
        }
    });
    let device = editor
        .tech()
        .and_then(|pdk| DeviceSize::read(&r.cell).filter(|d| pdk.draws(&d.model)));
    let mut form = form_for(state, FormOf::new(editor, r.id), || {
        let steps = [r.array.col_step, r.array.row_step];
        let mut numbers = vec![
            r.transform.c * dbu,
            r.transform.f * dbu,
            f64::from(r.array.cols),
            f64::from(r.array.rows),
        ];
        numbers.extend(steps.iter().flat_map(|s| [s.0 * dbu, s.1 * dbu]));
        // A single row or column has no step to the next one yet; side by side is the usual first wish.
        let one = CellRef {
            array: ArraySpec::single(),
            ..r.clone()
        };
        let size = editor.hierarchy().ref_bbox(editor.layout(), &one);
        for (count, at, step) in [
            (r.array.cols, 4, size.map(|b| [b.width() * dbu, 0.0])),
            (r.array.rows, 6, size.map(|b| [0.0, b.height() * dbu])),
        ] {
            let slots = numbers.get_mut(at..at + 2);
            if let (1, Some(step), Some(slots)) = (count, step, slots) {
                slots.copy_from_slice(&step);
            }
        }
        numbers.resize(8, 0.0);
        if let Some(d) = &device {
            let sizes = [d.width, d.length].map(|nm| f64::from(nm) / 1e3);
            numbers.extend(sizes);
            numbers.push(f64::from(d.fingers.unwrap_or(1)));
        }
        (numbers, String::new())
    });
    let mut left = false;
    let mut new = None;
    let mut resized = None;
    Grid::new("layout.item_fields")
        .num_columns(2)
        .show(ui, |ui| {
            let Some((place, sizes)) = form.numbers.split_at_mut_checked(8) else {
                return;
            };
            let [x, y, cols, rows, col_x, col_y, row_x, row_y] = place else {
                return;
            };
            if let ([w, l, gates], Some(device)) = (sizes, &device) {
                let mut left = number(ui, "Width", w, step, " um");
                left |= number(ui, "Length", l, step, " um");
                if device.fingers.is_some() {
                    left |= count(ui, "Gates", gates);
                }
                if left {
                    resized =
                        Some(json!({ "id": r.id.0, "width": *w, "length": *l, "fingers": *gates }));
                }
            }
            left |= number(ui, "X", x, step, " um");
            left |= number(ui, "Y", y, step, " um");
            left |= count(ui, "Columns", cols);
            left |= count(ui, "Rows", rows);
            let mut pair = |ui: &mut Ui, label: &str, a: &mut f64, b: &mut f64| {
                ui.label(RichText::new(label).small());
                ui.horizontal(|ui| {
                    for v in [a, b] {
                        left |= done(&ui.add(DragValue::new(v).speed(step).max_decimals(4)));
                    }
                });
                ui.end_row();
            };
            if *cols > 1.0 {
                pair(ui, "Column step", col_x, col_y);
            }
            if *rows > 1.0 {
                pair(ui, "Row step", row_x, row_y);
            }
            new = Some(json!({
                "id": r.id.0,
                "at": [*x, *y],
                "cols": *cols,
                "rows": *rows,
                "col_step": [*col_x, *col_y],
                "row_step": [*row_x, *row_y],
            }));
        });
    if let Some(params) = resized {
        state.edit.push_first("layout.device.set", params);
    } else if left && let Some(params) = new {
        state.edit.push_first("layout.instance.set", params);
    } else {
        state.edit.form = Some(form);
    }
}
