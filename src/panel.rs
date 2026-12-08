//! Content of the right panel: the highlighted entry on top, the keyboard shortcuts at the bottom.

use crate::catalog::{Fields, Kind, Record, field};
use crate::util::{text, wrap};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Summary,
    Details,
    Recipe,
}

/// A value fetched in the background.
#[derive(Clone, Debug, PartialEq)]
pub enum Loaded<T> {
    Pending,
    Ready(T),
    Failed(String),
}

/// The shortcuts the open menu adds to those every menu shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Menu {
    /// The helper choice and command syntax: nothing.
    Plain,
    /// Settings: nothing; the values are on the list, the panel only describes the option.
    Settings,
    /// Ctrl+O and Ctrl+A.
    Main,
    /// Filters, selection, package actions and AUR keys.
    Packages,
}

pub struct View<'a> {
    pub menu: Menu,
    pub traur: bool,
    pub width: usize,
    pub mode: Mode,
    pub fg: Color,
    /// Section headings.
    pub accent: Color,
    /// The name of the highlighted entry.
    pub title: Color,
    /// Field labels and notes.
    pub label: Color,
    /// Titles of shortcut groups.
    pub group: Color,
    /// Separators between sections.
    pub border: Color,
    pub record: Option<&'a Record>,
    pub empty_list: bool,
    pub search_error: Option<&'a str>,
    /// Repository details of a package that is not installed.
    pub info: Option<Fields>,
    /// AUR RPC record; `None` inside: no longer listed.
    pub aur: Loaded<&'a Option<Value>>,
    pub recipe: Loaded<&'a str>,
}

struct Out<'a> {
    view: &'a View<'a>,
    lines: Vec<Line<'static>>,
}

impl Out<'_> {
    fn color(&self, color: Color) -> Style {
        Style::default().fg(color)
    }

    fn plain(&self) -> Style {
        self.color(self.view.fg)
    }

    fn width(&self) -> usize {
        self.view.width.max(24)
    }

    fn blank(&mut self) {
        self.lines.push(Line::default());
    }

    /// Wrapped text, flush left.
    fn text(&mut self, value: &str, style: Style) {
        for line in wrap(&text(value), self.width()) {
            self.lines.push(Line::styled(line, style));
        }
    }

    /// The highlighted entry: its name on top of the panel, bold in its own colour, a blank
    /// line before what follows.
    fn title(&mut self, name: &str) {
        self.rule();
        let style = self.color(self.view.title).add_modifier(Modifier::BOLD);
        self.text(name, style);
        self.blank();
    }

    fn paragraph(&mut self, value: &str) {
        self.text(value, self.plain());
    }

    fn note(&mut self, value: &str) {
        self.text(value, self.color(self.view.label));
    }

    /// A subtle line across the panel between two parts, with space above and below; none
    /// at the very top.
    fn rule(&mut self) {
        if !self.lines.is_empty() {
            let line = Line::styled("─".repeat(self.width()), self.color(self.view.border));
            self.blank();
            self.lines.push(line);
            self.blank();
        }
    }

    fn section(&mut self, title: &str) {
        self.rule();
        let style = self.color(self.view.accent).add_modifier(Modifier::BOLD);
        self.lines.push(Line::styled(title.to_string(), style));
    }

    /// Labels padded to `label_width`, values wrapped under their own column within `width`.
    fn row_lines(&self, rows: &[(&str, String)], label_width: usize, width: usize, label: Style, value: Style) -> Vec<Line<'static>> {
        let indent = label_width + 2;
        let mut lines = Vec::new();
        for (name, content) in rows {
            let mut names = wrap(&text(name), label_width);
            let last = names.pop().unwrap_or_default();
            for line in names {
                lines.push(Line::styled(line, label));
            }
            let content = text(content);
            let mut values = wrap(if content.is_empty() { "None" } else { &content }, width.saturating_sub(indent)).into_iter();
            lines.push(Line::from(vec![
                Span::styled(format!("{last:<label_width$}  "), label),
                Span::styled(values.next().unwrap_or_default(), value),
            ]));
            for line in values {
                lines.push(Line::styled(format!("{}{line}", " ".repeat(indent)), value));
            }
        }
        lines
    }

    /// Package fields: dim labels, values in one column.
    fn rows(&mut self, rows: &[(&str, String)], label_width: usize) {
        let lines = self.row_lines(rows, label_width, self.width(), self.color(self.view.label), self.plain());
        self.lines.extend(lines);
    }

    fn group_lines(&self, group: &Group, key_width: usize, width: usize) -> Vec<Line<'static>> {
        let rows: Vec<(&str, String)> = group.rows.iter().map(|(key, action)| (*key, action.to_string())).collect();
        let mut lines = vec![Line::styled(group.title.to_string(), self.color(self.view.group))];
        lines.extend(self.row_lines(&rows, key_width, width, self.plain().add_modifier(Modifier::BOLD), self.plain()));
        lines
    }

    /// Shortcut groups: pairs side by side when both columns fit the panel without
    /// wrapping, otherwise every group under the previous one. Each column is as wide as
    /// its content; keys line up within a column.
    fn shortcuts(&mut self, groups: &[(Group, Option<Group>)]) {
        let width = self.width();
        let left: Vec<&Group> = groups.iter().map(|(left, _)| left).collect();
        let right: Vec<&Group> = groups.iter().filter_map(|(_, right)| right.as_ref()).collect();
        let (left_key, right_key) = (key_width(&left), key_width(&right));
        // A group without a partner spans the panel and does not widen the left column.
        let left_width = groups.iter().filter(|(_, right)| right.is_some()).map(|(left, _)| left.width(left_key)).max().unwrap_or(0);
        let right_width = right.iter().map(|group| group.width(right_key)).max().unwrap_or(0);
        let two = !right.is_empty() && left_width + GUTTER + right_width <= width;
        // A blank line before every group, the first one included: the groups stand apart
        // from the section heading and from each other.
        if !two {
            let key = left_key.max(right_key);
            for group in groups.iter().flat_map(|(left, right)| std::iter::once(left).chain(right)) {
                self.blank();
                let lines = self.group_lines(group, key, width);
                self.lines.extend(lines);
            }
            return;
        }
        for (left, right) in groups {
            self.blank();
            let Some(right) = right else {
                let lines = self.group_lines(left, left_key, width);
                self.lines.extend(lines);
                continue;
            };
            let mut lefts = self.group_lines(left, left_key, left_width).into_iter();
            let mut rights = self.group_lines(right, right_key, right_width).into_iter();
            loop {
                let (left, right) = (lefts.next(), rights.next());
                if left.is_none() && right.is_none() {
                    break;
                }
                let mut spans = left.map(spans_of).unwrap_or_default();
                if let Some(right) = right {
                    let used: usize = spans.iter().map(Span::width).sum();
                    spans.push(Span::raw(" ".repeat((left_width + GUTTER).saturating_sub(used))));
                    spans.extend(spans_of(right));
                }
                self.lines.push(Line::from(spans));
            }
        }
    }

    fn raw(&mut self, content: &str) {
        let width = self.width();
        for line in content.lines() {
            let line: Vec<char> = line.replace('\t', "    ").chars().collect();
            if line.is_empty() {
                self.blank();
            }
            for chunk in line.chunks(width) {
                self.lines.push(Line::styled(chunk.iter().collect::<String>(), self.plain()));
            }
        }
    }
}

