//! One package catalog for the Packages menu: repository packages, installed packages and
//! AUR search results. Read from pacman and the AUR; nothing here changes the system.

use crate::util::{Capture, Res, capture_with, err, text, valid_name};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Available from a configured repository (maybe installed).
    Repo,
    /// An AUR search result, not installed.
    Aur,
    /// Installed, but not available from a configured repository: from the AUR or local only.
    Installed,
    Menu,
}

pub type Fields = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub source: String,
    pub version: String,
    pub installed: bool,
    /// For menu entries: the current value or a short note.
    pub description: String,
    pub kind: Kind,
    pub source_detail: String,
    /// For menu entries: what the entry does.
    pub help: String,
    /// `pacman -Qi` fields of an installed package.
    pub fields: Fields,
    /// This package's block of `pacman -Si` output in [`Catalog::sync`].
    pub info: Option<Range<usize>>,
}

impl Record {
    pub fn new(kind: Kind, id: String, name: &str, source: &str, version: &str) -> Self {
        Record {
            id, name: name.into(), source: source.into(), version: version.into(), installed: false,
            description: String::new(), kind, source_detail: String::new(), help: String::new(),
            fields: Vec::new(), info: None,
        }
    }

    pub fn menu(id: &str, name: &str, description: &str, help: &str) -> Self {
        let mut record = Record::new(Kind::Menu, id.into(), name, "", "");
        record.description = description.into();
        record.help = help.into();
        record
    }

    pub fn aur(name: &str) -> Self {
        Record::new(Kind::Aur, format!("aur/{name}"), name, "aur", "")
    }

    pub fn is_aur(&self) -> bool {
        self.kind == Kind::Aur || self.source.eq_ignore_ascii_case("aur")
    }

    /// Repositories first, CachyOS repositories next, AUR and local packages last; then by source and name.
    pub fn order(&self) -> (u8, String, String) {
        let source = self.source.to_lowercase();
        let group = if self.is_aur() || self.kind == Kind::Installed { 2 } else if source.starts_with("cachyos") { 1 } else { 0 };
        (group, source, self.name.to_lowercase())
    }

    /// The record as `package-menu --list` prints it.
    pub fn to_json(&self) -> Value {
        let kind = match self.kind {
            Kind::Repo => "repo",
            Kind::Aur => "aur",
            Kind::Installed => "installed",
            Kind::Menu => "menu",
        };
        json!({"id": self.id, "name": self.name, "source": self.source, "version": self.version,
               "description": self.description, "state": if self.installed { "installed" } else { "" }, "kind": kind})
    }
}

/// `pacman -Qi` / `-Si` output: "Key   : value" with indented continuation lines, in pacman's order.
pub fn parse_info(output: &str) -> Fields {
    let mut fields: Fields = Vec::new();
    for line in output.lines() {
        let key = line.find(": ").map(|at| &line[..at]).filter(|key| {
            key.ends_with(char::is_whitespace)
                && key.starts_with(|c: char| c.is_ascii_alphabetic())
                && key.chars().all(|c| c.is_ascii_alphabetic() || c.is_whitespace())
        });
        if let Some(key) = key {
            let value = line[key.len() + 2..].to_string();
            let key = key.trim_end();
            match fields.iter_mut().find(|(existing, _)| existing == key) {
                Some(field) => field.1 = value,
                None => fields.push((key.to_string(), value)),
            }
        } else if line.starts_with(char::is_whitespace) && let Some(last) = fields.last_mut() {
            last.1.push(' ');
            last.1.push_str(line.trim());
        }
    }
    fields
}

pub fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields.iter().find(|(existing, _)| existing == key).map(|(_, value)| value.as_str())
}

/// Blocks of `pacman -Si` / `-Qi` output, separated by blank lines, with their byte ranges.
fn blocks(output: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = None;
    let mut offset = 0;
    let mut lines = output.split_inclusive('\n');
    std::iter::from_fn(move || {
        loop {
            let Some(line) = lines.next() else {
                return start.take().map(|s| s..offset);
            };
            let begin = offset;
            offset += line.len();
            if line.trim().is_empty() {
                if let Some(s) = start.take() {
                    return Some(s..begin);
                }
            } else if start.is_none() {
                start = Some(begin);
            }
        }
    })
}

