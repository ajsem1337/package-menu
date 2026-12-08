//! The terminal interface: one process, one screen, one right panel for every menu.
//!
//! Package data is loaded in the background; AUR details and searches come from two worker
//! threads, so the list never waits for the network.

use crate::aur;
use crate::catalog::{self, Catalog, Kind, Record};
use crate::commands::{Action, Plan, plan};
use crate::panel::{self, Loaded, Menu, Mode, View};
use crate::settings::{Ctx, Panel, panel_file};
use crate::theme::Theme;
use crate::util::{Res, text};
use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};
use crossterm::{cursor, execute};
use nucleo::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use nucleo::{Matcher, Utf32Str};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::Stdout;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const SEARCH_DELAY: Duration = Duration::from_millis(300);

/// Results of background work.
pub enum Msg {
    Catalog(u64, Res<Catalog>),
    /// Which foreign packages the AUR has.
    Foreign(u64, Res<Vec<String>>),
    AurInfo(Vec<String>, Res<Vec<(String, Value)>>),
    Recipe(String, Res<String>),
    Search(String, Res<Vec<Record>>),
}

enum Request {
    Info(String),
    Recipe(String),
}

fn spawn_workers(tx: &Sender<Msg>) -> (Sender<Request>, Sender<String>) {
    let (details_tx, details_rx) = channel::<Request>();
    let out = tx.clone();
    std::thread::spawn(move || {
        while let Ok(first) = details_rx.recv() {
            // Everything asked for meanwhile goes into one AUR request.
            let mut names = Vec::new();
            let mut recipes = Vec::new();
            for request in std::iter::once(first).chain(details_rx.try_iter()) {
                match request {
                    Request::Info(name) if !names.contains(&name) => names.push(name),
                    Request::Recipe(base) if !recipes.contains(&base) => recipes.push(base),
                    _ => {}
                }
            }
            if !names.is_empty() {
                let result = aur::info(&names);
                if out.send(Msg::AurInfo(names, result)).is_err() {
                    return;
                }
            }
            for base in recipes {
                let result = aur::recipe(&base);
                if out.send(Msg::Recipe(base, result)).is_err() {
                    return;
                }
            }
        }
    });
    let (search_tx, search_rx) = channel::<String>();
    let out = tx.clone();
    std::thread::spawn(move || {
        while let Ok(first) = search_rx.recv() {
            // Only the newest query matters.
            let query = search_rx.try_iter().last().unwrap_or(first);
            let result = aur::search(&query);
            if out.send(Msg::Search(query, result)).is_err() {
                return;
            }
        }
    });
    (details_tx, search_tx)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Filter {
    #[default]
    All,
    Installed,
    Available,
}

impl Filter {
    fn accepts(self, record: &Record) -> bool {
        match self {
            Filter::All => true,
            Filter::Installed => record.installed,
            Filter::Available => !record.installed,
        }
    }
}

/// The Packages menu as the user left it: query, filter, selection and position survive
/// operations and visits to other menus.
#[derive(Default)]
pub struct Browse {
    pub query: String,
    caret: usize,
    pub filter: Filter,
    pub selected: HashSet<String>,
    current: Option<String>,
    cursor: usize,
    offset: usize,
    matched: Vec<usize>,
    stale: bool,
    searched: String,
    search_at: Option<Instant>,
    searching: Option<String>,
    search_error: Option<String>,
    confirm: Option<Plan>,
}

pub enum Outcome {
    Run(Plan),
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuKey {
    Enter,
    Settings,
    Update,
}

pub struct Tui {
    terminal: Option<Terminal<CrosstermBackend<Stdout>>>,
    pub theme: Theme,
    pub panel: Panel,
    panel_file: PathBuf,
    pub mode: Mode,
    before_recipe: Mode,
    scroll: u16,
    scroll_key: (String, u8),
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    details_tx: Sender<Request>,
    search_tx: Sender<String>,
    aur_info: HashMap<String, Loaded<Option<Value>>>,
    recipes: HashMap<String, Loaded<String>>,
    pub catalog: Catalog,
    counts: [usize; 3],
    generation: u64,
    loading: bool,
    foreign_pending: bool,
    load_error: Option<String>,
    matcher: Matcher,
    message: Option<String>,
}

/// Leave the interface: cooked mode, normal screen, visible cursor. Safe to call twice.
pub fn restore() {
    let _ = disable_raw_mode();
    let _ = execute!(std::io::stdout(), DisableBracketedPaste, LeaveAlternateScreen, cursor::Show);
}

fn enter() -> Res<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    // Not Terminal::clear(): it asks the terminal for the cursor position and fails
    // when the terminal does not answer in time.
    execute!(std::io::stdout(), EnterAlternateScreen, EnableBracketedPaste, cursor::Hide, crossterm::terminal::Clear(ClearType::All))?;
    Ok(Terminal::new(CrosstermBackend::new(std::io::stdout()))?)
}

fn pad(value: &str, width: usize) -> String {
    let mut value: String = value.chars().take(width).collect();
    let length = value.chars().count();
    value.extend(std::iter::repeat_n(' ', width - length));
    value
}

/// A table cell: the value padded to the width, or cut with "…" when it does not fit.
fn cell(value: &str, width: usize) -> String {
    if value.chars().count() <= width {
        return pad(value, width);
    }
    let mut value: String = value.chars().take(width.saturating_sub(1)).collect();
    value.extend((width > 0).then_some('…'));
    value
}

/// Cursor, selection and installed marks before the first column of the package list.
const MARKS: usize = 4;
/// Spaces between the columns of the package list.
const GAP: &str = "  ";

/// Package list columns, as wide as the longest value among the matching packages, so no
/// column runs into the next. When the list is too narrow, the version and the name are cut.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Columns {
    source: usize,
    name: usize,
    version: usize,
}