/// Shortcuts under one heading.
struct Group {
    title: &'static str,
    rows: Vec<(&'static str, &'static str)>,
}

fn group(title: &'static str, rows: &[(&'static str, &'static str)]) -> Group {
    Group { title, rows: rows.to_vec() }
}

impl Group {
    /// The columns the group needs without wrapping: its heading or its widest row.
    fn width(&self, key_width: usize) -> usize {
        let row = self.rows.iter().map(|(_, action)| key_width + 2 + action.chars().count()).max().unwrap_or(0);
        row.max(self.title.chars().count())
    }
}

/// Spaces between two columns of shortcuts.
const GUTTER: usize = 3;

fn key_width(groups: &[&Group]) -> usize {
    groups.iter().flat_map(|group| group.rows.iter().map(|(key, _)| key.chars().count())).max().unwrap_or(0)
}

fn label_width(rows: &[(&str, String)]) -> usize {
    rows.iter().map(|(label, _)| label.chars().count()).max().unwrap_or(0)
}

/// The spans of a line with the line's own style applied to each, to join lines side by side.
fn spans_of(line: Line<'static>) -> Vec<Span<'static>> {
    let style = line.style;
    line.spans.into_iter().map(|span| {
        let patched = style.patch(span.style);
        span.style(patched)
    }).collect()
}

fn set(fields: &mut Fields, key: &str, value: String) {
    match fields.iter_mut().find(|(existing, _)| existing == key) {
        Some(field) => field.1 = value,
        None => fields.push((key.to_string(), value)),
    }
}

fn json_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items.iter().map(|item| json_text(Some(item))).collect::<Vec<_>>().join("  "),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// Seconds since the epoch as "2024-01-02T03:04+00:00".
pub fn utc_minutes(stamp: i64) -> String {
    let (days, seconds) = (stamp.div_euclid(86400), stamp.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}+00:00", seconds / 3600, seconds % 3600 / 60)
}

// Package details: short facts first, the licences last. Dependencies: relations to other
// packages, Depends On at the very end. The description is not among the fields: it is
// under the name.
const DETAILS: [&str; 14] = [
    "Version", "Repo version", "Installed Size", "Download Size", "Packager", "Build Date", "Install Date",
    "URL", "Architecture", "Groups", "Install Reason", "Install Script", "Validated By", "Licenses",
];
const DEPENDENCIES: [&str; 9] = [
    "Provides", "Conflicts With", "Replaces", "Required By", "Optional For", "Optional Deps", "Make Deps", "Check Deps", "Depends On",
];
const DETAILS_SUMMARY: [&str; 5] = ["Version", "Repo version", "Installed Size", "Packager", "Licenses"];
const DEPENDENCIES_SUMMARY: [&str; 2] = ["Required By", "Depends On"];
const AUR: [&str; 10] = [
    "Maintainer", "Votes", "Popularity", "AUR version", "Status", "Package Base", "Submitted", "Modified", "Package URL", "Keywords",
];
/// Shown elsewhere (name, description, source) or not at all.
const HIDDEN: [&str; 4] = ["Name", "Description", "Repository", "Installed From"];

/// One layout for repository, AUR and installed packages: Package details (the rows every
/// package has, `base`, then its own facts), AUR information, Dependencies. Values line up
/// in one column across the sections.
fn package_fields(out: &mut Out, base: &[(&'static str, String)], fields: &Fields, mode: Mode) {
    let full = mode == Mode::Details;
    let (details, dependencies): (&[&str], &[&str]) = if full { (&DETAILS, &DEPENDENCIES) } else { (&DETAILS_SUMMARY, &DEPENDENCIES_SUMMARY) };
    let aur: &[&str] = if full { &AUR } else { &AUR[..5] };
    let pick = |keys: &[&'static str]| -> Vec<(&'static str, String)> {
        keys.iter().filter_map(|key| field(fields, key).map(|v| (*key, v.to_string()))).collect()
    };
    let mut facts: Vec<(&str, String)> = base.to_vec();
    let mut own = pick(details);
    let licences = own.iter().position(|(key, _)| *key == "Licenses").map(|at| own.remove(at));
    facts.extend(own);
    if full {
        // Fields without a place of their own: after the short facts, before the licences.
        facts.extend(fields.iter().filter(|(key, _)| ![details, dependencies, aur, &HIDDEN].iter().any(|keys| keys.contains(&key.as_str())))
            .map(|(key, value)| (key.as_str(), value.clone())));
    }
    facts.extend(licences);
    let aur = pick(aur);
    let dependencies = pick(dependencies);
    let width = label_width(&facts).max(label_width(&aur)).max(label_width(&dependencies));
    out.section("Package details");
    out.rows(&facts, width);
    if !aur.is_empty() {
        out.section("AUR information");
        out.rows(&aur, width);
    }
    if !dependencies.is_empty() {
        out.section("Dependencies");
        out.rows(&dependencies, width);
    }
}

fn base_rows(out: &mut Out, base: &[(&'static str, String)]) {
    out.section("Package details");
    out.rows(base, label_width(base));
}

fn aur_details(out: &mut Out, record: &Record, base: &[(&'static str, String)], local: Fields) {
    let view = out.view;
    let unavailable = |out: &mut Out, local: &Fields, error: &str| {
        if local.is_empty() {
            base_rows(out, base);
        } else {
            package_fields(out, base, local, view.mode);
        }
        out.note(&format!("AUR preview unavailable: {}", text(error)));
    };
    let item = match &view.aur {
        Loaded::Pending => {
            base_rows(out, base);
            return out.note("Loading AUR details…");
        }
        Loaded::Failed(error) => return unavailable(out, &local, error),
        Loaded::Ready(None) => return unavailable(out, &local, "Package no longer listed in AUR."),
        Loaded::Ready(Some(item)) => item,
    };
    if view.mode == Mode::Recipe {
        match &view.recipe {
            Loaded::Pending => {
                base_rows(out, base);
                out.note("Loading PKGBUILD…");
            }
            Loaded::Failed(error) => unavailable(out, &local, error),
            Loaded::Ready(content) => {
                base_rows(out, base);
                out.section("PKGBUILD");
                out.note("Read-only preview. Alt+B returns to package details.");
                out.blank();
                out.raw(content);
            }
        }
        return;
    }
    let mut fields = local;
    if record.kind != Kind::Installed {
        let version = json_text(item.get("Version"));
        set(&mut fields, "Version", if version.is_empty() { record.version.clone() } else { version });
        for (label, key) in [("Licenses", "License"), ("Depends On", "Depends"), ("URL", "URL"), ("Groups", "Groups"), ("Provides", "Provides"),
                             ("Optional Deps", "OptDepends"), ("Conflicts With", "Conflicts"), ("Replaces", "Replaces")] {
            set(&mut fields, label, json_text(item.get(key)));
        }
    }
    let or = |value: String, fallback: &str| if value.is_empty() { fallback.to_string() } else { value };
    set(&mut fields, "Maintainer", or(json_text(item.get("Maintainer")), "Orphaned"));
    set(&mut fields, "Votes", or(json_text(item.get("NumVotes")), "?"));
    set(&mut fields, "Popularity", or(json_text(item.get("Popularity")), "?"));
    let version = json_text(item.get("Version"));
    if record.kind == Kind::Installed && !version.is_empty() && version != record.version {
        set(&mut fields, "AUR version", version);
    }
    if item.get("OutOfDate").is_some_and(|flag| !flag.is_null() && flag.as_i64() != Some(0)) {
        set(&mut fields, "Status", "Flagged out-of-date".into());
    }
    if view.mode == Mode::Details {
        for (label, key) in [("Make Deps", "MakeDepends"), ("Check Deps", "CheckDepends"), ("Package Base", "PackageBase"), ("Keywords", "Keywords")] {
            set(&mut fields, label, json_text(item.get(key)));
        }
        set(&mut fields, "Package URL", format!("https://aur.archlinux.org/packages/{}", record.name));
        for (label, key) in [("Submitted", "FirstSubmitted"), ("Modified", "LastModified")] {
            if let Some(stamp) = item.get(key).and_then(Value::as_i64).filter(|&stamp| stamp != 0) {
                set(&mut fields, label, utc_minutes(stamp));
            }
        }
    }
    package_fields(out, base, &fields, view.mode);
}

/// The highlighted package: name and description on top, then its sections.
fn package(out: &mut Out, record: &Record) {
    let view = out.view;
    out.title(&record.name);
    let description = [Some(record.description.clone()), view.info.as_ref().and_then(|info| field(info, "Description").map(str::to_string)),
                       match &view.aur { Loaded::Ready(Some(item)) => Some(json_text(item.get("Description"))), _ => None }]
        .into_iter().flatten().map(|value| text(&value)).find(|value| !value.is_empty());
    match description {
        Some(description) => out.paragraph(&description),
        None if record.is_aur() && view.aur == Loaded::Pending => out.note("Loading AUR details…"),
        None => out.note("No description."),
    }
    let mut base = vec![("Source", record.source.clone()), ("State", if record.installed { "Installed" } else { "Not installed" }.into())];
    if view.mode == Mode::Details && !record.source_detail.is_empty() {
        base.push(("Origin note", record.source_detail.clone()));
    }
    let is_aur = record.is_aur();
    let mut fields = Fields::new();
    if record.kind != Kind::Aur && !(is_aur && view.mode == Mode::Recipe) {
        fields = match (&view.info, record.fields.is_empty()) {
            (_, false) => record.fields.clone(),
            (Some(fields), true) => fields.clone(),
            (None, true) => {
                base_rows(out, &base);
                return out.note("Details unavailable: the package is not in the loaded sync databases.");
            }
        };
        if field(&fields, "Version").is_none() {
            set(&mut fields, "Version", record.version.clone());
        }
        if is_aur {
            fields.retain(|(key, value)| !(key == "Packager" && value == "Unknown Packager"));
        } else {
            package_fields(out, &base, &fields, view.mode);
        }
    }
    if is_aur {
        aur_details(out, record, &base, fields);
    }
}

/// The panel in every menu: what the highlighted entry is on top, the keyboard shortcuts
/// at the bottom.
pub fn render(view: &View) -> Vec<Line<'static>> {
    let mut out = Out { view, lines: Vec::new() };
    if let Some(error) = view.search_error {
        out.section("AUR search unavailable");
        out.note(error);
    }
    match view.record {
        None if view.empty_list => {
            out.rule();
            out.paragraph("No matching packages.");
        }
        None => {}
        Some(record) if record.kind == Kind::Menu => {
            if !record.description.is_empty() || !record.help.is_empty() {
                out.title(&record.name);
                // Settings: the value is on the list; the panel only describes the option.
                if view.menu != Menu::Settings {
                    out.paragraph(&record.description);
                }
                out.paragraph(&record.help);
            }
        }
        Some(record) => package(&mut out, record),
    }
    out.section("Keyboard shortcuts");
    let mut groups = vec![(group("Navigation", &[("↑ / ↓", "Move through list"), ("Enter", "Confirm"), ("Esc", "Go back")]),
                           Some(group("Panel", &[("Alt+P", "Toggle panel"), ("Shift+←/→", "Resize"), ("Shift+↑/↓", "Scroll")])))];
    match view.menu {
        Menu::Packages => {
            groups.push((group("Filter", &[("Alt+1", "All packages"), ("Alt+2", "Installed"), ("Alt+3", "Available")]),
                         Some(group("Selection", &[("Tab", "Toggle and move down"), ("Shift+Tab", "Toggle and move up"),
                                                   ("Ctrl+A", "Select matching"), ("Ctrl+D", "Deselect matching")]))));
            groups.push((group("Actions", &[("Enter, Alt+I", "Install"), ("Alt+U", "Uninstall"), ("Alt+R", "Reinstall"), ("Alt+G", "Downgrade")]),
                         Some(group("Packages", &[("Ctrl+O", "Settings"), ("Alt+D", "Toggle full details")]))));
            if view.record.is_some_and(Record::is_aur) {
                let mut aur = group("AUR", &[("Alt+B", "View PKGBUILD")]);
                if view.traur {
                    aur.rows.push(("Alt+T", "Run Traur audit"));
                }
                groups.push((aur, None));
            }
        }
        Menu::Main => groups.push((group("Menu", &[("Ctrl+O", "Settings"), ("Ctrl+A", "Update system")]), None)),
        Menu::Plain | Menu::Settings => {}
    }
    out.shortcuts(&groups);
    out.lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn view(record: Option<&Record>, menu: Menu) -> View<'_> {
        View { menu, traur: true, width: 60, mode: Mode::Summary, fg: Color::Reset, accent: Color::Reset, title: Color::Reset,
               label: Color::Reset, group: Color::Reset, border: Color::Reset, record, empty_list: false, search_error: None, info: None, aur: Loaded::Pending, recipe: Loaded::Pending }
    }

    fn plain(view: &View) -> Vec<String> {
        render(view).iter().map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect::<String>().trim_end().to_string()).collect()
    }

    fn is_rule(line: &str) -> bool {
        !line.is_empty() && line.chars().all(|c| c == '─')
    }

    /// Labels of one-column rows: the label flush left, two or more spaces, the value.
    fn keys(lines: &[String]) -> Vec<String> {
        lines.iter().filter(|l| !l.starts_with(' ')).filter_map(|l| l.split_once("  ").map(|(key, _)| key.to_string())).collect()
    }

    fn value(lines: &[String], label: &str) -> Option<String> {
        lines.iter().find_map(|l| l.strip_prefix(label)?.strip_prefix("  ").map(|rest| rest.trim().to_string()))
    }

    /// Where the values start, for every row with a label.
    fn value_columns(lines: &[String]) -> Vec<usize> {
        lines.iter().filter(|l| !l.starts_with(' ')).filter_map(|l| {
            let (label, rest) = l.split_once("  ")?;
            Some(label.chars().count() + 2 + rest.len() - rest.trim_start().len())
        }).collect()
    }

    /// The lines under a section heading, up to the space before the next separator.
    fn section<'a>(lines: &'a [String], title: &str) -> &'a [String] {
        let start = lines.iter().position(|l| l == title).unwrap_or_else(|| panic!("no {title} in {lines:#?}")) + 1;
        let mut end = lines[start..].iter().position(|l| is_rule(l)).map_or(lines.len(), |end| start + end);
        while end > start && lines[end - 1].is_empty() {
            end -= 1;
        }
        &lines[start..end]
    }

    /// Section headings in order: the first line after each separator and its blank line.
    fn sections(lines: &[String]) -> Vec<String> {
        lines.iter().enumerate().filter(|(_, l)| is_rule(l)).map(|(at, _)| {
            assert!(lines[at - 1].is_empty() && lines[at + 1].is_empty(), "no space around the separator at {at}");
            lines[at + 2].clone()
        }).collect()
    }

    #[test]
    fn every_menu_shows_the_entry_on_top_and_the_shortcuts_at_the_bottom() {
        let entry = Record::menu("first", "First", "Value", "What it does");
        // Narrow enough for one column everywhere.
        let narrow = |menu| View { width: 40, ..view(Some(&entry), menu) };
        let [plain_menu, main, list, settings] = [Menu::Plain, Menu::Main, Menu::Packages, Menu::Settings].map(|menu| plain(&narrow(menu)));
        for lines in [&plain_menu, &main, &list, &settings] {
            assert_eq!(lines[..2], ["First", ""]);
            assert_eq!(sections(lines), ["Keyboard shortcuts"]);
            assert_eq!(keys(section(lines, "Keyboard shortcuts"))[..6], ["↑ / ↓", "Enter", "Esc", "Alt+P", "Shift+←/→", "Shift+↑/↓"]);
        }
        assert_eq!(plain_menu[..4], ["First", "", "Value", "What it does"]);
        assert!(!plain_menu.join("\n").contains("Ctrl+"));
        assert_eq!(keys(section(&main, "Keyboard shortcuts"))[6..], ["Ctrl+O", "Ctrl+A"]);
        assert!(main.contains(&"Menu".to_string()));
        // Settings: the value is on the list; the panel only describes the option.
        assert_eq!(settings[..3], ["First", "", "What it does"]);
        assert!(!settings.contains(&"Value".to_string()));
    }

    #[test]
    fn package_lists_group_shortcuts_and_show_aur_keys_only_for_aur_packages() {
        let aur = Record::aur("foo");
        let mut v = view(Some(&aur), Menu::Packages);
        v.width = 40;
        let lines = plain(&v);
        let shortcuts = section(&lines, "Keyboard shortcuts");
        assert_eq!(keys(shortcuts), ["↑ / ↓", "Enter", "Esc", "Alt+P", "Shift+←/→", "Shift+↑/↓", "Alt+1", "Alt+2", "Alt+3",
                                     "Tab", "Shift+Tab", "Ctrl+A", "Ctrl+D", "Enter, Alt+I", "Alt+U", "Alt+R", "Alt+G", "Ctrl+O", "Alt+D",
                                     "Alt+B", "Alt+T"]);
        let headings: Vec<&String> = shortcuts.iter().filter(|l| !l.is_empty() && !l.contains("  ")).collect();
        assert_eq!(headings, ["Navigation", "Panel", "Filter", "Selection", "Actions", "Packages", "AUR"]);
        // One column: every action starts in the same column; a blank line before every
        // group, the first one included.
        let columns = value_columns(shortcuts);
        assert!(columns.len() == 21 && columns.iter().all(|&c| c == columns[0]), "{columns:?}");
        assert!(shortcuts[0].is_empty() && shortcuts[1] == "Navigation");
        assert_eq!(shortcuts.iter().filter(|l| l.is_empty()).count(), 7);
        v.traur = false;
        assert!(!plain(&v).join("\n").contains("Alt+T"));
        let repo = Record::new(Kind::Repo, "core/bash".into(), "bash", "core", "5");
        let lines = plain(&view(Some(&repo), Menu::Packages)).join("\n");
        assert!(!lines.contains("Alt+B") && !lines.contains("Alt+T"));
    }

    #[test]
    fn shortcuts_sit_in_two_columns_when_they_fit_and_in_one_otherwise() {
        // A long name wraps within the panel too.
        let aur = Record::aur("dotnet-source-build-reference-packages-10.0");
        let actions = ["Move through list", "Toggle panel", "All packages", "Toggle and move down", "Deselect matching",
                       "Install", "Toggle full details", "View PKGBUILD", "Run Traur audit"];
        let mut layouts = Vec::new();
        for width in 24..=160 {
            let mut v = view(Some(&aur), Menu::Packages);
            v.width = width;
            let lines = plain(&v);
            assert!(lines.iter().all(|l| l.chars().count() <= width), "{width}");
            assert!(lines.iter().filter(|l| is_rule(l)).all(|l| l.chars().count() == width), "{width}");
            let shortcuts = section(&lines, "Keyboard shortcuts");
            let two = shortcuts.iter().any(|l| l.starts_with("Navigation") && l.ends_with("Panel"));
            layouts.push(two);
            if !two {
                assert!(shortcuts.contains(&"Navigation".to_string()) && shortcuts.contains(&"Panel".to_string()));
                continue;
            }
            // Pairs side by side, the right column in one place, nothing wrapped, AUR alone.
            let at = |heading: &str| shortcuts.iter().find(|l| l.ends_with(heading) && l.len() > heading.len())
                .map(|l| l[..l.len() - heading.len()].chars().count()).unwrap();
            let right = at("Panel");
            assert_eq!(at("Selection"), right);
            assert_eq!(at("Packages"), right);
            for key in ["Alt+P", "Tab", "Shift+Tab", "Ctrl+O"] {
                let line = shortcuts.iter().find(|l| l.contains(&format!("   {key}  "))).unwrap();
                assert_eq!(line[..line.find(&format!("   {key}  ")).unwrap()].chars().count() + 3, right, "{key}");
            }
            assert!(shortcuts.iter().any(|l| l.starts_with("Filter") && l.ends_with("Selection")));
            assert!(shortcuts.iter().any(|l| l.starts_with("Actions") && l.ends_with("Packages")));
            assert!(shortcuts.contains(&"AUR".to_string()));
            assert!(actions.iter().all(|action| shortcuts.iter().any(|l| l.contains(action))));
        }
        // One column below some width, two from there on; the usual panel width has two.
        let first = layouts.iter().position(|&two| two).unwrap();
        assert!(first > 0 && layouts[first..].iter().all(|&two| two) && first + 24 <= 70, "{first}");
    }

    #[test]
    fn an_empty_list_still_explains_the_shortcuts() {
        let mut empty = view(None, Menu::Packages);
        empty.empty_list = true;
        empty.search_error = Some("Using local and cached results. offline");
        let lines = plain(&empty);
        assert_eq!(lines[..2], ["AUR search unavailable", "Using local and cached results. offline"]);
        assert_eq!(sections(&lines), ["No matching packages.", "Keyboard shortcuts"]);
        assert!(lines.join("\n").contains("Toggle panel"));
        // With a package the notice stays on top, set off from the name by a separator.
        let repo = Record::new(Kind::Repo, "extra/foo".into(), "foo", "extra", "1");
        let mut v = view(Some(&repo), Menu::Packages);
        v.search_error = Some("offline");
        v.info = Some(vec![("Version".into(), "1".into())]);
        let lines = plain(&v);
        assert!(lines[0] == "AUR search unavailable" && is_rule(&lines[3]) && lines[5] == "foo" && lines[6].is_empty());
    }

    #[test]
    fn name_and_description_on_top_then_details_aur_information_dependencies_and_shortcuts() {
        let aur = Record::aur("foo");
        let item = Some(json!({"Name": "foo", "Version": "1", "Description": "d", "License": ["MIT"], "Depends": ["glibc"],
                               "Maintainer": "someone", "NumVotes": 3, "Popularity": 0.5}));
        let mut v = view(Some(&aur), Menu::Packages);
        v.aur = Loaded::Ready(&item);
        let lines = plain(&v);
        // The name, a blank line, the description.
        assert!(lines[0] == "foo" && lines[1].is_empty() && lines[2] == "d" && lines[3].is_empty() && lines[4] == "─".repeat(60));
        assert_eq!(sections(&lines), ["Package details", "AUR information", "Dependencies", "Keyboard shortcuts"]);
        assert_eq!(keys(section(&lines, "Package details")), ["Source", "State", "Version", "Licenses"]);
        assert_eq!(keys(section(&lines, "AUR information")), ["Maintainer", "Votes", "Popularity"]);
        assert_eq!(keys(section(&lines, "Dependencies")), ["Depends On"]);
        // The name bold in its own colour, no background or underline; section headings bold
        // in the accent colour; labels, group titles and separators each in their own colour.
        let mut styled = view(Some(&aur), Menu::Packages);
        styled.aur = Loaded::Ready(&item);
        (styled.fg, styled.accent, styled.title, styled.label, styled.group, styled.border) =
            (Color::White, Color::Magenta, Color::Red, Color::Gray, Color::Blue, Color::DarkGray);
        let rendered = render(&styled);
        let style = |at: usize| rendered[at].style.patch(rendered[at].spans[0].style);
        let bold = |at: usize| style(at).add_modifier.contains(Modifier::BOLD);
        assert_eq!((style(0).fg, style(0).bg, bold(0)), (Some(Color::Red), None, true));
        assert!(!style(0).add_modifier.contains(Modifier::UNDERLINED) && rendered[0].width() == 3);
        assert_eq!(style(2).fg, Some(Color::White));
        assert_eq!(style(4).fg, Some(Color::DarkGray));
        assert_eq!((style(6).fg, bold(6)), (Some(Color::Magenta), true));
        assert_eq!((style(7).fg, rendered[7].spans[1].style.fg), (Some(Color::Gray), Some(Color::White)));
        let lines = plain(&styled);
        let group = lines.iter().position(|l| l == "Navigation").unwrap();
        assert!(lines[group - 1].is_empty() && lines[group - 2] == "Keyboard shortcuts");
        assert_eq!((style(group).fg, bold(group)), (Some(Color::Blue), false));

        let mut pending = Record::aur("bar");
        pending.description = String::new();
        let lines = plain(&view(Some(&pending), Menu::Packages));
        assert_eq!(lines[..3], ["bar", "", "Loading AUR details…"]);
        let item = Some(json!({"Name": "bar"}));
        let mut v = view(Some(&pending), Menu::Packages);
        v.aur = Loaded::Ready(&item);
        assert_eq!(plain(&v)[..3], ["bar", "", "No description."]);
    }

    #[test]
    fn repository_and_aur_packages_share_one_layout_with_values_in_one_column() {
        let repo = Record::new(Kind::Repo, "extra/foo".into(), "foo", "extra", "1");
        let info: Fields = [("Repository", "extra"), ("Name", "foo"), ("Version", "1"), ("Description", "d"), ("URL", "u"),
                            ("Licenses", "MIT"), ("Depends On", "glibc"), ("Custom Field", "x")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut repo_view = view(Some(&repo), Menu::Packages);
        repo_view.mode = Mode::Details;
        repo_view.info = Some(info);
        let repo_lines = plain(&repo_view);
        assert_eq!(repo_lines[..3], ["foo", "", "d"]);
        assert_eq!(sections(&repo_lines), ["Package details", "Dependencies", "Keyboard shortcuts"]);
        // A field without a place of its own comes after the short facts, before the licences.
        let details = section(&repo_lines, "Package details");
        assert_eq!(keys(details), ["Source", "State", "Version", "URL", "Custom Field", "Licenses"]);
        let columns: Vec<usize> = value_columns(details).into_iter().chain(value_columns(section(&repo_lines, "Dependencies"))).collect();
        assert!(columns.iter().all(|&c| c == "Custom Field".len() + 2), "{columns:?}");

        let aur = Record::aur("foo");
        let item = Some(json!({"Name": "foo", "Version": "1", "Description": "d", "URL": "u", "License": ["MIT"], "Depends": ["glibc"],
                               "Maintainer": null, "NumVotes": 3, "Popularity": 0.5, "OutOfDate": 1700000000, "PackageBase": "foo-base",
                               "MakeDepends": ["cargo"], "FirstSubmitted": 1704164640, "LastModified": 0}));
        let mut aur_view = view(Some(&aur), Menu::Packages);
        aur_view.mode = Mode::Details;
        aur_view.aur = Loaded::Ready(&item);
        let lines = plain(&aur_view);
        assert_eq!(sections(&lines), ["Package details", "AUR information", "Dependencies", "Keyboard shortcuts"]);
        let details = section(&lines, "Package details");
        let facts = section(&lines, "AUR information");
        let dependencies = section(&lines, "Dependencies");
        assert_eq!(keys(details), ["Source", "State", "Version", "URL", "Groups", "Licenses"]);
        assert_eq!(keys(facts), ["Maintainer", "Votes", "Popularity", "Status", "Package Base", "Submitted", "Package URL", "Keywords"]);
        assert_eq!(keys(dependencies), ["Provides", "Conflicts With", "Replaces", "Optional Deps", "Make Deps", "Check Deps", "Depends On"]);
        let columns: Vec<usize> = [details, facts, dependencies].iter().flat_map(|lines| value_columns(lines)).collect();
        assert!(columns.iter().all(|&c| c == columns[0]), "{columns:?}");
        assert_eq!(value(&lines, "Maintainer").as_deref(), Some("Orphaned"));
        assert_eq!(value(&lines, "Status").as_deref(), Some("Flagged out-of-date"));
        assert_eq!(value(&lines, "Submitted").as_deref(), Some("2024-01-02T03:04+00:00"));
        assert_eq!(value(&lines, "Make Deps").as_deref(), Some("cargo"));
        assert_eq!(value(&lines, "Groups").as_deref(), Some("None"));

        aur_view.mode = Mode::Summary;
        let summary = plain(&aur_view);
        assert_eq!(keys(section(&summary, "AUR information")), ["Maintainer", "Votes", "Popularity", "Status"]);
        assert_eq!(keys(section(&summary, "Package details")), ["Source", "State", "Version", "Licenses"]);
        assert_eq!(keys(section(&summary, "Dependencies")), ["Depends On"]);
    }

    #[test]
    fn short_facts_come_first_and_long_lists_last_with_depends_on_at_the_end() {
        // Every field pacman shows for an installed package, in pacman's own order, with a
        // long licence list as for linux-firmware.
        let licences = (1..=40).map(|n| format!("LicenseRef-firmware-{n}")).collect::<Vec<_>>().join(" ");
        let pacman = ["Name", "Version", "Description", "Architecture", "URL", "Licenses", "Groups", "Provides", "Depends On",
                      "Optional Deps", "Required By", "Optional For", "Conflicts With", "Replaces", "Installed Size", "Packager",
                      "Build Date", "Install Date", "Install Reason", "Install Script", "Validated By"];
        let mut record = Record::new(Kind::Repo, "core/foo".into(), "foo", "core", "2-1");
        record.installed = true;
        record.fields = pacman.iter().map(|key| (key.to_string(), if *key == "Licenses" { licences.clone() } else { format!("{key} value") })).collect();
        record.fields.insert(2, ("Repo version".into(), "2-2".into()));
        record.fields.push(("Download Size".into(), "1 MiB".into()));
        let mut v = view(Some(&record), Menu::Packages);
        v.mode = Mode::Details;
        let lines = plain(&v);
        let details = section(&lines, "Package details");
        assert_eq!(keys(details), ["Source", "State", "Version", "Repo version", "Installed Size", "Download Size", "Packager", "Build Date",
                                   "Install Date", "URL", "Architecture", "Groups", "Install Reason", "Install Script", "Validated By",
                                   "Licenses"]);
        let dependencies = section(&lines, "Dependencies");
        assert_eq!(keys(dependencies), ["Provides", "Conflicts With", "Replaces", "Required By", "Optional For", "Optional Deps", "Depends On"]);
        // Nothing is left out or cut: the long list wraps in full under its column.
        let words: Vec<&str> = details.iter().flat_map(|l| l.split_whitespace()).collect();
        assert!((1..=40).all(|n| words.contains(&format!("LicenseRef-firmware-{n}").as_str())));
        assert!(details.iter().skip_while(|l| !l.starts_with("Licenses")).count() > 20);
        assert!(dependencies.last().unwrap().starts_with("Depends On"));
        assert_eq!(value(dependencies, "Depends On").as_deref(), Some("Depends On value"));

        v.mode = Mode::Summary;
        let summary = plain(&v);
        assert_eq!(keys(section(&summary, "Package details")), ["Source", "State", "Version", "Repo version", "Installed Size", "Packager", "Licenses"]);
        assert_eq!(keys(section(&summary, "Dependencies")), ["Required By", "Depends On"]);
    }

    #[test]
    fn installed_aur_package_shows_local_facts_and_the_newer_aur_version() {
        let mut record = Record::new(Kind::Installed, "installed/foo".into(), "foo", "aur", "1-1");
        record.installed = true;
        record.source_detail = "Exact package name found in AUR; installation origin was not recorded.".into();
        record.fields = [("Name", "foo"), ("Version", "1-1"), ("Packager", "Unknown Packager"), ("Installed Size", "1 MiB")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let item = Some(json!({"Name": "foo", "Version": "2-1", "NumVotes": 1, "Popularity": 0}));
        let mut v = view(Some(&record), Menu::Packages);
        v.mode = Mode::Details;
        v.aur = Loaded::Ready(&item);
        let lines = plain(&v);
        assert_eq!(value(&lines, "State").as_deref(), Some("Installed"));
        assert!(value(&lines, "Origin note").is_some());
        assert_eq!(value(&lines, "Installed Size").as_deref(), Some("1 MiB"));
        assert_eq!(value(section(&lines, "AUR information"), "AUR version").as_deref(), Some("2-1"));
        assert_eq!(value(&lines, "Version").as_deref(), Some("1-1"));
        assert!(!lines.join("\n").contains("Unknown Packager"));
    }

    #[test]
    fn missing_aur_data_falls_back_to_what_is_known_and_says_why() {
        let mut aur = Record::aur("foo");
        aur.description = "from the search".into();
        let mut v = view(Some(&aur), Menu::Packages);
        assert!(plain(&v).contains(&"Loading AUR details…".to_string()));
        v.aur = Loaded::Failed("offline".into());
        let lines = plain(&v);
        assert!(lines[2] == "from the search" && lines.contains(&"AUR preview unavailable: offline".to_string()));
        let gone = None;
        v.aur = Loaded::Ready(&gone);
        assert!(plain(&v).join("\n").contains("AUR preview unavailable: Package no longer listed in AUR."));
        let item = Some(json!({"Name": "foo"}));
        v.aur = Loaded::Ready(&item);
        v.mode = Mode::Recipe;
        assert!(plain(&v).contains(&"Loading PKGBUILD…".to_string()));
        v.recipe = Loaded::Ready("pkgname=foo\n\tbuild() { :; }\n");
        let lines = plain(&v);
        assert_eq!(sections(&lines), ["Package details", "PKGBUILD", "Keyboard shortcuts"]);
        let recipe = section(&lines, "PKGBUILD");
        assert!(recipe.contains(&"pkgname=foo".to_string()) && recipe.contains(&"    build() { :; }".to_string()));
    }

    #[test]
    fn long_values_wrap_under_their_column() {
        let repo = Record::new(Kind::Repo, "extra/foo".into(), "foo", "extra", "1");
        let info: Fields = vec![("Description".into(), "text ".repeat(20)), ("Depends On".into(), "word ".repeat(30))];
        let mut v = view(Some(&repo), Menu::Packages);
        v.info = Some(info);
        v.width = 40;
        let lines = plain(&v);
        assert!(lines[0] == "foo" && lines[1].is_empty() && lines[2..5].iter().all(|l| l.starts_with("text") && l.chars().count() <= 40)
                && lines[5].is_empty() && is_rule(&lines[6]));
        let at = lines.iter().position(|l| l.starts_with("Depends On")).unwrap();
        let column = lines[at].find("word").unwrap();
        assert!(lines[at + 1].starts_with(&" ".repeat(column)) && lines[at + 1][column..].starts_with("word"));
        assert!(lines[at..at + 3].iter().all(|l| l.chars().count() <= 40));
    }

    #[test]
    fn an_installed_repository_package_shows_its_installed_fields_and_a_newer_repository_version() {
        let mut bash = Record::new(Kind::Repo, "core/bash".into(), "bash", "core", "5.2-2");
        bash.installed = true;
        bash.fields = [("Name", "bash"), ("Version", "5.2-1"), ("Repo version", "5.2-2"), ("Install Reason", "Explicitly installed")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut v = view(Some(&bash), Menu::Packages);
        v.info = Some(vec![("Version".into(), "5.2-2".into())]);
        let lines = plain(&v);
        assert_eq!(value(&lines, "Version").as_deref(), Some("5.2-1"));
        assert_eq!(value(&lines, "Repo version").as_deref(), Some("5.2-2"));
        assert_eq!(value(&lines, "State").as_deref(), Some("Installed"));
        v.mode = Mode::Details;
        assert_eq!(value(&plain(&v), "Install Reason").as_deref(), Some("Explicitly installed"));
    }

    #[test]
    fn timestamps_are_utc() {
        assert_eq!(utc_minutes(0), "1970-01-01T00:00+00:00");
        assert_eq!(utc_minutes(1709251199), "2024-02-29T23:59+00:00");
    }
}
