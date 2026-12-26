// SPDX-License-Identifier: GPL-3.0-or-later
//! Copy and paste, through the clipboard of the system: between cells, layouts, windows and programs.
//!
//! What was copied last is also kept in the egui context, which the views of a program share. The Paste
//! button takes it from there, since a program may read the clipboard only when the user presses the keys.

use std::sync::Arc;

use egui::{Context, Event, Id, Ui};
use lunarlayout::BBox;
use lunarlayout_engine::{Clip, Editor};
use serde_json::{Value, json};

use super::super::LayoutViewState;
use super::{EditTool, Placing};

/// What was copied, and the open layout it is from.
#[derive(Debug, Clone)]
struct Kept {
    text: Arc<str>,
    from: u64,
}

/// What the next click pastes.
#[derive(Debug, Clone)]
pub(super) struct Pasting {
    text: Arc<str>,
    box_um: [f64; 4],
    same_layout: bool,
    pub turned: Placing,
}

fn kept(ctx: &Context) -> Option<Kept> {
    ctx.data(|d| d.get_temp(Id::new("lunarlayout.clip")))
}

/// Whether there is something for [`LayoutViewState::paste_kept`].
pub(super) fn can_paste(ctx: &Context) -> bool {
    kept(ctx).is_some()
}

impl Pasting {
    /// The box of what is pasted around the pointer, before it is turned, in units of the layout.
    pub(super) fn outline(&self, dbu_um: f64) -> BBox {
        let [x0, y0, x1, y1] = self.box_um.map(|v| v / dbu_um);
        BBox { x0, y0, x1, y1 }
    }
}

impl LayoutViewState {
    /// Copy the selection. Whether that worked.
    pub(super) fn copy(&mut self, ctx: &Context, editor: &Editor) -> bool {
        match editor.clip() {
            Ok(text) => {
                let text: Arc<str> = text.into();
                ctx.copy_text(text.to_string());
                let from = editor.id();
                ctx.data_mut(|d| d.insert_temp(Id::new("lunarlayout.clip"), Kept { text, from }));
                true
            }
            Err(e) => {
                self.edit.notice = Some(e.to_string());
                false
            }
        }
    }

    pub(super) fn paste_kept(&mut self, ctx: &Context, editor: &Editor) {
        if let Some(kept) = kept(ctx) {
            self.paste(ctx, editor, &kept.text);
        }
    }

    /// Take `text` in hand, to be put down with a click.
    fn paste(&mut self, ctx: &Context, editor: &Editor, text: &str) {
        let same_layout = kept(ctx).is_some_and(|k| *k.text == *text && k.from == editor.id());
        match Clip::read(text) {
            Ok(clip) => {
                self.set_edit_tool(EditTool::Paste);
                self.edit.pasting = Some(Pasting {
                    text: text.into(),
                    box_um: clip.box_um,
                    same_layout,
                    turned: Placing::default(),
                });
            }
            Err(_) if !Clip::is_one(text) => {
                self.edit.notice =
                    Some("Copy something in a layout first, then paste it here".to_owned());
            }
            Err(e) => self.edit.notice = Some(e.to_string()),
        }
    }

    /// Follow the clipboard's keys, which egui reports as events of their own.
    pub(super) fn follow_clipboard(&mut self, ui: &Ui, editor: &Editor) {
        let events = ui.input_mut(|i| {
            let mine = |e: &Event| matches!(e, Event::Copy | Event::Cut | Event::Paste(_));
            let (mine, rest) = std::mem::take(&mut i.events).into_iter().partition(mine);
            i.events = rest;
            mine
        });
        for event in events {
            let any = !editor.selection().is_empty();
            match event {
                Event::Copy if any => {
                    self.copy(ui.ctx(), editor);
                }
                Event::Cut if any && self.copy(ui.ctx(), editor) => {
                    self.edit.push("layout.edit.delete", Value::Null);
                }
                Event::Paste(text) => self.paste(ui.ctx(), editor, &text),
                _ => {}
            }
        }
    }

    /// Put down what is in hand at `at`, in database units.
    pub(super) fn paste_at(&mut self, at: (f64, f64), dbu_um: f64) {
        let Some(pasting) = self.edit.pasting.take() else {
            return;
        };
        let mut params = json!({
            "clip": &*pasting.text,
            "at": [at.0 * dbu_um, at.1 * dbu_um],
            "angle": f64::from(pasting.turned.turns % 4) * 90.0,
            "same_layout": pasting.same_layout,
        });
        if pasting.turned.mirror {
            params["mirror"] = json!("y");
        }
        self.edit.push("layout.clip.paste", params);
        // Usually it is wanted once, and then moved.
        self.edit.tool = EditTool::Select;
    }
}
