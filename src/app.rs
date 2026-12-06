//! The menus and the operations they start.

use crate::catalog::Record;
use crate::commands::{Action, bundled_wrapper};
use crate::ops;
use crate::panel::Menu;
use crate::settings::{Ctx, Settings, helper_executable};
use crate::tui::{Browse, MenuKey, Outcome, Tui};
use crate::util::{Error, Res, err, text};
use serde_json::json;
use std::path::{Path, PathBuf};

struct App {
    tui: Tui,
    ctx: Ctx,
    wrapper: Option<PathBuf>,
    browse: Browse,
}

pub fn run(ctx: Ctx, settings_only: bool) -> Res<()> {
    let mut tui = Tui::new(&ctx)?;
    // The package lists load in the background from the start, so Packages opens at once.
    tui.reload(&ctx);
    let mut app = App { tui, ctx, wrapper: bundled_wrapper(), browse: Browse::default() };
    if settings_only { app.settings() } else { app.main_menu() }
}

/// POSIX shell word splitting for helper arguments: quotes and backslashes, nothing is expanded.
pub fn split_words(line: &str) -> Res<Vec<String>> {
    let (mut words, mut word, mut started) = (Vec::new(), String::new(), false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return err("Invalid helper arguments: no closing quotation"),
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\' | '$' | '`')) => word.push(c),
                            Some(c) => {
                                word.push('\\');
                                word.push(c);
                            }
                            None => return err("Invalid helper arguments: no closing quotation"),
                        },
                        Some(c) => word.push(c),
                        None => return err("Invalid helper arguments: no closing quotation"),
                    }
                }
            }
            '\\' => {
                started = true;
                match chars.next() {
                    Some(c) => word.push(c),
                    None => return err("Invalid helper arguments: no escaped character"),
                }
            }
            c if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                started = true;
                word.push(c);
            }
        }
    }
    if started {
        words.push(word);
    }
    Ok(words)
}

fn toggle(on: bool, label: &str) -> String {
    format!("{} {label}", if on { "[x]" } else { "[ ]" })
}

fn settings_records(settings: &Settings) -> Vec<Record> {
    let helper_on = settings.flag("helper_enabled");
    let mut records = vec![Record::menu("helper_enabled", &toggle(helper_on, "Use AUR helper"), if helper_on { "On" } else { "Off" },
        "Search, install and update AUR packages through an AUR helper. Off: repository packages only, with pacman.")];
    if helper_on {
        records.push(Record::menu("helper", "AUR helper settings", &text(settings.text("helper")),
            "Choose the helper: automatic, paru, yay, Aura 4+ or a custom command."));
    }
    let traur_help = "The system traur checks each AUR package before its recipe runs and decides: Trusted and Ok build, \
        Sketchy, Suspicious and inconclusive scans ask first, Malicious is stopped. paru runs traur prebuild itself \
        (traur setup configures it; package-menu offers to run it), yay runs through package-menu's makepkg gate, \
        other helpers get Traur's report first. Off: package-menu scans nothing itself; a paru set up by traur setup \
        still runs traur prebuild.";
    let traur_on = settings.flag("traur_enabled");
    records.push(if ops::traur_available() {
        Record::menu("traur_enabled", &toggle(traur_on, "Use Traur"), "Check AUR packages before they are built", traur_help)
    } else if traur_on {
        Record::menu("traur_enabled", "[x] Use Traur", "Scanner missing: AUR operations stop. Enter turns it off", traur_help)
    } else {
        Record::menu("traur_enabled", "[ ] Use Traur", "Unavailable: traur is not installed (optional)", traur_help)
    });
    let key_status = if std::env::var("VT_API_KEY").is_ok_and(|k| !k.trim().is_empty()) {
        "Environment"
    } else if crate::settings::vt_key_file().is_file() {
        "Configured"
    } else {
        "Not set"
    };
    records.extend([
        Record::menu("vt_key", "VirusTotal API key", key_status,
            "Key for VirusTotal hash lookups, entered hidden and saved with mode 0600. VT_API_KEY overrides it. Files are never uploaded."),
        Record::menu("preview_mode", "Package details", if settings.text("preview_mode") == "details" { "Expanded" } else { "Compact" },
            "How much the panel shows for a package by default. Alt+D switches it for the open list."),
        Record::menu("search_mode", "Search mode", if settings.text("search_mode") == "fuzzy" { "Fuzzy" } else { "Exact" },
            "Exact: the typed text is a part of the package name, in list order. Fuzzy: its letters appear in order, \
             best matches first. Applies to every package list."),
        Record::menu("back", "Back", "", ""),
    ]);
    records
}

impl App {
    fn main_records(&self) -> Vec<Record> {
        let helper = if self.ctx.helper.is_empty() { "pacman".to_string() } else { text(&self.ctx.helper) };
        vec![
            Record::menu("packages", "Packages", if self.ctx.helper.is_empty() { "Repository packages" } else { "Repositories + AUR" },
                "One list of repository, AUR and installed packages: install, uninstall, reinstall, downgrade and inspect them. \
                 Alt+1/2/3 switch between all, installed and available packages."),
            Record::menu("orphans", "Remove orphans", "Remove unused dependencies",
                "Removes packages installed as dependencies that nothing needs any more (pacman -Qdtq). Pacman shows the list and asks first."),
            Record::menu("vt", "VirusTotal", "Check a file/SHA-256; no upload",
                "Looks up the existing VirusTotal report for a file's SHA-256. Files are never uploaded."),
            Record::menu("update", "Update system", &helper,
                "Updates repository packages, then each AUR package on its own, with the selected helper or pacman."),
            Record::menu("settings", "Settings", "Helper, Traur, VirusTotal, details and search",
                "AUR helper, Traur, the VirusTotal key, package details and search mode. Saved for the next start."),
            Record::menu("exit", "Exit", "", ""),
        ]
    }

    fn main_menu(&mut self) -> Res<()> {
        let mut cursor = 0;
        loop {
            let records = self.main_records();
            let id = match self.tui.menu(&self.ctx, "package-menu", &records, Menu::Main, &mut cursor)? {
                None => return Ok(()),
                Some(MenuKey::Settings) => "settings",
                Some(MenuKey::Update) => "update",
                Some(MenuKey::Enter) => records[cursor].id.as_str(),
            };
            let result = match id {
                "packages" => self.packages(),
                "orphans" => self.orphans(),
                "vt" => self.virustotal(),
                "update" => self.update(),
                "settings" => self.settings(),
                _ => return Ok(()),
            };
            self.report(result)?;
        }
    }

    /// Show a failed step in the interface; a cancelled one just returns.
    fn report(&mut self, result: Res<()>) -> Res<()> {
        match result {
            Err(Error::Msg(message)) => self.tui.notice("STOP", &message),
            _ => Ok(()),
        }
    }

    /// Run an operation on the normal terminal, then come back. Its output stays on screen
    /// until Enter when it asks to, and after an error.
    fn operation(&mut self, f: impl FnOnce(&Ctx, Option<&Path>) -> Res<bool>) -> Res<()> {
        let (ctx, wrapper) = (&self.ctx, self.wrapper.as_deref());
        self.tui.suspend(|| {
            let keep = match f(ctx, wrapper) {
                Ok(keep) => keep,
                Err(Error::Interrupted) => {
                    println!("\nCancelled.");
                    false
                }
                Err(error) => {
                    ops::show_error(&error);
                    true
                }
            };
            if keep {
                let _ = ops::pause("package-menu");
            }
        })
    }

    fn packages(&mut self) -> Res<()> {
        loop {
            match self.tui.packages(&self.ctx, &mut self.browse)? {
                None => return Ok(()),
                Some(Outcome::Settings) => {
                    let result = self.settings();
                    self.report(result)?;
                }
                Some(Outcome::Run(plan)) => {
                    self.operation(|ctx, wrapper| ops::perform(ctx, wrapper, &plan))?;
                    if plan.action != Action::Audit {
                        // The installed state changed: read it again, keep the query and filter.
                        self.browse.selected.clear();
                        self.tui.reload(&self.ctx);
                    }
                }
            }
        }
    }

    fn orphans(&mut self) -> Res<()> {
        let names = ops::orphans()?;
        if names.is_empty() {
            return self.tui.notice("Remove orphans", "No unused dependencies.");
        }
        self.operation(|_, _| ops::remove_orphans(&names).map(|()| false))?;
        self.tui.reload(&self.ctx);
        Ok(())
    }

    fn update(&mut self) -> Res<()> {
        self.operation(ops::update_system)?;
        self.tui.reload(&self.ctx);
        Ok(())
    }

    fn virustotal(&mut self) -> Res<()> {
        let Some(value) = self.tui.input("VirusTotal", "File path or SHA-256. Existing reports only; nothing is uploaded.", false)? else {
            return Ok(());
        };
        if value.trim().is_empty() {
            return Ok(());
        }
        let digest = ops::file_digest(&value)?;
        let mut key = ops::vt_key()?;
        if key.is_none() && self.tui.ask("VirusTotal", "Add a VirusTotal API key to see results here? Otherwise only the browser link is shown.")?
            && let Some(entered) = self.tui.input("VirusTotal API key", "API key (hidden, saved owner-only)", true)?
            && !entered.trim().is_empty()
        {
            ops::save_vt_key(&entered)?;
            key = Some(entered.trim().to_string());
        }
        self.operation(|_, _| ops::virustotal(&digest, key.as_deref()).map(|()| true))
    }

    fn apply(&mut self, settings: &Settings) -> Res<()> {
        let ctx = Ctx::new(settings)?;
        let reload = ctx.helper != self.ctx.helper;
        if ctx.details != self.ctx.details {
            self.tui.mode = if ctx.details { crate::panel::Mode::Details } else { crate::panel::Mode::Summary };
        }
        self.ctx = ctx;
        if reload {
            // AUR on, off or another helper: foreign packages are looked up again.
            self.tui.reload(&self.ctx);
        }
        Ok(())
    }

    fn settings(&mut self) -> Res<()> {
        let mut cursor = 0;
        loop {
            let mut settings = Settings::read()?;
            let records = settings_records(&settings);
            if self.tui.menu(&self.ctx, "Settings", &records, Menu::Plain, &mut cursor)?.is_none() {
                return Ok(());
            }
            let id = records[cursor].id.as_str();
            match id {
                "back" => return Ok(()),
                "helper" => {
                    let result = self.helper_menu();
                    self.report(result)?;
                    continue;
                }
                "vt_key" => {
                    if let Some(key) = self.tui.input("VirusTotal API key", "API key (hidden; empty = back)", true)?
                        && !key.trim().is_empty()
                    {
                        let result = ops::save_vt_key(&key);
                        self.report(result)?;
                    }
                    continue;
                }
                // Inactive without the scanner; the entry itself says why.
                "traur_enabled" if !settings.flag(id) && !ops::traur_available() => continue,
                "helper_enabled" | "traur_enabled" => settings.set(id, json!(!settings.flag(id))),
                "preview_mode" => settings.set(id, json!(if settings.text(id) == "details" { "summary" } else { "details" })),
                "search_mode" => settings.set(id, json!(if settings.text(id) == "fuzzy" { "exact" } else { "fuzzy" })),
                _ => continue,
            }
            settings.save()?;
            self.apply(&settings)?;
        }
    }

    fn helper_menu(&mut self) -> Res<()> {
        let helpers = [
            Record::menu("auto", "Automatic", "Use installed paru, yay or Aura; otherwise pacman", ""),
            Record::menu("pacman", "Pacman only", "Repository packages; AUR disabled", ""),
            Record::menu("paru", "Paru", "Install and update AUR packages with paru", ""),
            Record::menu("yay", "Yay", "Install and update AUR packages with yay", ""),
            Record::menu("aura", "Aura 4+", "Install and update AUR packages with aura -A", ""),
            Record::menu("custom", "Custom helper", "Executable and command syntax",
                "Asks for the executable, then for paru/yay syntax, Aura syntax or your own install and update arguments."),
        ];
        let mut cursor = 0;
        if self.tui.menu(&self.ctx, "Settings — AUR helper", &helpers, Menu::Plain, &mut cursor)?.is_none() {
            return Ok(());
        }
        let mut settings = Settings::read()?;
        let mut helper = helpers[cursor].id.clone();
        settings.set("style", json!("auto"));
        if helper == "custom" {
            let Some(executable) = self.tui.input("Custom helper", "Helper executable (empty = back)", false)? else { return Ok(()) };
            if executable.trim().is_empty() {
                return Ok(());
            }
            helper = helper_executable(&json!(executable))?;
            let styles = [
                Record::menu("pacman", "Paru / yay syntax", "-S --needed --aur; -Syu", ""),
                Record::menu("aura", "Aura 4+ syntax", "-A; -Syu then -Au", ""),
                Record::menu("custom", "Custom arguments", "Configure install and update arguments", ""),
            ];
            let mut style = 0;
            if self.tui.menu(&self.ctx, "Helper command syntax", &styles, Menu::Plain, &mut style)?.is_none() {
                return Ok(());
            }
            settings.set("style", json!(styles[style].id));
            if styles[style].id == "custom" {
                let Some(install) = self.tui.input("Custom helper", "AUR install arguments (targets appended)", false)? else { return Ok(()) };
                let Some(update) = self.tui.input("Custom helper", "Full system update arguments", false)? else { return Ok(()) };
                settings.set("install_args", json!(split_words(&install)?));
                settings.set("update_args", json!(split_words(&update)?));
            }
        }
        settings.set("helper_enabled", json!(helper != "pacman"));
        settings.set("helper", json!(helper));
        settings.save()?;
        self.apply(&settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_arguments_split_like_a_shell_without_expansion() {
        assert_eq!(split_words(r#"-S --needed  "a b" 'c d' e\ f "g\"h" $HOME"#).unwrap(),
                   ["-S", "--needed", "a b", "c d", "e f", "g\"h", "$HOME"]);
        assert_eq!(split_words("  ").unwrap(), Vec::<String>::new());
        assert_eq!(split_words("''").unwrap(), [""]);
        assert!(split_words("'open").is_err());
        assert!(split_words("\"open").is_err());
    }

    #[test]
    fn every_setting_explains_what_it_does() {
        let mut settings = Settings::default();
        settings.set("helper_enabled", json!(true));
        let records = settings_records(&settings);
        let ids: Vec<&str> = records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["helper_enabled", "helper", "traur_enabled", "vt_key", "preview_mode", "search_mode", "back"]);
        assert!(records.iter().filter(|r| r.id != "back").all(|r| !r.help.is_empty() && !r.description.is_empty()));
        settings.set("helper_enabled", json!(false));
        assert!(!settings_records(&settings).iter().any(|r| r.id == "helper"));
        let search = |s: &Settings| settings_records(s).into_iter().find(|r| r.id == "search_mode").unwrap().description;
        assert_eq!(search(&settings), "Exact");
        settings.set("search_mode", json!("fuzzy"));
        assert_eq!(search(&settings), "Fuzzy");
    }
}
