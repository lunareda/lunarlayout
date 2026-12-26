// SPDX-License-Identifier: GPL-3.0-or-later
//! Choosing a cell for the [`EditTool::Place`](super::EditTool::Place) tool: one of the layout, of the
//! libraries of its PDK, or of another file.
//!
//! The view reads no files. It asks for what it needs in [`LayoutViewResponse::asks`], and the host
//! answers with [`LayoutViewState::answer_cells`]:
//!
//! - [`CellAsk::PickFile`]: let the user pick a GDSII file, and say which with
//!   [`LayoutViewState::pick_cell_file`].
//! - The others: [`CellAsk::answer`], on another thread where there is one, as a big library takes a
//!   moment.
//!
//! [`LayoutViewResponse::asks`]: super::super::LayoutViewResponse::asks

use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{
    Button, Id, PopupCloseBehavior, RichText, Spinner, TextEdit, TextFormat, TextStyle,
    TextWrapMode, Ui,
};
use lunarlayout::{BBox, CellFile, CellFiles, CellTree, Hierarchy, Layout, Libraries, find_cells};
use lunarlayout_engine::Editor;
use serde_json::{Value, json};

use super::super::LayoutViewState;
use super::EditState;
use crate::chrome::ControlSink;
use crate::controls::wrapped_list;
use crate::schematic::{PLACE, UPDATE, devices_placed, devices_updated};

/// Most cells shown of each part of the list; the filter finds the rest.
const MAX_LISTED: usize = 200;
/// Width of the list, where the window has room for it.
const LIST_WIDTH: f32 = 420.0;
const LIST_HEIGHT: f32 = 340.0;

/// Something the view needs from a file. `pdk` is the PDK of the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellAsk {
    PickFile,
    Libraries {
        pdk: String,
    },
    File {
        pdk: Option<String>,
        from: String,
    },
    Cell {
        pdk: Option<String>,
        from: String,
        cell: String,
    },
}

/// What came of a [`CellAsk`], or why it failed, in words for the user.
#[derive(Debug, Clone)]
pub enum CellAnswer {
    Libraries {
        pdk: String,
        found: Result<Arc<Libraries>, String>,
    },
    File {
        from: String,
        found: Result<Arc<CellFile>, String>,
    },
    Cell {
        from: String,
        cell: String,
        found: Result<Arc<CellTree>, String>,
    },
}

impl CellAsk {
    /// Read what is asked for. `None` for [`Self::PickFile`], which is for the user.
    #[must_use]
    pub fn answer(self, files: &dyn CellFiles) -> Option<CellAnswer> {
        Some(match self {
            Self::PickFile => return None,
            Self::Libraries { pdk } => CellAnswer::Libraries {
                found: files.libraries(&pdk).map_err(|e| e.to_string()),
                pdk,
            },
            Self::File { pdk, from } => CellAnswer::File {
                found: files.file(pdk.as_deref(), &from).map_err(|e| e.to_string()),
                from,
            },
            Self::Cell { pdk, from, cell } => CellAnswer::Cell {
                found: files
                    .cell(pdk.as_deref(), &from, &cell)
                    .map_err(|e| e.to_string()),
                from,
                cell,
            },
        })
    }

    /// The answer when nothing can be read, for this reason. `None` for [`Self::PickFile`].
    #[must_use]
    pub fn refuse(self, why: &str) -> Option<CellAnswer> {
        let why = why.to_owned();
        Some(match self {
            Self::PickFile => return None,
            Self::Libraries { pdk } => CellAnswer::Libraries {
                pdk,
                found: Err(why),
            },
            Self::File { from, .. } => CellAnswer::File {
                from,
                found: Err(why),
            },
            Self::Cell { from, cell, .. } => CellAnswer::Cell {
                from,
                cell,
                found: Err(why),
            },
        })
    }
}

/// Something that is being read, or what came of it.
#[derive(Debug, Clone)]
enum Read<T> {
    Waiting,
    Done(Result<T, String>),
}

/// The cell of another file that is about to be placed.
#[derive(Debug, Clone)]
struct Chosen {
    from: String,
    cell: String,
    /// The cell, and its size in its own units.
    tree: Read<(Arc<CellTree>, Option<BBox>)>,
}