/// Repository packages from `pacman -Si` with no targets: every package of every sync database,
/// in pacman's repository order. Each record points at its own block for the details panel.
pub fn parse_sync(output: &str) -> Res<Vec<Record>> {
    let mut records = Vec::new();
    for range in blocks(output) {
        let fields = parse_info(&output[range.clone()]);
        let (Some(source), Some(name)) = (field(&fields, "Repository"), field(&fields, "Name")) else { continue };
        let (source, name) = (valid_name(source)?, valid_name(name)?);
        let mut record = Record::new(Kind::Repo, format!("{source}/{name}"), name, source, field(&fields, "Version").unwrap_or("?"));
        record.description = text(field(&fields, "Description").unwrap_or(""));
        record.info = Some(range);
        records.push(record);
    }
    Ok(records)
}

pub fn parse_installed(output: &str) -> Res<Vec<Record>> {
    let mut records = Vec::new();
    for range in blocks(output) {
        let fields = parse_info(&output[range]);
        let Some(name) = field(&fields, "Name") else { continue };
        let name = valid_name(name)?.to_string();
        let source = match field(&fields, "Installed From").map(str::trim) {
            None | Some("") | Some("None") => "local/unknown".to_string(),
            Some(source) => text(source),
        };
        let mut record = Record::new(Kind::Installed, format!("installed/{name}"), &name, &source, field(&fields, "Version").unwrap_or("?"));
        record.description = text(field(&fields, "Description").unwrap_or(""));
        record.installed = true;
        record.fields = fields;
        records.push(record);
    }
    Ok(records)
}

/// Put installed packages on their repository rows. An installed package without a recorded
/// origin takes the repository that has it (repository priority breaks ties); one that no
/// configured repository has stays a row of its own: from the AUR, or local only.
pub fn merge(mut repos: Vec<Record>, installed: Vec<Record>) -> Vec<Record> {
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, record) in repos.iter().enumerate() {
        by_id.insert(record.id.clone(), index);
        by_name.entry(record.name.clone()).or_default().push(index);
    }
    let mut foreign = Vec::new();
    for mut package in installed {
        let unknown = package.source == "local/unknown";
        let row = if unknown {
            by_name.get(&package.name).map(|rows| {
                let exact = rows.iter().copied().find(|&row| repos[row].version == package.version);
                package.source_detail = format!(
                    "{} Installation origin was not recorded; repository priority breaks ties.",
                    if exact.is_some() { "Matching installed version in local sync database." }
                    else { "Currently available in local sync database (version differs)." });
                exact.unwrap_or(rows[0])
            })
        } else {
            by_id.get(&format!("{}/{}", package.source, package.name)).copied()
        };
        match row {
            Some(row) => {
                let repo = &mut repos[row];
                if repo.version != package.version {
                    package.fields.insert(2.min(package.fields.len()), ("Repo version".into(), repo.version.clone()));
                }
                repo.installed = true;
                repo.fields = package.fields;
                repo.source_detail = package.source_detail;
            }
            None => {
                package.source_detail = if unknown {
                    "No recorded origin and not in the configured repositories.".into()
                } else {
                    format!("Installed from {}; no longer in the configured repositories.", package.source)
                };
                package.source = "local".into();
                foreign.push(package);
            }
        }
    }
    repos.extend(foreign);
    repos.sort_by_key(Record::order);
    repos
}

/// Installed packages that no configured repository has, by name: the ones to look up in the AUR.
pub fn foreign_names(records: &[Record]) -> Vec<String> {
    records.iter().filter(|r| r.kind == Kind::Installed).map(|r| r.name.clone()).collect()
}

