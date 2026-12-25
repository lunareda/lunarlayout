// SPDX-License-Identifier: GPL-3.0-or-later
//! What the app asks before unsaved work could be lost.

use std::path::PathBuf;

use egui::RichText;

use super::FerroLayoutApp;
use crate::document::Document;
use crate::recovery::Left;

/// What to do once unsaved work is dealt with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Next {
    /// With the layers and rules of this PDK.
    New(Option<&'static str>),
    /// Open this file, or ask for one.
    Open(Option<PathBuf>),
    Recover(Left),
    Quit,
}

/// A question on the screen; the rest of the window waits for the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ask {
    /// The layout has unsaved work in the way of `Next`.
    Unsaved(Next),
    /// The file changed on disk since it was read. Saving goes on to `Next`, if there is one.
    Overwrite(Option<Next>),
    /// There is a file of the name that saving gave this one. Saving goes on to `Next`.
    Replace(PathBuf, Option<Next>),
}

impl FerroLayoutApp {
    /// Ask what is waiting for an answer, and act on it.
    pub(super) fn questions(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.ask.clone() else {
            return;
        };
        let name = self.doc.as_ref().map(Document::name).unwrap_or_default();
        let (title, text, yes, no) = match &ask {
            Ask::Unsaved(_) => (
                format!("Save the changes to {name}?"),
                "They are lost if you do not save them.",
                "Save",
                Some("Don't Save"),
            ),
            Ask::Overwrite(_) => (
                format!("{name} was changed by another program"),
                "Saving replaces those changes with this layout.",
                "Replace",
                Some("Save As..."),
            ),
            Ask::Replace(path, _) => (
                format!(
                    "{} is there already",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ),
                "Saving replaces it with this layout.",
                "Replace",
                Some("Save As..."),
            ),
        };
        let answer = egui::Modal::new("ferrolayout_question".into()).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new(title).strong());
            ui.label(text);
            ui.add_space(8.0);
            let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
            let is_destructive_yes = !matches!(ask, Ask::Unsaved(_));
            ui.horizontal(|ui| {
                if is_destructive_yes {
                    let no = no.is_some_and(|no| ui.button(no).clicked());
                    let yes = ui
                        .button(RichText::new(yes).color(ui.visuals().error_fg_color))
                        .clicked();
                    let cancel = ui.button("Cancel").clicked();
                    (yes, no, cancel)
                } else {
                    let yes = ui.button(RichText::new(yes).strong()).clicked() || enter;
                    let no = no.is_some_and(|no| ui.button(no).clicked());
                    let cancel = ui.button("Cancel").clicked();
                    (yes, no, cancel)
                }
            })
            .inner
        });
        let (yes, no, cancel) = answer.inner;
        if !(yes || no || cancel || answer.should_close()) {
            return;
        }
        self.ask = None;
        match ask {
            Ask::Unsaved(next) if yes => self.save(ctx, false, false, Some(next)),
            Ask::Unsaved(next) if no => self.go_on(ctx, next),
            Ask::Overwrite(next) if yes => self.save(ctx, false, true, next),
            Ask::Replace(path, next) if yes => self.save_to(ctx, &path, next),
            Ask::Overwrite(next) | Ask::Replace(_, next) if no => {
                self.save(ctx, true, false, next);
            }
            _ => {}
        }
    }

    /// Offer work that an earlier run did not save.
    pub(super) fn offer_left(&mut self, ctx: &egui::Context) {
        let Some(left) = self.left.first().cloned() else {
            return;
        };
        egui::TopBottomPanel::top("ferrolayout_left").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let of = left
                    .original
                    .as_deref()
                    .and_then(std::path::Path::file_name)
                    .map_or_else(
                        || "a new layout".to_owned(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                ui.label(format!("FerroLayout closed with unsaved changes to {of}."));
                if ui.button("Recover").clicked() {
                    self.request(ctx, Next::Recover(left.clone()));
                }
                if ui.button("Discard").clicked() {
                    left.discard();
                    self.left.retain(|l| *l != left);
                }
            });
        });
    }
}
