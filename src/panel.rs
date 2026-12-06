//! Content of the right panel: the same shortcuts in every menu, then what the open menu adds.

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

/// What the open menu adds below the shortcuts every menu shows.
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
    pub accent: Color,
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
    fn plain(&self) -> Style {
        Style::default().fg(self.view.fg)
    }

    fn bold(&self) -> Style {
        self.plain().add_modifier(Modifier::BOLD)
    }

    fn width(&self) -> usize {
        self.view.width.max(24)
    }

    fn blank(&mut self) {
        self.lines.push(Line::default());
    }

    fn heading(&mut self, title: &str) {
        self.blank();
        self.lines.push(Line::styled(title.to_string(), Style::default().fg(self.view.accent).add_modifier(Modifier::BOLD)));
    }

    fn paragraph(&mut self, value: &str) {
        for line in wrap(&text(value), self.width().saturating_sub(2)) {
            self.lines.push(Line::styled(format!("  {line}"), self.plain()));
        }
    }

    fn rows(&mut self, rows: &[(&str, String)], label_width: usize) {
        let indent = label_width + 4;
        for (label, value) in rows {
            let mut labels = wrap(&text(label), label_width);
            let last = labels.pop().unwrap_or_default();
            for line in labels {
                self.lines.push(Line::styled(format!("  {line}"), self.bold()));
            }
            let value = text(value);
            let mut values = wrap(if value.is_empty() { "None" } else { &value }, self.width().saturating_sub(indent)).into_iter();
            self.lines.push(Line::from(vec![
                Span::styled(format!("  {last:<label_width$}  "), self.bold()),
                Span::styled(values.next().unwrap_or_default(), self.plain()),
            ]));
            for line in values {
                self.lines.push(Line::styled(format!("{}{line}", " ".repeat(indent)), self.plain()));
            }
        }
    }

    fn section(&mut self, title: &str, rows: &[(&str, &str)]) {
        self.heading(title);
        let rows: Vec<(&str, String)> = rows.iter().map(|(key, action)| (*key, action.to_string())).collect();
        self.rows(&rows, 12);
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

const COMMON: [&str; 22] = [
    "Version", "Repo version", "Description", "URL", "Architecture", "Licenses", "Groups", "Provides", "Depends On",
    "Optional Deps", "Required By", "Optional For", "Conflicts With", "Replaces", "Download Size",
    "Installed Size", "Packager", "Build Date", "Install Date", "Install Reason", "Install Script", "Validated By",
];
const COMMON_SUMMARY: [&str; 8] = ["Version", "Repo version", "Description", "Licenses", "Depends On", "Installed Size", "Packager", "Required By"];
const AUR: [&str; 12] = [
    "Maintainer", "Votes", "Popularity", "AUR version", "Status", "Make Deps", "Check Deps", "Package Base",
    "Keywords", "Submitted", "Modified", "Package URL",
];

/// One field order and layout for repository, AUR and installed packages; AUR facts below.
fn package_fields(out: &mut Out, fields: &Fields, mode: Mode) {
    let details = mode == Mode::Details;
    let order: &[&str] = if details { &COMMON } else { &COMMON_SUMMARY };
    let aur: &[&str] = if details { &AUR } else { &AUR[..5] };
    let mut selected: Vec<(&str, String)> = order.iter().filter_map(|key| field(fields, key).map(|v| (*key, v.to_string()))).collect();
    if details {
        selected.extend(fields.iter().filter(|(key, _)| {
            !order.contains(&key.as_str()) && !aur.contains(&key.as_str()) && !["Name", "Repository", "Installed From"].contains(&key.as_str())
        }).map(|(key, value)| (key.as_str(), value.clone())));
    }
    out.rows(&selected, 16);
    let selected: Vec<(&str, String)> = aur.iter().filter_map(|key| field(fields, key).map(|v| (*key, v.to_string()))).collect();
    if !selected.is_empty() {
        out.heading("AUR");
        out.rows(&selected, 16);
    }
}

fn aur_details(out: &mut Out, record: &Record, local: Fields) {
    let view = out.view;
    let unavailable = |out: &mut Out, local: &Fields, error: &str| {
        if !local.is_empty() {
            package_fields(out, local, view.mode);
        } else if record.kind != Kind::Installed {
            out.paragraph(&record.description);
        }
        out.blank();
        out.paragraph(&format!("AUR preview unavailable: {}", text(error)));
    };
    let item = match &view.aur {
        Loaded::Pending => return out.paragraph("Loading AUR details…"),
        Loaded::Failed(error) => return unavailable(out, &local, error),
        Loaded::Ready(None) => return unavailable(out, &local, "Package no longer listed in AUR."),
        Loaded::Ready(Some(item)) => item,
    };
    if view.mode == Mode::Recipe {
        match &view.recipe {
            Loaded::Pending => out.paragraph("Loading PKGBUILD…"),
            Loaded::Failed(error) => unavailable(out, &local, error),
            Loaded::Ready(content) => {
                out.heading("PKGBUILD");
                out.paragraph("Read-only preview. Alt+B returns to package details.");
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
        let description = json_text(item.get("Description"));
        set(&mut fields, "Description", if description.is_empty() { record.description.clone() } else { description });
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
    package_fields(out, &fields, view.mode);
}

pub fn render(view: &View) -> Vec<Line<'static>> {
    let mut out = Out { view, lines: Vec::new() };
    // The same in every menu.
    let title = out.bold();
    out.lines.push(Line::styled("KEYBOARD SHORTCUTS", title));
    out.section("Navigation", &[("↑ / ↓", "Move through list"), ("Enter", "Confirm"), ("Esc", "Go back")]);
    out.section("Panel", &[("Alt+P", "Show or hide panel"), ("Shift+←/→", "Resize panel"), ("Shift+↑/↓", "Scroll panel")]);
    // What the open menu adds.
    let record = view.record;
    match view.menu {
        Menu::Packages => {
            out.section("Filter", &[("Alt+1", "All packages"), ("Alt+2", "Installed"), ("Alt+3", "Available")]);
            out.section("Selection", &[("Tab", "Toggle item and move down"), ("Shift+Tab", "Toggle item and move up"),
                                       ("Ctrl+A", "Select all matching packages"), ("Ctrl+D", "Clear selected matches")]);
            out.section("Actions", &[("Enter, Alt+I", "Install"), ("Alt+U", "Uninstall"), ("Alt+R", "Reinstall"), ("Alt+G", "Downgrade")]);
            out.section("Packages", &[("Ctrl+O", "Open settings"), ("Alt+D", "Toggle full package details")]);
            if record.is_some_and(Record::is_aur) {
                let mut aur = vec![("Alt+B", "View AUR PKGBUILD")];
                if view.traur {
                    aur.push(("Alt+T", "Run Traur audit"));
                }
                out.section("AUR", &aur);
            }
        }
        Menu::Main => out.section("Menu", &[("Ctrl+O", "Open settings"), ("Ctrl+A", "Update system")]),
        Menu::Plain | Menu::Settings => {}
    }
    if let Some(error) = view.search_error {
        out.heading("AUR search unavailable");
        out.paragraph(error);
    }
    let Some(record) = record else {
        out.blank();
        if view.empty_list {
            out.lines.push(Line::styled("No matching packages.", out.plain()));
        }
        return out.lines;
    };
    if record.kind == Kind::Menu {
        if !record.description.is_empty() || !record.help.is_empty() {
            out.heading(&text(&record.name));
            if view.menu != Menu::Settings {
                out.paragraph(&record.description);
            }
            out.paragraph(&record.help);
        }
        return out.lines;
    }
    out.heading("Package details");
    for line in wrap(&text(&record.name), out.width().saturating_sub(2)) {
        let bold = out.bold();
        out.lines.push(Line::styled(format!("  {line}"), bold));
    }
    out.rows(&[("Source", record.source.clone()), ("State", if record.installed { "Installed" } else { "Not installed" }.into())], 16);
    if view.mode == Mode::Details && !record.source_detail.is_empty() {
        out.rows(&[("Origin note", record.source_detail.clone())], 16);
    }
    let is_aur = record.is_aur();
    let mut fields = Fields::new();
    if record.kind != Kind::Aur && !(is_aur && view.mode == Mode::Recipe) {
        fields = match (&view.info, record.fields.is_empty()) {
            (_, false) => record.fields.clone(),
            (Some(fields), true) => fields.clone(),
            (None, true) => {
                out.paragraph("Details unavailable: the package is not in the loaded sync databases.");
                return out.lines;
            }
        };
        if field(&fields, "Version").is_none() {
            set(&mut fields, "Version", record.version.clone());
        }
        if field(&fields, "Description").is_none() {
            set(&mut fields, "Description", record.description.clone());
        }
        if is_aur {
            fields.retain(|(key, value)| !(key == "Packager" && value == "Unknown Packager"));
        } else {
            package_fields(&mut out, &fields, view.mode);
        }
    }
    if is_aur {
        aur_details(&mut out, record, fields);
    }
    out.lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn view(record: Option<&Record>, menu: Menu) -> View<'_> {
        View { menu, traur: true, width: 60, mode: Mode::Summary, fg: Color::Reset, accent: Color::Reset, record,
               empty_list: false, search_error: None, info: None, aur: Loaded::Pending, recipe: Loaded::Pending }
    }

    fn plain(view: &View) -> Vec<String> {
        render(view).iter().map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect::<String>().trim_end().to_string()).collect()
    }

    fn keys(lines: &[String]) -> Vec<String> {
        lines.iter().map(|l| l.chars().collect::<Vec<char>>())
            .filter(|c| c.len() > 16 && c[..2] == [' ', ' '] && c[2..14].iter().any(|c| *c != ' ') && c[14..16] == [' ', ' '])
            .map(|c| c[2..14].iter().collect::<String>().trim().to_string()).collect()
    }

    #[test]
    fn every_menu_starts_with_the_same_panel_and_adds_its_own_below() {
        let entry = Record::menu("first", "First", "Value", "What it does");
        let default_end = |lines: &[String]| lines.iter().position(|l| l.contains("Scroll panel")).unwrap();
        let settings = plain(&view(Some(&entry), Menu::Plain));
        let main = plain(&view(Some(&entry), Menu::Main));
        let list = plain(&view(Some(&entry), Menu::Packages));
        let end = default_end(&settings);
        assert_eq!(settings[..=end], main[..=end]);
        assert_eq!(settings[..=end], list[..=end]);
        assert_eq!(keys(&settings[..=end]), ["↑ / ↓", "Enter", "Esc", "Alt+P", "Shift+←/→", "Shift+↑/↓"]);
        assert!(!settings.join("\n").contains("Ctrl+"));
        assert_eq!(keys(&main[end + 1..]), ["Ctrl+O", "Ctrl+A"]);
        assert!(main.contains(&"Menu".to_string()));
        let tail = settings[end + 1..].join("\n");
        assert!(tail.find("First").unwrap() < tail.find("Value").unwrap() && tail.find("Value").unwrap() < tail.find("What it does").unwrap());
        // Settings: the value is on the list; the panel only describes the option.
        let described = plain(&view(Some(&entry), Menu::Settings));
        assert_eq!(described[..=end], settings[..=end]);
        let tail = described[end + 1..].join("\n");
        assert!(tail.contains("First") && tail.contains("What it does") && !tail.contains("Value"));
    }

    #[test]
    fn package_lists_group_shortcuts_and_show_aur_keys_only_for_aur_packages() {
        let aur = Record::aur("foo");
        let lines = plain(&view(Some(&aur), Menu::Packages));
        assert_eq!(keys(&lines)[..23], ["↑ / ↓", "Enter", "Esc", "Alt+P", "Shift+←/→", "Shift+↑/↓",
                                        "Alt+1", "Alt+2", "Alt+3", "Tab", "Shift+Tab", "Ctrl+A", "Ctrl+D",
                                        "Enter, Alt+I", "Alt+U", "Alt+R", "Alt+G", "Ctrl+O", "Alt+D", "Alt+B", "Alt+T", "Source", "State"]);
        let headings: Vec<&String> = lines.iter()
            .filter(|l| ["Navigation", "Panel", "Filter", "Selection", "Actions", "Packages", "AUR"].contains(&l.as_str())).collect();
        assert_eq!(headings, ["Navigation", "Panel", "Filter", "Selection", "Actions", "Packages", "AUR"]);
        let mut no_traur = view(Some(&aur), Menu::Packages);
        no_traur.traur = false;
        assert!(!plain(&no_traur).join("\n").contains("Alt+T"));
        let repo = Record::new(Kind::Repo, "core/bash".into(), "bash", "core", "5");
        let lines = plain(&view(Some(&repo), Menu::Packages)).join("\n");
        assert!(!lines.contains("Alt+B") && !lines.contains("Alt+T"));
    }

    #[test]
    fn an_empty_list_still_explains_the_shortcuts() {
        let mut empty = view(None, Menu::Packages);
        empty.empty_list = true;
        empty.search_error = Some("Using local and cached results. offline");
        let lines = plain(&empty);
        assert_eq!(lines.last().unwrap(), "No matching packages.");
        assert!(lines.contains(&"AUR search unavailable".to_string()));
        assert!(lines.join("\n").contains("Show or hide panel"));
    }

    #[test]
    fn repository_and_aur_details_share_one_layout_with_aur_facts_below() {
        let repo = Record::new(Kind::Repo, "extra/foo".into(), "foo", "extra", "1");
        let info: Fields = [("Repository", "extra"), ("Name", "foo"), ("Version", "1"), ("Description", "d"), ("URL", "u"),
                            ("Licenses", "MIT"), ("Depends On", "glibc"), ("Custom Field", "x")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut repo_view = view(Some(&repo), Menu::Packages);
        repo_view.mode = Mode::Details;
        repo_view.info = Some(info);
        let repo_lines = plain(&repo_view);
        let start = repo_lines.iter().position(|l| l == "Package details").unwrap();
        let labels = |lines: &[String]| lines.iter().filter(|l| l.starts_with("  ") && !l.starts_with("   "))
            .filter_map(|l| l.trim().split("  ").next().map(str::to_string)).collect::<Vec<_>>();
        assert_eq!(labels(&repo_lines[start..]), ["foo", "Source", "State", "Version", "Description", "URL", "Licenses", "Depends On", "Custom Field"]);

        let aur = Record::aur("foo");
        let item = Some(json!({"Name": "foo", "Version": "1", "Description": "d", "URL": "u", "License": ["MIT"], "Depends": ["glibc"],
                               "Maintainer": null, "NumVotes": 3, "Popularity": 0.5, "OutOfDate": 1700000000, "PackageBase": "foo-base",
                               "FirstSubmitted": 1704164640, "LastModified": 0}));
        let mut aur_view = view(Some(&aur), Menu::Packages);
        aur_view.mode = Mode::Details;
        aur_view.aur = Loaded::Ready(&item);
        let aur_lines = plain(&aur_view);
        let start = aur_lines.iter().position(|l| l == "Package details").unwrap();
        let split = aur_lines.iter().rposition(|l| l == "AUR").unwrap();
        assert_eq!(labels(&aur_lines[start..split])[..10],
                   ["foo", "Source", "State", "Version", "Description", "URL", "Licenses", "Groups", "Provides", "Depends On"]);
        assert_eq!(labels(&aur_lines[split + 1..]), ["Maintainer", "Votes", "Popularity", "Status", "Make Deps", "Check Deps", "Package Base",
                                                    "Keywords", "Submitted", "Package URL"]);
        let text = aur_lines.join("\n");
        assert!(text.contains("Maintainer        Orphaned") && text.contains("Flagged out-of-date") && text.contains("2024-01-02T03:04+00:00"));
        assert!(text.contains("Groups            None"));

        aur_view.mode = Mode::Summary;
        let summary = plain(&aur_view);
        let split = summary.iter().rposition(|l| l == "AUR").unwrap();
        assert_eq!(labels(&summary[split + 1..]), ["Maintainer", "Votes", "Popularity", "Status"]);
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
        let lines = plain(&v).join("\n");
        assert!(lines.contains("State             Installed"));
        assert!(lines.contains("Origin note") && lines.contains("Installed Size    1 MiB") && lines.contains("AUR version       2-1"));
        assert!(!lines.contains("Unknown Packager"));
        assert!(lines.contains("Version           1-1"));
    }

    #[test]
    fn missing_aur_data_falls_back_to_what_is_known_and_says_why() {
        let mut aur = Record::aur("foo");
        aur.description = "from the search".into();
        let mut v = view(Some(&aur), Menu::Packages);
        assert!(plain(&v).join("\n").contains("Loading AUR details…"));
        v.aur = Loaded::Failed("offline".into());
        let lines = plain(&v).join("\n");
        assert!(lines.contains("from the search") && lines.contains("AUR preview unavailable: offline"));
        let gone = None;
        v.aur = Loaded::Ready(&gone);
        assert!(plain(&v).join("\n").contains("AUR preview unavailable: Package no longer listed in AUR."));
        let item = Some(json!({"Name": "foo"}));
        v.aur = Loaded::Ready(&item);
        v.mode = Mode::Recipe;
        assert!(plain(&v).join("\n").contains("Loading PKGBUILD…"));
        v.recipe = Loaded::Ready("pkgname=foo\n\tbuild() { :; }\n");
        let lines = plain(&v);
        assert!(lines.contains(&"PKGBUILD".to_string()) && lines.contains(&"pkgname=foo".to_string()) && lines.contains(&"    build() { :; }".to_string()));
    }

    #[test]
    fn long_values_wrap_under_their_column() {
        let repo = Record::new(Kind::Repo, "extra/foo".into(), "foo", "extra", "1");
        let info: Fields = vec![("Description".into(), "word ".repeat(30))];
        let mut v = view(Some(&repo), Menu::Packages);
        v.info = Some(info);
        v.width = 40;
        let lines = plain(&v);
        let at = lines.iter().position(|l| l.starts_with("  Description")).unwrap();
        assert!(lines[at + 1].starts_with(&" ".repeat(20)) && lines[at..at + 3].iter().all(|l| l.chars().count() <= 40));
    }

    #[test]
    fn an_installed_repository_package_shows_its_installed_fields_and_a_newer_repository_version() {
        let mut bash = Record::new(Kind::Repo, "core/bash".into(), "bash", "core", "5.2-2");
        bash.installed = true;
        bash.fields = [("Name", "bash"), ("Version", "5.2-1"), ("Repo version", "5.2-2"), ("Install Reason", "Explicitly installed")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut v = view(Some(&bash), Menu::Packages);
        v.info = Some(vec![("Version".into(), "5.2-2".into())]);
        let lines = plain(&v).join("\n");
        assert!(lines.contains("Version           5.2-1") && lines.contains("Repo version      5.2-2") && lines.contains("State             Installed"));
        v.mode = Mode::Details;
        assert!(plain(&v).join("\n").contains("Install Reason    Explicitly installed"));
    }

    #[test]
    fn timestamps_are_utc() {
        assert_eq!(utc_minutes(0), "1970-01-01T00:00+00:00");
        assert_eq!(utc_minutes(1709251199), "2024-02-29T23:59+00:00");
    }
}