/// One line of the list.
#[derive(Debug, Clone)]
struct Line {
    from: String,
    cell: String,
}

/// The lines for one filter text, kept as long as it and the files stay the same.
#[derive(Debug, Clone, Default)]
struct Found {
    query: String,
    lines: Vec<Line>,
    count: usize,
}

/// What the list of cells knows of other files.
#[derive(Debug, Clone, Default)]
pub(super) struct Library {
    filter: String,
    /// The libraries of a PDK, by its name.
    libraries: Option<(String, Read<Arc<Libraries>>)>,
    /// Files the user picked, the newest first.
    files: Vec<(String, Read<Arc<CellFile>>)>,
    found: Option<[Found; 2]>,
    chosen: Option<Chosen>,
    /// The user wants the cell although it is drawn for another PDK.
    other_pdk: bool,
    /// Open the list in the next frame.
    open_list: bool,
    placing: Option<Placing>,
    asks: Vec<CellAsk>,
}

/// The devices of a schematic are to be placed, as soon as the cells for them were read.
#[derive(Debug, Clone)]
struct Placing {
    /// The command to run then.
    command: &'static str,
    /// What the command gets.
    params: Value,
    /// The cell they were asked for.
    cell: String,
    /// Cells still waited for, once it is known which.
    cells: Option<Vec<(String, String)>>,
}

/// What was picked in the list.
enum Pick {
    Own(String),
    Other(Line),
    Again,
}

fn pdk_of(editor: &Editor) -> Option<String> {
    editor.tech().map(|p| p.name.to_owned())
}

/// The last part of a path; the name of a library is all of it.
fn short(from: &str) -> &str {
    let is_path = from.rsplit_once('.').is_some();
    match from.rsplit_once(['/', '\\']) {
        Some((_, name)) if is_path => name,
        _ => from,
    }
}

impl Library {
    /// The files stay for the next layout; the cell in hand was for the old one.
    pub(super) fn for_another_layout(&self) -> Self {
        Self {
            libraries: self.libraries.clone(),
            files: self.files.clone(),
            asks: self.asks.clone(),
            ..Self::default()
        }
    }

    pub(super) fn take_asks(&mut self) -> Vec<CellAsk> {
        std::mem::take(&mut self.asks)
    }

    /// Ask for the libraries of the layout's PDK, unless that was done.
    fn follow_pdk(&mut self, editor: &Editor) {
        let Some(pdk) = pdk_of(editor) else {
            return;
        };
        if self.libraries.as_ref().is_none_or(|(of, _)| *of != pdk) {
            self.found = None;
            self.libraries = Some((pdk.clone(), Read::Waiting));
            self.asks.push(CellAsk::Libraries { pdk });
        }
    }

    fn choose(&mut self, line: Line, pdk: Option<String>) {
        self.asks.push(CellAsk::Cell {
            pdk,
            from: line.from.clone(),
            cell: line.cell.clone(),
        });
        self.other_pdk = false;
        self.chosen = Some(Chosen {
            from: line.from,
            cell: line.cell,
            tree: Read::Waiting,
        });
    }