/// Mark the foreign packages found in the AUR, or say why their origin stays unknown.
pub fn apply_aur(records: &mut [Record], found: &Res<Vec<String>>) {
    for record in records.iter_mut().filter(|r| r.kind == Kind::Installed) {
        match found {
            Ok(names) if names.contains(&record.name) => {
                record.source = "aur".into();
                record.source_detail = "Exact package name found in AUR; installation origin was not recorded.".into();
            }
            Ok(_) => {
                let detail = record.source_detail.trim_end_matches('.').replace("the configured repositories", "the configured repositories or the AUR");
                record.source_detail = format!("{detail}.");
            }
            Err(error) => {
                record.source_detail = format!("Not in configured repositories; AUR lookup unavailable: {}", text(&error.to_string()));
            }
        }
    }
    records.sort_by_key(Record::order);
}

/// Add AUR search results. One that is already installed is the installed package's own row.
pub fn add_aur_results(records: &mut Vec<Record>, results: Vec<Record>) {
    let known: std::collections::HashSet<String> = records.iter()
        .filter(|r| r.kind == Kind::Aur || r.kind == Kind::Installed).map(|r| r.name.clone()).collect();
    let before = records.len();
    records.extend(results.into_iter().filter(|r| !known.contains(&r.name)));
    if records.len() != before {
        records.sort_by_key(Record::order);
    }
}

#[derive(Default)]
pub struct Catalog {
    pub records: Vec<Record>,
    /// `pacman -Si` output; repository records point into it.
    pub sync: String,
}

impl Catalog {
    /// Repository details of a package, read from memory.
    pub fn info(&self, record: &Record) -> Option<Fields> {
        record.info.clone().and_then(|range| self.sync.get(range)).map(parse_info)
    }
}