impl Columns {
    fn fit<'a>(records: impl IntoIterator<Item = &'a Record>, width: usize) -> Self {
        let mut columns = Columns { source: "SOURCE".len(), name: "PACKAGE".len(), version: "VERSION".len() };
        for record in records {
            let source = if record.is_aur() { "AUR".len() } else { record.source.chars().count() };
            columns.source = columns.source.max(source);
            columns.name = columns.name.max(record.name.chars().count());
            columns.version = columns.version.max(record.version.chars().count());
        }
        let room = width.saturating_sub(MARKS + 2 * GAP.len());
        if columns.source + columns.name + columns.version > room {
            columns.source = columns.source.min(room / 4);
            let rest = room - columns.source;
            columns.version = columns.version.min((rest / 3).max(rest.saturating_sub(columns.name)));
            columns.name = columns.name.min(rest - columns.version);
        }
        columns
    }

    /// Where the description starts when the panel is hidden.
    fn end(&self) -> usize {
        MARKS + self.source + self.name + self.version + 2 * GAP.len()
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn is(event: &KeyEvent, code: KeyCode, modifiers: KeyModifiers) -> bool {
    *event == key(code, modifiers)
}

fn ctrl(event: &KeyEvent, c: char) -> bool {
    event.code == KeyCode::Char(c) && event.modifiers == KeyModifiers::CONTROL
}

fn alt(event: &KeyEvent, c: char) -> bool {
    event.code == KeyCode::Char(c) && event.modifiers == KeyModifiers::ALT
}

impl Tui {
    pub fn new(ctx: &Ctx) -> Res<Self> {
        let (tx, rx) = channel();
        let (details_tx, search_tx) = spawn_workers(&tx);
        let panel_file = panel_file();
        let mode = if ctx.details { Mode::Details } else { Mode::Summary };
        Ok(Tui {
            terminal: Some(enter()?),
            theme: Theme::load(),
            panel: Panel::read_from(&panel_file),
            panel_file,
            mode,
            before_recipe: mode,
            scroll: 0,
            scroll_key: (String::new(), 0),
            tx,
            rx,
            details_tx,
            search_tx,
            aur_info: HashMap::new(),
            recipes: HashMap::new(),
            catalog: Catalog::default(),
            counts: [0; 3],
            generation: 0,
            loading: false,
            foreign_pending: false,
            load_error: None,
            matcher: Matcher::new(nucleo::Config::DEFAULT),
            message: None,
        })
    }

    /// Run something on the normal terminal (package managers, prompts), then come back.
    pub fn suspend<T>(&mut self, f: impl FnOnce() -> T) -> Res<T> {
        self.terminal = None;
        restore();
        let result = f();
        self.terminal = Some(enter()?);
        Ok(result)
    }

    /// Read the package lists again in the background; the old ones stay usable meanwhile.
    pub fn reload(&mut self, ctx: &Ctx) {
        self.generation += 1;
        self.loading = true;
        self.foreign_pending = !ctx.helper.is_empty();
        let (generation, tx, aur) = (self.generation, self.tx.clone(), !ctx.helper.is_empty());
        std::thread::spawn(move || {
            let loaded = catalog::load();
            let foreign = loaded.as_ref().ok().map(|c| catalog::foreign_names(&c.records));
            if tx.send(Msg::Catalog(generation, loaded)).is_err() || !aur {
                return;
            }
            if let Some(names) = foreign {
                let found = if names.is_empty() { Ok(Vec::new()) } else {
                    aur::info(&names).map(|found| found.into_iter().map(|(name, _)| name).collect())
                };
                let _ = tx.send(Msg::Foreign(generation, found));
            }
        });
    }

    pub fn loaded(&self) -> bool {
        !self.catalog.records.is_empty()
    }

    fn save_panel(&self) {
        self.panel.save_to(&self.panel_file);
    }

    fn pending(&self, browse: Option<&Browse>) -> bool {
        self.loading
            || self.foreign_pending
            || self.aur_info.values().any(|v| *v == Loaded::Pending)
            || self.recipes.values().any(|v| *v == Loaded::Pending)
            || browse.is_some_and(|b| b.search_at.is_some() || b.searching.is_some())
    }

    /// The next key, while results of background work keep arriving.
    fn next_key(&mut self, mut browse: Option<&mut Browse>) -> Res<Option<KeyEvent>> {
        let wait = if self.pending(browse.as_deref()) { Duration::from_millis(15) } else { Duration::from_secs(3600) };
        if let Some(b) = browse.as_deref_mut()
            && let Some(at) = b.search_at
            && Instant::now() >= at
        {
            b.search_at = None;
            let query = b.query.trim().to_string();
            if query != b.searched {
                b.searched = query.clone();
                b.searching = Some(query.clone());
                let _ = self.search_tx.send(query);
            }
        }
        let event = if event::poll(wait)? { Some(event::read()?) } else { None };
        self.receive(browse);
        match event {
            Some(Event::Key(k)) if k.kind != KeyEventKind::Release => Ok(Some(k)),
            Some(Event::Paste(pasted)) => {
                // Bracketed paste: the text travels in the message slot with a NUL key.
                self.message = Some(pasted);
                Ok(Some(KeyEvent::new(KeyCode::Char('\u{0}'), KeyModifiers::NONE)))
            }
            _ => Ok(None),
        }
    }

    fn receive(&mut self, mut browse: Option<&mut Browse>) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Catalog(generation, result) if generation == self.generation => {
                    self.loading = false;
                    match result {
                        Ok(mut new) => {
                            let searched: Vec<Record> = self.catalog.records.iter().filter(|r| r.kind == Kind::Aur).cloned().collect();
                            catalog::add_aur_results(&mut new.records, searched);
                            self.catalog = new;
                            self.load_error = None;
                        }
                        Err(error) => {
                            self.foreign_pending = false;
                            self.load_error = Some(error.to_string());
                        }
                    }
                    self.catalog_changed(browse.as_deref_mut());
                }
                Msg::Foreign(generation, found) if generation == self.generation => {
                    self.foreign_pending = false;
                    catalog::apply_aur(&mut self.catalog.records, &found);
                    self.catalog_changed(browse.as_deref_mut());
                }
                Msg::AurInfo(names, result) => match result {
                    Ok(found) => {
                        let found: HashMap<String, Value> = found.into_iter().collect();
                        for name in names {
                            let item = found.get(&name).cloned();
                            self.aur_info.insert(name, Loaded::Ready(item));
                        }
                    }
                    Err(error) => {
                        for name in names {
                            self.aur_info.insert(name, Loaded::Failed(error.to_string()));
                        }
                    }
                },
                Msg::Recipe(base, result) => {
                    self.recipes.insert(base, result.map_or_else(|e| Loaded::Failed(e.to_string()), Loaded::Ready));
                }
                Msg::Search(query, result) => {
                    let Some(b) = browse.as_deref_mut() else { continue };
                    if b.searching.as_deref() == Some(query.as_str()) {
                        b.searching = None;
                    }
                    match result {
                        Ok(found) => {
                            b.search_error = None;
                            catalog::add_aur_results(&mut self.catalog.records, found);
                            self.catalog_changed(Some(b));
                        }
                        Err(error) => b.search_error = Some(format!("Using local and cached results. {}", text(&error.to_string()))),
                    }
                }
                _ => {}
            }
        }
    }

    fn catalog_changed(&mut self, browse: Option<&mut Browse>) {
        let installed = self.catalog.records.iter().filter(|r| r.installed).count();
        self.counts = [self.catalog.records.len(), installed, self.catalog.records.len() - installed];
        if let Some(b) = browse {
            b.stale = true;
        }
    }

    fn rematch(&mut self, b: &mut Browse, fuzzy: bool) {
        b.stale = false;
        let atom = (!b.query.is_empty()).then(|| {
            Atom::new(&b.query, CaseMatching::Ignore, Normalization::Smart, if fuzzy { AtomKind::Fuzzy } else { AtomKind::Substring }, false)
        });
        let mut buffer = Vec::new();
        let mut scored: Vec<(u16, usize)> = Vec::new();
        for (index, record) in self.catalog.records.iter().enumerate() {
            if !b.filter.accepts(record) {
                continue;
            }
            match &atom {
                None => scored.push((0, index)),
                Some(atom) => {
                    if let Some(score) = atom.score(Utf32Str::new(&record.name, &mut buffer), &mut self.matcher) {
                        scored.push((score, index));
                    }
                }
            }
        }
        if fuzzy && atom.is_some() {
            // Best matches first, then shorter names, then the list order (fzf's default tiebreak).
            // Exact mode keeps the list order, as fzf --no-sort did.
            let records = &self.catalog.records;
            scored.sort_by(|a, c| c.0.cmp(&a.0).then(records[a.1].name.len().cmp(&records[c.1].name.len())).then(a.1.cmp(&c.1)));
        }
        b.matched = scored.into_iter().map(|(_, index)| index).collect();
        b.cursor = b.current.as_ref()
            .and_then(|id| b.matched.iter().position(|&index| self.catalog.records[index].id == *id))
            .unwrap_or(0);
        b.current = b.matched.get(b.cursor).map(|&index| self.catalog.records[index].id.clone());
    }

    fn current_record<'a>(&'a self, b: &Browse) -> Option<&'a Record> {
        b.matched.get(b.cursor).map(|&index| &self.catalog.records[index])
    }

    fn set_cursor(&mut self, b: &mut Browse, cursor: usize) {
        b.cursor = cursor.min(b.matched.len().saturating_sub(1));
        b.current = b.matched.get(b.cursor).map(|&index| self.catalog.records[index].id.clone());
    }

    /// Ask the workers for what the panel needs to show this record.
    fn request_details(&mut self, record: Option<&Record>) {
        let Some(record) = record.filter(|r| r.is_aur()) else { return };
        let name = record.name.clone();
        match self.aur_info.get(&name) {
            None => {
                self.aur_info.insert(name.clone(), Loaded::Pending);
                let _ = self.details_tx.send(Request::Info(name));
            }
            Some(Loaded::Ready(Some(item))) if self.mode == Mode::Recipe => {
                let base = item.get("PackageBase").and_then(Value::as_str).unwrap_or(&name).to_string();
                if !self.recipes.contains_key(&base) {
                    self.recipes.insert(base.clone(), Loaded::Pending);
                    let _ = self.details_tx.send(Request::Recipe(base));
                }
            }
            _ => {}
        }
    }

    /// Keys every screen shares: the panel. Returns true when the key was one of them.
    fn panel_key(&mut self, event: &KeyEvent) -> bool {
        if alt(event, 'p') {
            self.panel.hidden = !self.panel.hidden;
        } else if is(event, KeyCode::Left, KeyModifiers::SHIFT) {
            self.panel.resize(5);
        } else if is(event, KeyCode::Right, KeyModifiers::SHIFT) {
            self.panel.resize(-5);
        } else if is(event, KeyCode::Up, KeyModifiers::SHIFT) {
            self.scroll = self.scroll.saturating_sub(1);
            return true;
        } else if is(event, KeyCode::Down, KeyModifiers::SHIFT) {
            self.scroll = self.scroll.saturating_add(1);
            return true;
        } else {
            return false;
        }
        self.save_panel();
        true
    }

    fn panel_lines(&mut self, menu: Menu, ctx: &Ctx, record: Option<&Record>, width: u16, empty: bool, search_error: Option<&str>) -> Vec<Line<'static>> {
        let key = (record.map(|r| r.id.clone()).unwrap_or_default(), self.mode as u8);
        if key != self.scroll_key {
            self.scroll_key = key;
            self.scroll = 0;
        }
        let info = record.filter(|r| r.fields.is_empty()).and_then(|r| self.catalog.info(r));
        let aur_item = record.and_then(|r| self.aur_info.get(&r.name));
        let base = match aur_item {
            Some(Loaded::Ready(Some(item))) => item.get("PackageBase").and_then(Value::as_str).map(str::to_string),
            _ => None,
        }.or_else(|| record.map(|r| r.name.clone())).unwrap_or_default();
        let view = View {
            menu,
            traur: ctx.traur,
            width: width as usize,
            mode: self.mode,
            fg: self.theme.fg,
            accent: self.theme.accent,
            title: self.theme.hl,
            label: self.theme.muted,
            group: self.theme.subtle,
            border: self.theme.border,
            record,
            empty_list: empty,
            search_error,
            info,
            aur: match aur_item {
                None | Some(Loaded::Pending) => Loaded::Pending,
                Some(Loaded::Failed(error)) => Loaded::Failed(error.clone()),
                Some(Loaded::Ready(item)) => Loaded::Ready(item),
            },
            recipe: match self.recipes.get(&base) {
                None | Some(Loaded::Pending) => Loaded::Pending,
                Some(Loaded::Failed(error)) => Loaded::Failed(error.clone()),
                Some(Loaded::Ready(content)) => Loaded::Ready(content.as_str()),
            },
        };
        panel::render(&view)
    }

    /// The frame every screen shares: an outer border with the title, the list on the left
    /// and the panel on the right. Returns (list area, panel area).
    fn split(&self, area: Rect, title: &str) -> (Block<'static>, Rect, Option<Rect>) {
        let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded)
            .border_style(Style::default().fg(self.theme.border))
            .title_top(Line::styled(format!(" {title} "), Style::default().fg(self.theme.label).add_modifier(Modifier::BOLD)));
        let inner = block.inner(area);
        if self.panel.hidden || inner.width < 30 {
            return (block, inner, None);
        }
        let panel = (inner.width as u32 * self.panel.size as u32 / 100) as u16;
        let [list, right] = Layout::horizontal([Constraint::Min(10), Constraint::Length(panel)]).areas(inner);
        (block, list, Some(right))
    }

    fn base_style(&self) -> Style {
        match self.theme.bg {
            Some(bg) => Style::default().fg(self.theme.fg).bg(bg),
            None => Style::default().fg(self.theme.fg),
        }
    }

    /// The panel's text width: its area less the left border and a column of space each side.
    fn panel_width(area: Rect) -> u16 {
        area.width.saturating_sub(3)
    }

    fn draw_panel(frame: &mut ratatui::Frame, theme: &Theme, area: Rect, lines: Vec<Line<'static>>, scroll: u16) {
        let block = Block::default().borders(Borders::LEFT).border_type(BorderType::Rounded).border_style(Style::default().fg(theme.border))
            .padding(Padding::horizontal(1));
        let max = (lines.len() as u16).saturating_sub(1);
        frame.render_widget(Paragraph::new(lines).block(block).scroll((scroll.min(max), 0)), area);
    }

    /// A single-choice menu (main menu, settings, helper choice).
    /// Returns None on Esc.
    pub fn menu(&mut self, ctx: &Ctx, title: &str, records: &[Record], menu: Menu, cursor: &mut usize) -> Res<Option<MenuKey>> {
        *cursor = (*cursor).min(records.len().saturating_sub(1));
        loop {
            self.draw_menu(ctx, title, records, menu, *cursor)?;
            let Some(event) = self.next_key(None)? else { continue };
            if self.panel_key(&event) {
                continue;
            }
            let last = records.len().saturating_sub(1);
            match event.code {
                _ if is(&event, KeyCode::Esc, KeyModifiers::NONE) || ctrl(&event, 'c') => return Ok(None),
                KeyCode::Enter if !records.is_empty() => return Ok(Some(MenuKey::Enter)),
                _ if menu == Menu::Main && ctrl(&event, 'o') => return Ok(Some(MenuKey::Settings)),
                _ if menu == Menu::Main && ctrl(&event, 'a') => return Ok(Some(MenuKey::Update)),
                KeyCode::Up => *cursor = cursor.saturating_sub(1),
                KeyCode::Down => *cursor = (*cursor + 1).min(last),
                _ if ctrl(&event, 'k') || ctrl(&event, 'p') => *cursor = cursor.saturating_sub(1),
                _ if ctrl(&event, 'j') || ctrl(&event, 'n') => *cursor = (*cursor + 1).min(last),
                KeyCode::Home | KeyCode::PageUp => *cursor = 0,
                KeyCode::End | KeyCode::PageDown => *cursor = last,
                _ => {}
            }
        }
    }

    fn draw_menu(&mut self, ctx: &Ctx, title: &str, records: &[Record], menu: Menu, cursor: usize) -> Res<()> {
        let size = self.terminal.as_ref().map(|t| t.size()).transpose()?.unwrap_or_default();
        let area = Rect::new(0, 0, size.width, size.height);
        let (block, list, panel) = self.split(area, title);
        let lines = panel.map(|p| self.panel_lines(menu, ctx, records.get(cursor), Self::panel_width(p), records.is_empty(), None));
        let theme = self.theme.clone();
        let base = self.base_style();
        let hidden = panel.is_none();
        let scroll = self.scroll;
        let rows: Vec<Line> = records.iter().enumerate().take(list.height as usize).map(|(index, record)| {
            let current = index == cursor;
            let name = text(&record.name);
            let mut spans = vec![
                Span::styled(if current { "▌ " } else { "  " }, Style::default().fg(theme.pointer)),
                Span::styled(name.clone(), Style::default().fg(theme.fg).add_modifier(Modifier::BOLD)),
            ];
            if menu == Menu::Settings && !record.description.is_empty() {
                // The current value, right-aligned in the accent colour, panel or not.
                let value = text(&record.description);
                let gap = (list.width as usize).saturating_sub(2 + name.chars().count() + value.chars().count() + 1).max(2);
                spans.push(Span::raw(" ".repeat(gap)));
                spans.push(Span::styled(value, Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)));
            } else if hidden && !record.description.is_empty() {
                // Without the panel, the current value is shown next to the entry.
                spans.push(Span::styled(format!("   {}", text(&record.description)), Style::default().fg(theme.dim)));
            }
            let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
            spans.push(Span::raw(" ".repeat((list.width as usize).saturating_sub(used))));
            let line = Line::from(spans);
            if current { line.style(Style::default().bg(theme.current)) } else { line }
        }).collect();
        self.terminal.as_mut().unwrap().draw(|frame| {
            frame.render_widget(Block::default().style(base), area);
            frame.render_widget(block, area);
            frame.render_widget(Paragraph::new(rows), list);
            if let (Some(panel), Some(lines)) = (panel, lines) {
                Self::draw_panel(frame, &theme, panel, lines, scroll);
            }
        })?;
        Ok(())
    }

    /// The Packages menu. Returns None on Esc.
    pub fn packages(&mut self, ctx: &Ctx, b: &mut Browse) -> Res<Option<Outcome>> {
        b.stale = true;
        b.caret = b.caret.min(b.query.chars().count());
        loop {
            if b.stale {
                self.rematch(b, ctx.fuzzy);
            }
            let current = self.current_record(b).cloned();
            self.request_details(current.as_ref());
            self.draw_packages(ctx, b)?;
            let Some(event) = self.next_key(Some(b))? else { continue };
            if let Some(plan) = b.confirm.take() {
                // The mixed-selection question: Enter or y runs, anything else goes back.
                if is(&event, KeyCode::Enter, KeyModifiers::NONE) || event.code == KeyCode::Char('y') {
                    return Ok(Some(Outcome::Run(plan)));
                }
                continue;
            }
            self.message = None;
            if self.panel_key(&event) {
                continue;
            }
            let action = match event.code {
                _ if is(&event, KeyCode::Esc, KeyModifiers::NONE) || ctrl(&event, 'c') => return Ok(None),
                _ if ctrl(&event, 'o') => return Ok(Some(Outcome::Settings)),
                KeyCode::Enter => Some(Action::Install),
                _ if alt(&event, 'i') => Some(Action::Install),
                _ if alt(&event, 'u') => Some(Action::Remove),
                _ if alt(&event, 'r') => Some(Action::Reinstall),
                _ if alt(&event, 'g') => Some(Action::Downgrade),
                _ if alt(&event, 't') && ctx.traur => Some(Action::Audit),
                _ => None,
            };
            if let Some(action) = action {
                let chosen: Vec<Record> = if b.selected.is_empty() {
                    current.into_iter().collect()
                } else {
                    self.catalog.records.iter().filter(|r| b.selected.contains(&r.id)).cloned().collect()
                };
                if chosen.is_empty() {
                    continue;
                }
                let plan = plan(action, &chosen, !ctx.helper.is_empty());
                if plan.targets.is_empty() {
                    let reasons: Vec<String> = plan.excluded.iter().map(|(name, reason)| format!("{name}: {reason}")).collect();
                    self.message = Some(format!("Nothing to {}. {}", action.label().to_lowercase(), reasons.join("; ")));
                } else if plan.excluded.is_empty() {
                    return Ok(Some(Outcome::Run(plan)));
                } else {
                    b.confirm = Some(plan);
                }
                continue;
            }
            self.browse_key(ctx, b, &event, current.as_ref());
        }
    }

    fn browse_key(&mut self, ctx: &Ctx, b: &mut Browse, event: &KeyEvent, current: Option<&Record>) {
        let page = 10;
        let last = b.matched.len().saturating_sub(1);
        let mut query_changed = false;
        let chars: Vec<char> = b.query.chars().collect();
        match event.code {
            _ if alt(event, '1') => self.set_filter(ctx, b, Filter::All),
            _ if alt(event, '2') => self.set_filter(ctx, b, Filter::Installed),
            _ if alt(event, '3') => self.set_filter(ctx, b, Filter::Available),
            _ if alt(event, 'd') => {
                self.mode = if self.mode == Mode::Details { Mode::Summary } else { Mode::Details };
                self.before_recipe = self.mode;
            }
            _ if alt(event, 'b') => {
                if self.mode == Mode::Recipe {
                    self.mode = self.before_recipe;
                } else if current.is_some_and(Record::is_aur) {
                    self.before_recipe = self.mode;
                    self.mode = Mode::Recipe;
                }
            }
            _ if ctrl(event, 'a') => {
                for &index in &b.matched {
                    b.selected.insert(self.catalog.records[index].id.clone());
                }
            }
            _ if ctrl(event, 'd') => {
                for &index in &b.matched {
                    b.selected.remove(&self.catalog.records[index].id);
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                if let Some(record) = current
                    && !b.selected.remove(&record.id)
                {
                    b.selected.insert(record.id.clone());
                }
                let cursor = if event.code == KeyCode::Tab { (b.cursor + 1).min(last) } else { b.cursor.saturating_sub(1) };
                self.set_cursor(b, cursor);
            }
            KeyCode::Up => self.set_cursor(b, b.cursor.saturating_sub(1)),
            KeyCode::Down => self.set_cursor(b, (b.cursor + 1).min(last)),
            _ if ctrl(event, 'k') || ctrl(event, 'p') => self.set_cursor(b, b.cursor.saturating_sub(1)),
            _ if ctrl(event, 'j') || ctrl(event, 'n') => self.set_cursor(b, (b.cursor + 1).min(last)),
            KeyCode::PageUp => self.set_cursor(b, b.cursor.saturating_sub(page)),
            KeyCode::PageDown => self.set_cursor(b, (b.cursor + page).min(last)),
            KeyCode::Left if event.modifiers.is_empty() => b.caret = b.caret.saturating_sub(1),
            KeyCode::Right if event.modifiers.is_empty() => b.caret = (b.caret + 1).min(chars.len()),
            KeyCode::Home => b.caret = 0,
            KeyCode::End => b.caret = chars.len(),
            _ if ctrl(event, 'u') => {
                b.query = chars[b.caret..].iter().collect();
                b.caret = 0;
                query_changed = true;
            }
            _ if ctrl(event, 'w') => {
                let mut start = b.caret;
                while start > 0 && chars[start - 1] == ' ' {
                    start -= 1;
                }
                while start > 0 && chars[start - 1] != ' ' {
                    start -= 1;
                }
                b.query = chars[..start].iter().chain(&chars[b.caret..]).collect();
                b.caret = start;
                query_changed = true;
            }
            KeyCode::Backspace if b.caret > 0 => {
                b.query = chars[..b.caret - 1].iter().chain(&chars[b.caret..]).collect();
                b.caret -= 1;
                query_changed = true;
            }
            KeyCode::Delete if b.caret < chars.len() => {
                b.query = chars[..b.caret].iter().chain(&chars[b.caret + 1..]).collect();
                query_changed = true;
            }
            KeyCode::Char('\u{0}') => {
                // Bracketed paste: the text arrives through the message slot.
                let pasted: String = self.message.take().unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
                let count = pasted.chars().count();
                b.query = chars[..b.caret].iter().collect::<String>() + &pasted + &chars[b.caret..].iter().collect::<String>();
                b.caret += count;
                query_changed = true;
            }
            KeyCode::Char(c) if !event.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                b.query = chars[..b.caret].iter().chain(std::iter::once(&c)).chain(&chars[b.caret..]).collect();
                b.caret += 1;
                query_changed = true;
            }
            _ => {}
        }
        if query_changed {
            b.stale = true;
            self.schedule_search(ctx, b);
        }
    }

    fn set_filter(&mut self, ctx: &Ctx, b: &mut Browse, filter: Filter) {
        if b.filter != filter {
            b.filter = filter;
            b.stale = true;
            self.schedule_search(ctx, b);
        }
    }

    /// AUR search for the typed name, once typing pauses. Not for installed packages: they are all listed already.
    fn schedule_search(&mut self, ctx: &Ctx, b: &mut Browse) {
        let query = b.query.trim();
        b.search_at = (!ctx.helper.is_empty() && b.filter != Filter::Installed && query.chars().count() >= 2 && query != b.searched)
            .then(|| Instant::now() + SEARCH_DELAY);
    }

    fn draw_packages(&mut self, ctx: &Ctx, b: &mut Browse) -> Res<()> {
        let size = self.terminal.as_ref().map(|t| t.size()).transpose()?.unwrap_or_default();
        let area = Rect::new(0, 0, size.width, size.height);
        let title = if ctx.helper.is_empty() { "Packages — repositories" } else { "Packages — repositories + AUR" };
        let (block, list, panel) = self.split(area, title);
        let current = self.current_record(b).cloned();
        let lines = panel.map(|p| {
            self.panel_lines(Menu::Packages, ctx, current.as_ref(), Self::panel_width(p), b.matched.is_empty() && !self.loading, b.search_error.as_deref())
        });
        let theme = self.theme.clone();
        let [tabs, prompt, header, rows_area, status] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)]).areas(list);
        // Keep the cursor visible.
        let height = rows_area.height as usize;
        if b.cursor < b.offset {
            b.offset = b.cursor;
        } else if b.cursor >= b.offset + height {
            b.offset = b.cursor + 1 - height;
        }
        let tab = |label: &str, count: usize, filter: Filter| {
            let style = if b.filter == filter {
                Style::default().fg(theme.accent).add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default().fg(theme.dim)
            };
            vec![Span::styled(format!(" {label} {count} "), style), Span::raw("  ")]
        };
        let tabs_line = Line::from([tab("All", self.counts[0], Filter::All), tab("Installed", self.counts[1], Filter::Installed),
                                    tab("Available", self.counts[2], Filter::Available)].concat());
        let prompt_text = "Search packages > ";
        let info = format!("{}/{}{}", b.matched.len(), self.counts[match b.filter { Filter::All => 0, Filter::Installed => 1, Filter::Available => 2 }],
                           if b.selected.is_empty() { String::new() } else { format!(" ({} selected)", b.selected.len()) });
        let query_width = (prompt.width as usize).saturating_sub(prompt_text.len() + info.chars().count() + 2);
        let prompt_line = Line::from(vec![
            Span::styled(prompt_text, Style::default().fg(theme.prompt)),
            Span::styled(pad(&b.query, query_width), Style::default().fg(theme.fg)),
            Span::styled(format!("  {info}"), Style::default().fg(theme.accent)),
        ]);
        let width = rows_area.width as usize;
        let columns = Columns::fit(b.matched.iter().map(|&index| &self.catalog.records[index]), width);
        // The description is in the panel; on the list only while the panel is hidden.
        let describe = panel.is_none();
        let header_line = Line::styled(table_header(columns, describe, width), Style::default().fg(theme.hl).add_modifier(Modifier::BOLD));
        let atom = (!b.query.is_empty()).then(|| {
            Atom::new(&b.query, CaseMatching::Ignore, Normalization::Smart, if ctx.fuzzy { AtomKind::Fuzzy } else { AtomKind::Substring }, false)
        });
        let mut buffer = Vec::new();
        let mut indices = Vec::new();
        let mut rows = Vec::new();
        for (position, &index) in b.matched.iter().enumerate().skip(b.offset).take(height) {
            let record = &self.catalog.records[index];
            indices.clear();
            if let Some(atom) = &atom {
                atom.indices(Utf32Str::new(&record.name, &mut buffer), &mut self.matcher, &mut indices);
            }
            rows.push(package_row(&theme, record, position == b.cursor, b.selected.contains(&record.id), &indices, columns, describe, width));
        }
        let status_line = if let Some(plan) = &b.confirm {
            let targets: Vec<&str> = plan.targets.iter().map(|r| r.name.as_str()).collect();
            Line::styled(format!("{} {} — Enter/y continues, any other key goes back", plan.action.label(), targets.join(" ")),
                         Style::default().fg(theme.warning).add_modifier(Modifier::BOLD))
        } else if let Some(message) = &self.message {
            Line::styled(message.clone(), Style::default().fg(theme.warning))
        } else if let Some(error) = &self.load_error {
            Line::styled(format!("Could not read the package lists: {error}"), Style::default().fg(theme.hl))
        } else if self.loading {
            Line::styled(if self.loaded() { "Refreshing package lists…" } else { "Loading package lists…" }, Style::default().fg(theme.dim))
        } else if b.searching.is_some() || b.search_at.is_some() {
            Line::styled("Searching the AUR…", Style::default().fg(theme.dim))
        } else if self.foreign_pending {
            Line::styled("Checking foreign packages in the AUR…", Style::default().fg(theme.dim))
        } else {
            Line::default()
        };
        let confirm = b.confirm.as_ref().map(|plan| confirm_lines(&theme, plan));
        let base = self.base_style();
        let scroll = self.scroll;
        let caret = b.caret.min(query_width) as u16;
        self.terminal.as_mut().unwrap().draw(|frame| {
            frame.render_widget(Block::default().style(base), area);
            frame.render_widget(block, area);
            frame.render_widget(Paragraph::new(tabs_line), tabs);
            frame.render_widget(Paragraph::new(prompt_line), prompt);
            frame.render_widget(Paragraph::new(header_line), header);
            frame.render_widget(Paragraph::new(rows), rows_area);
            frame.render_widget(Paragraph::new(status_line), status);
            if let (Some(panel), Some(lines)) = (panel, lines) {
                Self::draw_panel(frame, &theme, panel, lines, scroll);
            }
            if let Some(lines) = confirm {
                draw_dialog(frame, &theme, "Mixed selection", lines);
            } else {
                frame.set_cursor_position(Position::new(prompt.x + prompt_text.len() as u16 + caret, prompt.y));
            }
        })?;
        if b.confirm.is_none() {
            execute!(std::io::stdout(), cursor::Show)?;
        } else {
            execute!(std::io::stdout(), cursor::Hide)?;
        }
        Ok(())
    }

    /// A text field in a dialog. `hidden` shows dots instead of the text. None on Esc.
    pub fn input(&mut self, title: &str, prompt: &str, hidden: bool) -> Res<Option<String>> {
        let mut value = String::new();
        let result = loop {
            let theme = self.theme.clone();
            let shown = if hidden { "•".repeat(value.chars().count()) } else { value.clone() };
            let lines = vec![Line::styled(prompt.to_string(), Style::default().fg(theme.fg)), Line::default(),
                             Line::styled(format!("> {shown}"), Style::default().fg(theme.prompt)), Line::default(),
                             Line::styled("Enter confirms · Esc goes back", Style::default().fg(theme.dim))];
            let base = self.base_style();
            self.terminal.as_mut().unwrap().draw(|frame| {
                frame.render_widget(Block::default().style(base), frame.area());
                let area = draw_dialog(frame, &theme, title, lines);
                frame.set_cursor_position(Position::new(area.x + 2 + shown.chars().count() as u16, area.y + 2));
            })?;
            execute!(std::io::stdout(), cursor::Show)?;
            let Some(event) = self.next_key(None)? else { continue };
            match event.code {
                KeyCode::Esc => break None,
                _ if ctrl(&event, 'c') => break None,
                KeyCode::Enter => break Some(value),
                KeyCode::Backspace => {
                    value.pop();
                }
                _ if ctrl(&event, 'u') => value.clear(),
                KeyCode::Char('\u{0}') => value.push_str(&self.message.take().unwrap_or_default().replace(['\n', '\r'], "")),
                KeyCode::Char(c) if !event.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => value.push(c),
                _ => {}
            }
        };
        execute!(std::io::stdout(), cursor::Hide)?;
        Ok(result)
    }

    /// A message in a dialog, until Enter or Esc.
    pub fn notice(&mut self, title: &str, message: &str) -> Res<()> {
        loop {
            let theme = self.theme.clone();
            let mut lines: Vec<Line> = crate::util::wrap(&text(message), 60).into_iter().map(|l| Line::styled(l, Style::default().fg(theme.fg))).collect();
            lines.extend([Line::default(), Line::styled("Enter or Esc continues", Style::default().fg(theme.dim))]);
            let base = self.base_style();
            self.terminal.as_mut().unwrap().draw(|frame| {
                frame.render_widget(Block::default().style(base), frame.area());
                draw_dialog(frame, &theme, title, lines);
            })?;
            let Some(event) = self.next_key(None)? else { continue };
            if matches!(event.code, KeyCode::Enter | KeyCode::Esc) || ctrl(&event, 'c') {
                return Ok(());
            }
        }
    }

    /// A yes/no question in a dialog.
    pub fn ask(&mut self, title: &str, question: &str) -> Res<bool> {
        loop {
            let theme = self.theme.clone();
            let mut lines: Vec<Line> = crate::util::wrap(question, 60).into_iter().map(|l| Line::styled(l, Style::default().fg(theme.fg))).collect();
            lines.extend([Line::default(), Line::styled("y yes · n or Esc no", Style::default().fg(theme.dim))]);
            let base = self.base_style();
            self.terminal.as_mut().unwrap().draw(|frame| {
                frame.render_widget(Block::default().style(base), frame.area());
                draw_dialog(frame, &theme, title, lines);
            })?;
            let Some(event) = self.next_key(None)? else { continue };
            match event.code {
                KeyCode::Char('y' | 'Y') => return Ok(true),
                KeyCode::Char('n' | 'N') | KeyCode::Esc | KeyCode::Enter => return Ok(false),
                _ if ctrl(&event, 'c') => return Ok(false),
                _ => {}
            }
        }
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        restore();
    }
}