    /// The PDK the chosen cell is drawn for, when it is not that of the layout.
    fn foreign(&self, editor: &Editor) -> Option<&'static str> {
        let Read::Done(Ok((tree, _))) = &self.chosen.as_ref()?.tree else {
            return None;
        };
        let (theirs, ours) = (tree.pdk?, editor.tech()?);
        (theirs.name != ours.name).then_some(theirs.name)
    }

    /// The outline of the cell in hand, in units of `layout`.
    fn outline(&self, layout: &Layout) -> Option<BBox> {
        let Read::Done(Ok((tree, size))) = &self.chosen.as_ref()?.tree else {
            return None;
        };
        let scale = tree.layout.dbu_um / layout.dbu_um;
        size.map(|b| BBox {
            x0: b.x0 * scale,
            y0: b.y0 * scale,
            x1: b.x1 * scale,
            y1: b.y1 * scale,
        })
    }

    /// The lines for the filter: first those of picked files, then those of the PDK.
    fn found(&mut self) -> &[Found; 2] {
        let query = self.filter.trim();
        let fresh = self.found.as_ref();
        let fresh = fresh.filter(|[f, _]| f.query == query).cloned();
        let find = |files: &[Arc<CellFile>]| {
            let all = find_cells(files, query);
            let lines = all.iter().take(MAX_LISTED).map(|(file, cell)| Line {
                from: file.from.clone(),
                cell: cell.name.clone(),
            });
            Found {
                query: query.to_owned(),
                lines: lines.collect(),
                count: all.len(),
            }
        };
        let found = fresh.unwrap_or_else(|| {
            let picked = self.files.iter().filter_map(|(_, file)| match file {
                Read::Done(Ok(file)) => Some(file.clone()),
                _ => None,
            });
            let picked: Vec<_> = picked.collect();
            let of_pdk = match &self.libraries {
                Some((_, Read::Done(Ok(all)))) => find(&all.files),
                _ => find(&[]),
            };
            [find(&picked), of_pdk]
        });
        self.found.insert(found)
    }
}

impl EditState {
    /// Run `command`, which places or updates the devices of a schematic. The libraries of the PDK are read
    /// before, so that neither the window nor the command waits for them.
    pub(crate) fn place_devices(&mut self, editor: &Editor, command: &'static str, params: Value) {
        // Someone may have installed the PDK since the last try.
        let library = &mut self.library;
        if matches!(&library.libraries, Some((_, Read::Done(Err(_))))) {
            library.libraries = None;
        }
        library.follow_pdk(editor);
        library.placing = Some(Placing {
            command,
            params,
            cell: editor.cell().to_owned(),
            cells: None,
        });
        self.go_on_placing(editor);
    }

    /// Whether devices wait for their cells.
    pub(crate) const fn is_placing(&self) -> bool {
        self.library.placing.is_some()
    }