/// Read every repository package and every installed package: two pacman calls, run together.
pub fn load() -> Res<Catalog> {
    let sync = std::thread::spawn(|| capture_with(&["pacman", "-Si"], Capture { timeout: 120, ..Default::default() }));
    let installed = capture_with(&["pacman", "-Qi"], Capture { timeout: 120, ..Default::default() });
    let Ok(sync) = sync.join() else { return err("Could not read the sync databases.") };
    let (sync, installed) = (sync?.0, installed?.0);
    let records = merge(parse_sync(&sync)?, parse_installed(&installed)?);
    Ok(Catalog { records, sync })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::Error;

    const SYNC: &str = "Repository      : core\nName            : bash\nVersion         : 5.2-2\nDescription     : The GNU Bourne Again shell\n\
        Depends On      : readline  glibc\n                  ncurses\n\n\
        Repository      : extra\nName            : zsh\nVersion         : 5.9-5\nDescription     : Z shell\n\n\
        Repository      : extra\nName            : mystery\nVersion         : 1-1\nDescription     : in extra\n\n\
        Repository      : cachyos\nName            : mystery\nVersion         : 0.9-1\nDescription     : in cachyos\n\n";

    const INSTALLED: &str = "Name            : bash\nVersion         : 5.2-1\nDescription     : shell\nInstalled From  : core\n\
        Install Date    : today\n\n\
        Name            : mystery\nVersion         : 1-1\nDescription     : ?\n\n\
        Name            : aurpkg\nVersion         : 2-1\nInstalled From  : None\n\n\
        Name            : dropped\nVersion         : 3-1\nInstalled From  : extra\n";

    fn catalog() -> Catalog {
        let records = merge(parse_sync(SYNC).unwrap(), parse_installed(INSTALLED).unwrap());
        Catalog { records, sync: SYNC.into() }
    }

    fn row<'a>(catalog: &'a Catalog, id: &str) -> &'a Record {
        catalog.records.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("{id}"))
    }

    #[test]
    fn sync_output_becomes_repository_records_pointing_at_their_details() {
        let catalog = catalog();
        let bash = row(&catalog, "core/bash");
        assert_eq!((bash.version.as_str(), bash.description.as_str()), ("5.2-2", "The GNU Bourne Again shell"));
        let info = catalog.info(bash).unwrap();
        assert_eq!(field(&info, "Depends On"), Some("readline  glibc ncurses"));
        assert_eq!(field(&catalog.info(row(&catalog, "extra/zsh")).unwrap(), "Name"), Some("zsh"));
        assert!(parse_sync("Repository : -x\nName : a\n").is_err());
    }

    #[test]
    fn installed_packages_are_marked_on_their_repository_row_with_their_own_fields() {
        let catalog = catalog();
        let bash = row(&catalog, "core/bash");
        assert!(bash.installed && bash.kind == Kind::Repo);
        assert_eq!(field(&bash.fields, "Install Date"), Some("today"));
        assert_eq!(field(&bash.fields, "Version"), Some("5.2-1"));
        assert_eq!(field(&bash.fields, "Repo version"), Some("5.2-2"));
        assert!(!row(&catalog, "extra/zsh").installed);
        assert_eq!(catalog.records.iter().filter(|r| r.name == "bash").count(), 1);
    }

    #[test]
    fn unknown_origin_takes_the_repository_with_the_same_version() {
        let catalog = catalog();
        let mystery = row(&catalog, "extra/mystery");
        assert!(mystery.installed && mystery.source_detail.starts_with("Matching installed version"));
        assert!(!row(&catalog, "cachyos/mystery").installed);
        assert_eq!(field(&mystery.fields, "Repo version"), None);
    }

    #[test]
    fn packages_no_repository_has_stay_visible_as_local_until_the_aur_says_otherwise() {
        let mut catalog = catalog();
        let local: Vec<&Record> = catalog.records.iter().filter(|r| r.kind == Kind::Installed).collect();
        assert_eq!(local.iter().map(|r| (r.name.as_str(), r.source.as_str())).collect::<Vec<_>>(), [("aurpkg", "local"), ("dropped", "local")]);
        assert_eq!(local[1].source_detail, "Installed from extra; no longer in the configured repositories.");
        assert_eq!(foreign_names(&catalog.records), ["aurpkg", "dropped"]);
        apply_aur(&mut catalog.records, &Ok(vec!["aurpkg".into()]));
        let aurpkg = row(&catalog, "installed/aurpkg");
        assert!(aurpkg.is_aur() && aurpkg.installed);
        assert_eq!(row(&catalog, "installed/dropped").source_detail,
                   "Installed from extra; no longer in the configured repositories or the AUR.");
        let mut failed = self::catalog();
        apply_aur(&mut failed.records, &Err(Error::Msg("offline".into())));
        assert!(row(&failed, "installed/aurpkg").source_detail.ends_with("AUR lookup unavailable: offline"));
        assert_eq!(row(&failed, "installed/aurpkg").source, "local");
    }

    #[test]
    fn aur_results_never_duplicate_an_installed_package() {
        let mut catalog = catalog();
        apply_aur(&mut catalog.records, &Ok(vec!["aurpkg".into()]));
        let count = catalog.records.len();
        let mut new = Record::aur("newpkg");
        new.version = "1".into();
        add_aur_results(&mut catalog.records, vec![Record::aur("aurpkg"), new.clone(), Record::aur("bash")]);
        assert_eq!(catalog.records.len(), count + 2);
        add_aur_results(&mut catalog.records, vec![new]);
        assert_eq!(catalog.records.len(), count + 2);
        assert!(!row(&catalog, "aur/bash").installed);
    }

    #[test]
    fn list_order_is_repositories_cachyos_then_aur_and_local() {
        let catalog = catalog();
        let ids: Vec<&str> = catalog.records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["core/bash", "extra/mystery", "extra/zsh", "cachyos/mystery", "installed/aurpkg", "installed/dropped"]);
    }

    #[test]
    fn info_output_keeps_order_continuations_and_colons_in_values() {
        let fields = parse_info("Name            : foo\nDepends On      : a  b\n                  c\nURL             : https://x: y\nnot a field\n");
        assert_eq!(fields, [("Name".to_string(), "foo".to_string()), ("Depends On".to_string(), "a  b c".to_string()),
                            ("URL".to_string(), "https://x: y".to_string())]);
    }

    #[test]
    fn blocks_handle_missing_final_newline_and_extra_blank_lines() {
        let output = "\n\nA : 1\n\n\nB : 2";
        let parts: Vec<&str> = blocks(output).map(|r| &output[r]).collect();
        assert_eq!(parts, ["A : 1\n", "B : 2"]);
    }
}