fn confirm_lines(theme: &Theme, plan: &Plan) -> Vec<Line<'static>> {
    let mut lines = vec![Line::styled(format!("{} applies to:", plan.action.label()), Style::default().fg(theme.fg).add_modifier(Modifier::BOLD))];
    lines.extend(plan.targets.iter().map(|r| Line::styled(format!("  {}  [{}]", r.name, r.source), Style::default().fg(theme.installed))));
    lines.push(Line::default());
    lines.push(Line::styled("Not included:", Style::default().fg(theme.fg).add_modifier(Modifier::BOLD)));
    lines.extend(plan.excluded.iter().map(|(name, reason)| Line::styled(format!("  {name} — {reason}"), Style::default().fg(theme.warning))));
    lines.push(Line::default());
    lines.push(Line::styled("Enter or y continues · any other key goes back", Style::default().fg(theme.dim)));
    lines
}

/// A bordered box in the middle of the screen. Returns its inner area.
fn draw_dialog(frame: &mut ratatui::Frame, theme: &Theme, title: &str, lines: Vec<Line<'static>>) -> Rect {
    let screen = frame.area();
    let width = (lines.iter().map(|l| l.width()).max().unwrap_or(0) as u16 + 4).clamp(40, screen.width.saturating_sub(4).max(10));
    let height = (lines.len() as u16 + 2).min(screen.height);
    let area = Rect::new(screen.x + (screen.width.saturating_sub(width)) / 2, screen.y + (screen.height.saturating_sub(height)) / 2, width, height);
    let block = Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(Style::default().fg(theme.accent))
        .title_top(Line::styled(format!(" {title} "), Style::default().fg(theme.label).add_modifier(Modifier::BOLD)));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    let style = theme.bg.map_or(Style::default(), |bg| Style::default().bg(bg));
    frame.render_widget(Paragraph::new(lines).block(block).style(style), area);
    inner
}