    /// Ask for the cells that are needed, or place the devices when all were read.
    pub(in crate::view) fn go_on_placing(&mut self, editor: &Editor) {
        let library = &mut self.library;
        let Some(placing) = &mut library.placing else {
            return;
        };
        if placing.cell != editor.cell() {
            self.notice = Some(format!(
                "The devices for {} were not placed, as another cell was opened",
                placing.cell
            ));
            library.placing = None;
            return;
        }
        if placing.cells.is_none() {
            let text = |key: &str| placing.params.get(key).and_then(Value::as_str);
            let needed = match &library.libraries {
                Some((_, Read::Waiting)) => return,
                // What cannot be read here, the command cannot read either; it says why.
                Some((_, Read::Done(Ok(all)))) => editor
                    .library_cells(text("netlist").unwrap_or(""), text("subckt"), all)
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let asks = needed.iter().map(|(from, cell)| CellAsk::Cell {
                pdk: pdk_of(editor),
                from: from.clone(),
                cell: cell.clone(),
            });
            library.asks.extend(asks);
            placing.cells = Some(needed);
        }
        if placing.cells.as_ref().is_some_and(Vec::is_empty)
            && let Some(placing) = library.placing.take()
        {
            self.push(placing.command, placing.params);
        }
    }

    /// The outline of the cell in hand around its origin, before it is turned.
    pub(super) fn place_outline(&self, editor: &Editor) -> Option<BBox> {
        if self.library.chosen.is_some() {
            return self.library.outline(editor.layout());
        }
        let layout = editor.layout();
        let own = layout.cell_position(&self.place.cell)?;
        editor.hierarchy().bbox(own)
    }

    /// Where the cell in hand is from, for `layout.instance.add`.
    ///
    /// # Errors
    /// Why it cannot be placed yet.
    pub(super) fn place_from(&self, editor: &Editor) -> Result<Value, String> {
        let Some(chosen) = &self.library.chosen else {
            return if editor.layout().cell(&self.place.cell).is_some() {
                Ok(json!({ "of": self.place.cell }))
            } else {
                Err("Choose the cell to place first".to_owned())
            };
        };
        let foreign = self.library.foreign(editor);
        match &chosen.tree {
            Read::Waiting => Err(format!(
                "Still reading {}. Click again in a moment",
                chosen.cell
            )),
            Read::Done(Err(why)) => Err(why.clone()),
            Read::Done(Ok(_)) => match foreign {
                Some(theirs) if !self.library.other_pdk => Err(format!(
                    "{} is drawn for {theirs}. Tick \"Use anyway\" to place it",
                    chosen.cell
                )),
                foreign => {
                    let mut params = json!({ "of": chosen.cell, "from": chosen.from });
                    if foreign.is_some() {
                        params["other_pdk"] = Value::Bool(true);
                    }
                    Ok(params)
                }
            },
        }
    }
}

impl LayoutViewState {
    /// Take in what the host read for a [`CellAsk`]. An answer that nobody waits for any more is dropped.
    pub fn answer_cells(&mut self, answer: CellAnswer) {
        let library = &mut self.edit.library;
        library.found = None;
        match answer {
            CellAnswer::Libraries { pdk, found } => {
                if let Some((_, read)) = library.libraries.as_mut().filter(|(of, _)| *of == pdk) {
                    *read = Read::Done(found);
                }
            }
            CellAnswer::File { from, found } => {
                let Some((_, read)) = library.files.iter_mut().find(|(of, _)| *of == from) else {
                    return;
                };
                *read = Read::Done(found.clone());
                let Ok(file) = found else {
                    return;
                };
                // Most files have one cell to place, and its parts.
                let mut tops = file.cells.iter().filter(|c| c.top);
                if let (Some(only), None) = (tops.next(), tops.next()) {
                    let cell = only.name.clone();
                    let pdk = library.libraries.as_ref().map(|(pdk, _)| pdk.clone());
                    library.choose(Line { from, cell }, pdk);
                } else {
                    library.filter.clear();
                    library.open_list = true;
                }
            }
            CellAnswer::Cell { from, cell, found } => {
                let waiting = library.placing.as_mut().and_then(|p| p.cells.as_mut());
                if let Some(cells) = waiting {
                    cells.retain(|(f, c)| (f, c) != (&from, &cell));
                }
                let chosen = library.chosen.as_mut();
                if let Some(chosen) = chosen.filter(|c| c.from == from && c.cell == cell) {
                    chosen.tree = Read::Done(found.map(|tree| {
                        let at = tree.layout.cell_position(&tree.cell);
                        let size = at.and_then(|at| Hierarchy::new(&tree.layout).bbox(at));
                        (tree, size)
                    }));
                }
            }
        }
    }

    /// The user picked the file `from`, for [`CellAsk::PickFile`]: its cells go on the list. What reads it
    /// must know it by this name.
    pub fn pick_cell_file(&mut self, from: &str) {
        let library = &mut self.edit.library;
        library.found = None;
        library.files.retain(|(of, _)| of != from);
        library.files.insert(0, (from.to_owned(), Read::Waiting));
        let pdk = library.libraries.as_ref().map(|(pdk, _)| pdk.clone());
        let from = from.to_owned();
        library.asks.push(CellAsk::File { pdk, from });
    }

    /// Look for the libraries again, as after another PDK or folder was chosen in the host's settings.
    pub fn forget_libraries(&mut self) {
        self.edit.library.libraries = None;
        self.edit.library.found = None;
    }

    /// Show what a command did, where that is not seen on the drawing. The host calls this with the answer of
    /// every command it ran for the view. Returns what to say beside the list of the schematic.
    pub fn command_done(&mut self, id: &str, result: &Value) -> Option<String> {
        match id {
            "layout.instance.add" | "layout.clip.paste" => self.say_renamed(result),
            PLACE => return Some(devices_placed(self, result)),
            UPDATE => return Some(devices_updated(result)),
            _ => {}
        }
        None
    }

