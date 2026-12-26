// SPDX-License-Identifier: GPL-3.0-or-later
//! The Mac system menu bar. It takes the place of the window library's own menu, whose Quit ends
//! the app at once: here Quit and Cmd+Q go through the app, which asks about unsaved work first.

use std::sync::mpsc::{Receiver, channel};

use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

const QUIT: &str = "app.quit";

pub struct MacMenu {
    /// Taken down when dropped.
    _menu: Menu,
    chosen: Receiver<String>,
}

impl MacMenu {
    /// Put the menu in the system menu bar. Call once the app is running.
    pub fn install(ctx: &egui::Context) -> Result<Self, muda::Error> {
        let quit_key = Accelerator::new(Some(Modifiers::META), Code::KeyQ);
        let app = Submenu::with_items(
            "LunarLayout",
            true,
            &[
                &PredefinedMenuItem::about(Some("About LunarLayout"), None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::services(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &PredefinedMenuItem::separator(),
                &MenuItem::with_id(QUIT, "Quit LunarLayout", true, Some(quit_key)),
            ],
        )?;
        let menu = Menu::with_items(&[&app])?;
        let (send, chosen) = channel();
        let wake = ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let _ = send.send(event.id.0);
            wake.request_repaint();
        }));
        menu.init_for_nsapp();
        Ok(Self {
            _menu: menu,
            chosen,
        })
    }

    /// Whether Quit was chosen since the last call.
    pub fn quit_chosen(&self) -> bool {
        self.chosen.try_iter().any(|id| id == QUIT)
    }
}