fn table_header(columns: Columns, describe: bool, width: usize) -> String {
    let mut header = format!("{}{}{GAP}{}{GAP}{}", " ".repeat(MARKS), cell("SOURCE", columns.source),
                             cell("PACKAGE", columns.name), cell("VERSION", columns.version));
    if describe {
        header.push_str(GAP);
        header.push_str("DESCRIPTION");
    }
    cell(&header, width)
}

#[allow(clippy::too_many_arguments)]
fn package_row(theme: &Theme, record: &Record, current: bool, selected: bool, matched: &[u32], columns: Columns, describe: bool,
               width: usize) -> Line<'static> {
    let installed = record.installed;
    let label = if record.is_aur() { "AUR".to_string() } else { text(&record.source) };
    let name = text(&record.name);
    let name_style = Style::default().fg(if installed { theme.installed } else { theme.fg }).add_modifier(Modifier::BOLD);
    let mut spans = vec![
        Span::styled(if current { "▌" } else { " " }, Style::default().fg(theme.pointer)),
        Span::styled(if selected { "+" } else { " " }, Style::default().fg(theme.marker).add_modifier(Modifier::BOLD)),
        Span::styled(if installed { "✔ " } else { "  " }, Style::default().fg(theme.installed).add_modifier(Modifier::BOLD)),
        Span::styled(cell(&label, columns.source), Style::default().fg(theme.source(&record.source, record.kind == Kind::Aur)).add_modifier(Modifier::BOLD)),
        Span::raw(GAP),
    ];
    // The name stays searchable; the matched letters are highlighted. A name too long for
    // the list ends with "…".
    let length = name.chars().count();
    for (position, c) in name.chars().enumerate().take(columns.name) {
        let c = if length > columns.name && position + 1 == columns.name { '…' } else { c };
        let style = if matched.contains(&(position as u32)) { name_style.fg(theme.hl) } else { name_style };
        spans.push(Span::styled(c.to_string(), style));
    }
    spans.push(Span::raw(" ".repeat(columns.name.saturating_sub(length)) + GAP));
    spans.push(Span::styled(cell(&record.version, columns.version), Style::default().fg(if installed { theme.installed } else { theme.dim })));
    let room = width.saturating_sub(columns.end());
    if describe && room > GAP.len() {
        spans.push(Span::styled(cell(&format!("{GAP}{}", text(&record.description)), room), Style::default().fg(theme.dim)));
    }
    let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
    spans.push(Span::raw(" ".repeat(width.saturating_sub(used))));
    let line = Line::from(spans);
    if current { line.style(Style::default().bg(theme.current)) } else { line }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(source: &str, name: &str, installed: bool) -> Record {
        let mut record = Record::new(if source == "aur" { Kind::Aur } else { Kind::Repo }, format!("{source}/{name}"), name, source, "1");
        record.installed = installed;
        record
    }

    /// Matching without a terminal: the same code the Packages menu runs.
    fn matched(records: Vec<Record>, query: &str, filter: Filter, fuzzy: bool) -> Vec<String> {
        let (tx, rx) = channel();
        let (details_tx, search_tx) = spawn_workers(&tx);
        let mut tui = Tui {
            terminal: None, theme: Theme::from_palette(HashMap::new()), panel: Panel { size: 48, hidden: false },
            panel_file: PathBuf::from("/dev/null"), mode: Mode::Summary, before_recipe: Mode::Summary, scroll: 0,
            scroll_key: (String::new(), 0), tx, rx, details_tx, search_tx, aur_info: HashMap::new(), recipes: HashMap::new(),
            catalog: Catalog { records, sync: String::new() }, counts: [0; 3], generation: 0, loading: false,
            foreign_pending: false, load_error: None, matcher: Matcher::new(nucleo::Config::DEFAULT), message: None,
        };
        let mut b = Browse { query: query.into(), filter, ..Default::default() };
        tui.rematch(&mut b, fuzzy);
        let names = b.matched.iter().map(|&i| tui.catalog.records[i].name.clone()).collect();
        std::mem::forget(tui); // Never restore a terminal that was never entered.
        names
    }

    fn sample() -> Vec<Record> {
        vec![record("core", "firefox-esr", false), record("extra", "firefox", true), record("extra", "fx-tool", false),
             record("extra", "Fire Fox", false), record("aur", "firefox-nightly", false)]
    }

    #[test]
    fn exact_mode_is_a_case_insensitive_name_fragment_in_list_order() {
        assert_eq!(matched(sample(), "FIREFOX", Filter::All, false), ["firefox-esr", "firefox", "firefox-nightly"]);
        assert_eq!(matched(sample(), "frfx", Filter::All, false), Vec::<String>::new());
        // No search syntax: a space is a space, as with fzf --exact --no-extended.
        assert_eq!(matched(sample(), "fire fox", Filter::All, false), ["Fire Fox"]);
        assert_eq!(matched(sample(), "^fire", Filter::All, false), Vec::<String>::new());
        assert_eq!(matched(sample(), "", Filter::All, false).len(), 5);
    }

    #[test]
    fn fuzzy_mode_finds_letters_with_gaps_best_match_first() {
        let found = matched(sample(), "frfx", Filter::All, true);
        assert!(found.contains(&"firefox".to_string()) && found.contains(&"firefox-nightly".to_string()));
        assert!(!found.contains(&"fx-tool".to_string()));
        let found = matched(sample(), "firefox", Filter::All, true);
        assert_eq!(found[0], "firefox");
    }

    #[test]
    fn filters_split_the_same_catalog_without_reloading_it() {
        assert_eq!(matched(sample(), "fire", Filter::Installed, false), ["firefox"]);
        assert_eq!(matched(sample(), "fire", Filter::Available, false), ["firefox-esr", "Fire Fox", "firefox-nightly"]);
    }

    #[test]
    fn rows_mark_installed_packages_with_a_symbol_and_a_colour() {
        let theme = Theme::from_palette(HashMap::new());
        let columns = Columns::fit(&[], 100);
        let row = |installed| package_row(&theme, &record("extra", "firefox", installed), false, false, &[], columns, false, 100);
        let text = |line: &Line| line.spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert!(text(&row(true)).starts_with("  ✔ extra"));
        assert!(text(&row(false)).starts_with("    extra"));
        assert_eq!(row(true).spans[2].style.fg, Some(theme.installed));
        assert_eq!(row(true).spans[5].style.fg, Some(theme.installed));
        assert_ne!(row(false).spans[5].style.fg, Some(theme.installed));
        let aur = package_row(&theme, &record("aur", "yay", false), true, true, &[0], columns, false, 100);
        assert!(text(&aur).starts_with("▌+  AUR"));
        assert_eq!(aur.spans[5].style.fg, Some(theme.hl));
        assert_eq!(text(&aur).chars().count(), 100);
    }

    #[test]
    fn columns_fit_the_longest_values_and_never_run_into_each_other() {
        let theme = Theme::from_palette(HashMap::new());
        let text = |line: Line| line.spans.iter().map(|s| s.content.as_ref()).collect::<String>();
        let at = |line: &str, value: &str| line[..line.find(value).unwrap()].chars().count();
        let mut long = record("cachyos-extra-v3", "dotnet-source-build-reference-packages-10.0", false);
        long.version = "10.0.114-2".into();
        long.description = "Reference, targeting and text-only packages".into();
        let mut short = record("extra", "nano", false);
        short.version = "8.7-1".into();
        let records = [long.clone(), short.clone()];

        // With the panel open: no description, every column as wide as its longest value.
        let columns = Columns::fit(&records, 120);
        assert_eq!(columns, Columns { source: 16, name: 43, version: 10 });
        let head = table_header(columns, false, 120);
        let long_row = text(package_row(&theme, &long, false, false, &[], columns, false, 120));
        let short_row = text(package_row(&theme, &short, false, false, &[], columns, false, 120));
        assert!(long_row.contains("cachyos-extra-v3  dotnet-source-build-reference-packages-10.0  10.0.114-2"));
        assert!(!long_row.contains("Reference") && !head.contains("DESCRIPTION"));
        for (title, row, value) in [("PACKAGE", &short_row, "nano"), ("VERSION", &long_row, "10.0.114-2"), ("VERSION", &short_row, "8.7-1")] {
            assert_eq!(at(&head, title), at(row, value), "{title}");
        }
        assert!([&head, &long_row, &short_row].iter().all(|line| line.chars().count() == 120));

        // A narrow list cuts the name with "…" and still keeps the gap before the version.
        let narrow = Columns::fit(&records, 50);
        let row = text(package_row(&theme, &long, false, false, &[], narrow, false, 50));
        assert!(row.contains("…  10.0.114-2") && row.chars().count() == 50, "{row}");
        assert_eq!(at(&table_header(narrow, false, 50), "VERSION"), at(&row, "10.0.114-2"));

        // With the panel hidden the description follows the version, cut to the list.
        let row = text(package_row(&theme, &long, false, false, &[], columns, true, 120));
        assert!(row.contains("10.0.114-2  Reference, targeting") && row.ends_with('…') && row.chars().count() == 120, "{row}");
        assert_eq!(at(&table_header(columns, true, 120), "DESCRIPTION"), at(&row, "Reference"));
    }
}