    /// Say it when a cell got another name than where it is from.
    fn say_renamed(&mut self, result: &Value) {
        let new = |name: &Value| {
            let copied = result.get("copied").and_then(Value::as_array);
            copied.is_some_and(|c| c.contains(name))
        };
        let names = |v: &Value| {
            let text = |key: &str| Some(v.get(key)?.as_str()?.to_owned());
            v.get("now").is_some_and(new).then_some(())?;
            Some((text("name")?, text("now")?))
        };
        let renamed = result.get("renamed").and_then(Value::as_array);
        let renamed: Vec<_> = renamed.into_iter().flatten().filter_map(names).collect();
        let (Some((name, now)), more) = (renamed.last(), renamed.len().saturating_sub(1)) else {
            return;
        };
        let more = match more {
            0 => String::new(),
            1 => ", and 1 more cell got a new name".to_owned(),
            n => format!(", and {n} more cells got new names"),
        };
        self.edit.notice = Some(format!(
            "The layout has another cell {name}, so this one is called {now}{more}"
        ));
    }
}

/// The list of cells and what belongs to it, for the row of the tools.
pub(super) fn cell_picker(
    ui: &mut Ui,
    editor: &Editor,
    state: &mut EditState,
    sink: &mut dyn ControlSink,
) {
    state.library.follow_pdk(editor);
    let shown = match &state.library.chosen {
        Some(chosen) => chosen.cell.as_str(),
        None if state.place.cell.is_empty() => "Choose a cell",
        None => &state.place.cell,
    };
    let combo = wrapped_list(ui, "layout.place_cell", shown)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .height(LIST_HEIGHT + 20.0)
        .show_ui(ui, |ui| cell_list(ui, editor, &mut state.library));
    let popup = combo.response.id.with("popup");
    if std::mem::take(&mut state.library.open_list) {
        ui.memory_mut(|m| m.open_popup(popup));
        ui.ctx().request_repaint();
    }
    sink.register_rect("layout.place_cell", combo.response.rect);
    combo
        .response
        .on_hover_text("A cell of this layout, of the libraries of its PDK, or of a file");
    match combo.inner.flatten() {
        Some(Pick::Own(cell)) => {
            state.place.cell = cell;
            state.library.chosen = None;
            state.notice = None;
        }
        Some(Pick::Other(line)) => {
            state.library.choose(line, pdk_of(editor));
            state.notice = None;
        }
        Some(Pick::Again) => {
            state.library.libraries = None;
            state.library.follow_pdk(editor);
        }
        None => {}
    }
    let file = ui
        .button(RichText::new("From file...").small())
        .on_hover_text("Place a cell of another GDSII file, such as a memory or an earlier design");
    sink.register_rect("layout.place_file", file.rect);
    if file.clicked() {
        state.library.asks.push(CellAsk::PickFile);
    }
    let foreign = state.library.foreign(editor);
    let library = &mut state.library;
    if let Some(theirs) = foreign {
        let r = ui
            .checkbox(&mut library.other_pdk, "Use anyway")
            .on_hover_text(format!(
                "This cell is drawn for {theirs}: its layer numbers mean other layers here"
            ));
        sink.register_rect("layout.place_other_pdk", r.rect);
        ui.colored_label(ui.visuals().warn_fg_color, format!("Drawn for {theirs}"));
    }
    match library.chosen.as_ref().map(|c| (&c.tree, c)) {
        Some((Read::Waiting, _)) => {
            ui.add(Spinner::new().size(14.0));
        }
        Some((Read::Done(Err(why)), _)) => {
            ui.colored_label(ui.visuals().error_fg_color, "Cannot be read")
                .on_hover_text(why);
        }
        Some((Read::Done(Ok(_)), chosen)) if foreign.is_none() => {
            ui.weak(format!("from {}", short(&chosen.from)))
                .on_hover_text(&chosen.from);
        }
        _ => {}
    }
}

/// One cell in the list, with where it is from.
fn cell_line(ui: &mut Ui, line: &Line) -> bool {
    let font = TextStyle::Button.resolve(ui.style());
    let small = TextStyle::Small.resolve(ui.style());
    let mut job = LayoutJob::default();
    let format = |font, color| TextFormat {
        valign: egui::Align::Center,
        ..TextFormat::simple(font, color)
    };
    let (strong, weak) = (ui.visuals().text_color(), ui.visuals().weak_text_color());
    job.append(&line.cell, 0.0, format(font, strong));
    job.append(short(&line.from), 10.0, format(small, weak));
    ui.selectable_label(false, job).clicked()
}

fn cell_list(ui: &mut Ui, editor: &Editor, library: &mut Library) -> Option<Pick> {
    let room = ui.ctx().screen_rect().width() - 40.0;
    ui.set_width(LIST_WIDTH.min(room));
    // A list that has become short does not grow again by itself, so it keeps its height.
    ui.set_min_height(LIST_HEIGHT.min(ui.ctx().screen_rect().height() / 2.0));
    ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
    let field = TextEdit::singleline(&mut library.filter)
        .hint_text("Find a cell, such as inv_1")
        .desired_width(f32::INFINITY);
    let field = ui.add(field);
    // Ready to type in when the list opens; on a phone that would cover it with the keyboard.
    let seen = Id::new("lunarlayout.cells.seen");
    let frame = ui.ctx().cumulative_pass_nr();
    let last = ui.data(|d| d.get_temp::<u64>(seen));
    ui.data_mut(|d| d.insert_temp(seen, frame));
    if last.is_none_or(|last| last + 2 < frame) && !ui.input(egui::InputState::has_touch_screen) {
        field.request_focus();
    }

    let mut picked = None;
    let layout = editor.layout();
    let query = library.filter.trim().to_lowercase();
    let own: Vec<&str> = layout
        .cells
        .iter()
        .map(|c| c.name.as_str())
        .filter(|name| {
            let name = name.to_lowercase();
            query.split_whitespace().all(|word| name.contains(word))
        })
        .take(MAX_LISTED)
        .filter(|name| !layout.contains_cell(name, editor.cell()))
        .collect();
    if !own.is_empty() {
        ui.weak("In this layout");
        for name in own {
            if ui.selectable_label(false, name).clicked() {
                picked = Some(Pick::Own(name.to_owned()));
            }
        }
    }

    let [files, of_pdk] = library.found().clone();
    let more = |ui: &mut Ui, found: &Found| {
        let more = found.count - found.lines.len();
        if more > 0 {
            ui.weak(format!("{more} more: type a part of the name"));
        }
    };
    if !library.files.is_empty() {
        ui.weak("From files");
        for line in &files.lines {
            if cell_line(ui, line) {
                picked = Some(Pick::Other(line.clone()));
            }
        }
        more(ui, &files);
        for (from, read) in &library.files {
            match read {
                Read::Waiting => {
                    ui.weak(format!("Reading {}...", short(from)));
                }
                Read::Done(Err(why)) => {
                    let text = format!("{}: {why}", short(from));
                    ui.colored_label(ui.visuals().error_fg_color, text)
                        .on_hover_text(why);
                }
                Read::Done(Ok(_)) => {}
            }
        }
    }
    match &library.libraries {
        Some((pdk, read)) if editor.tech().is_some() => match read {
            Read::Waiting => {
                ui.weak(format!("Reading the libraries of {pdk}..."));
            }
            Read::Done(Err(why)) => {
                ui.weak(format!("Libraries of {pdk}"));
                // The rows of the list are stretched over its width; text is not.
                let again = ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
                    ui.label(why);
                    ui.add(Button::new("Try again").small()).clicked()
                });
                if again.inner {
                    return Some(Pick::Again);
                }
            }
            Read::Done(Ok(all)) => {
                ui.weak(format!("Libraries of {}", all.pdk));
                for line in &of_pdk.lines {
                    if cell_line(ui, line) {
                        picked = Some(Pick::Other(line.clone()));
                    }
                }
                more(ui, &of_pdk);
                if of_pdk.count == 0 {
                    ui.weak(if all.files.is_empty() {
                        "It has no cells as GDSII"
                    } else {
                        "No cell of this name"
                    });
                }
                for problem in &all.problems {
                    ui.colored_label(ui.visuals().warn_fg_color, problem)
                        .on_hover_text(problem);
                }
            }
        },
        _ => {
            ui.vertical(|ui| {
                ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
                ui.weak("Choose the PDK of the layout to find the cells of its libraries.");
            });
        }
    }
    if picked.is_some() {
        ui.memory_mut(egui::Memory::close_popup);
    }
    picked
}
