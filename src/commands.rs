//! The exact commands handed to pacman, the AUR helper and downgrade. Building them has no side effects.

use crate::catalog::{Kind, Record};
use crate::settings::{Ctx, Gate, Style};
use crate::util::{Res, err, is_executable, valid_name};
use std::path::{Path, PathBuf};

pub const MAX_BATCH: usize = 50;

pub type Command = Vec<String>;

fn command(parts: &[&str]) -> Command {
    parts.iter().map(|s| s.to_string()).collect()
}

/// The bundled makepkg gate: a link to this program, installed next to its VERSION file.
pub fn bundled_wrapper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let wrapper = exe.parent()?.parent()?.join("share/package-menu/makepkg-wrapper");
    is_executable(&wrapper).then_some(wrapper)
}

/// yay has no pre-build hook: with Traur on it runs makepkg through the bundled gate.
pub fn with_wrapper(ctx: &Ctx, wrapper: Option<&Path>, mut cmd: Command) -> Res<Command> {
    if !ctx.traur || ctx.helper.is_empty() || ctx.gate() != Gate::Wrapper {
        return Ok(cmd);
    }
    let Some(wrapper) = wrapper else {
        return err("The bundled makepkg wrapper is missing. Reinstall package-menu.");
    };
    cmd.splice(1..1, ["--makepkg".to_string(), wrapper.to_string_lossy().into_owned()]);
    Ok(cmd)
}

/// Full system update in one command, where the helper cannot be driven per package.
pub fn update_commands(ctx: &Ctx, wrapper: Option<&Path>) -> Res<Vec<Command>> {
    if ctx.helper.is_empty() {
        return Ok(vec![command(&["sudo", "pacman", "-Syu"])]);
    }
    let helper = ctx.helper.as_str();
    Ok(match ctx.style {
        Style::Pacman => vec![command(&[helper, "-Syu", "--repo"]), with_wrapper(ctx, wrapper, command(&[helper, "-Sua"]))?],
        Style::Aura => vec![command(&[helper, "-Syu"]), command(&[helper, "-Au"])],
        Style::Custom => {
            let mut cmd = vec![ctx.helper.clone()];
            cmd.extend(ctx.update_args.iter().cloned());
            vec![with_wrapper(ctx, wrapper, cmd)?]
        }
    })
}

pub fn validate_selection(records: &[Record]) -> Res<Vec<String>> {
    if records.is_empty() {
        return err("No packages selected.");
    }
    if records.len() > MAX_BATCH {
        return err(format!("Select at most {MAX_BATCH} packages at a time; narrow the search first."));
    }
    let mut names = Vec::new();
    for record in records {
        let name = valid_name(&record.name)?.to_string();
        if names.contains(&name) {
            return err("Select only one source/version of each package.");
        }
        names.push(name);
    }
    Ok(names)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Install,
    Reinstall,
    Remove,
    Downgrade,
    /// Alt+T: Traur report of AUR packages, nothing installed.
    Audit,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Install => "INSTALL",
            Action::Reinstall => "REINSTALL",
            Action::Remove => "REMOVE",
            Action::Downgrade => "DOWNGRADE",
            Action::Audit => "TRAUR REPORT",
        }
    }
}

/// Which packages of a selection an action applies to, and why the others are left out.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub action: Action,
    pub targets: Vec<Record>,
    pub excluded: Vec<(String, &'static str)>,
}

pub fn plan(action: Action, records: &[Record], aur_enabled: bool) -> Plan {
    let mut targets = Vec::new();
    let mut excluded = Vec::new();
    for record in records {
        let reason = match action {
            Action::Install if record.installed => Some("already installed; Alt+R reinstalls it"),
            Action::Reinstall | Action::Remove | Action::Downgrade if !record.installed => Some("not installed"),
            Action::Reinstall if record.kind == Kind::Installed && !record.is_aur() => Some("not in the configured repositories or the AUR"),
            Action::Install | Action::Reinstall if record.is_aur() && !aur_enabled => Some("AUR is disabled; choose a helper in Settings"),
            Action::Audit if !record.is_aur() => Some("not an AUR package"),
            _ => None,
        };
        match reason {
            Some(reason) => excluded.push((record.name.clone(), reason)),
            None => targets.push(record.clone()),
        }
    }
    Plan { action, targets, excluded }
}

/// `caches`: pacman's CacheDir entries followed by the helpers' caches; only existing ones are used.
pub fn transaction(ctx: &Ctx, wrapper: Option<&Path>, action: Action, records: &[Record], caches: &[PathBuf]) -> Res<Command> {
    let names = validate_selection(records)?;
    if matches!(action, Action::Install | Action::Reinstall) {
        if records.iter().all(|r| r.kind == Kind::Repo) {
            let mut cmd = command(&["sudo", "pacman", "-S"]);
            if action == Action::Install {
                cmd.push("--needed".into());
            }
            cmd.push("--".into());
            for (record, name) in records.iter().zip(&names) {
                cmd.push(format!("{}/{name}", valid_name(&record.source)?));
            }
            return Ok(cmd);
        }
        if records.iter().all(Record::is_aur) {
            if ctx.helper.is_empty() {
                return err("AUR is disabled. Choose a helper in Settings.");
            }
            let mut cmd = vec![ctx.helper.clone()];
            match ctx.style {
                Style::Aura => cmd.extend(command(&["-A", "--"])),
                Style::Custom => cmd.extend(ctx.install_args.iter().cloned()),
                Style::Pacman if action == Action::Reinstall => cmd.extend(command(&["-S", "--aur", "--"])),
                Style::Pacman => cmd.extend(command(&["-S", "--needed", "--aur", "--"])),
            }
            cmd.extend(names);
            return with_wrapper(ctx, wrapper, cmd);
        }
        return err("Install one source category at a time.");
    }
    if records.iter().any(|r| !r.installed) {
        return err("Choose installed packages for this action.");
    }
    match action {
        Action::Remove => {
            let mut cmd = command(&["sudo", "pacman", "-Rns", "--"]);
            cmd.extend(names);
            Ok(cmd)
        }
        Action::Downgrade => {
            // No cross-repository substitution; includes helper caches explicitly. An explicit
            // --pacman-cache replaces the tool's defaults, so every configured cache is passed.
            let mut cmd = command(&["sudo", "downgrade", "--cached-only", "--ignore=never"]);
            cmd.extend(caches.iter().filter(|cache| cache.is_dir()).map(|cache| format!("--pacman-cache={}", cache.display())));
            cmd.extend(names);
            Ok(cmd)
        }
        _ => err("Unknown package operation."),
    }
}

/// One AUR target of an install, reinstall or update.
pub fn aur_target(ctx: &Ctx, wrapper: Option<&Path>, name: &str, updating: bool) -> Res<Command> {
    // Candidates of an update were selected by the helper's upgrade query, including VCS.
    // Do not let --needed suppress a VCS rebuild with an unchanged version.
    let action = if updating { Action::Reinstall } else { Action::Install };
    transaction(ctx, wrapper, action, &[Record::aur(name)], &[])
}

/// `paru -Qua` / `yay -Qua` lines: "name old -> new [ignored]".
pub fn parse_helper_updates(output: &str) -> Res<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for line in output.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        if !(fields.len() == 4 || fields.len() == 5) || fields[2] != "->" || (fields.len() == 5 && fields[4] != "[ignored]") {
            return err("Could not read the helper's AUR update list.");
        }
        let name = valid_name(fields[0])?.to_string();
        if fields.len() == 4 && !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// `pacman -Qm` lines: "name version".
pub fn parse_foreign(output: &str) -> Res<Vec<(String, String)>> {
    let mut installed = Vec::new();
    for line in output.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() != 2 {
            return err("Could not read installed foreign package versions.");
        }
        installed.push((valid_name(fields[0])?.to_string(), fields[1].to_string()));
    }
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use serde_json::json;

    fn ctx(helper: &str, style: &str, traur: bool) -> Ctx {
        let mut settings = Settings::default();
        settings.set("helper_enabled", json!(helper != "pacman"));
        settings.set("helper", json!(helper));
        settings.set("style", json!(style));
        settings.set("traur_enabled", json!(traur));
        settings.set("install_args", json!(["install", "a b;$(literal)"]));
        settings.set("update_args", json!(["upgrade", "--all"]));
        Ctx::with_lookup(&settings, |_| true).unwrap()
    }

    fn repo(source: &str, name: &str) -> Record {
        Record::new(Kind::Repo, format!("{source}/{name}"), name, source, "1")
    }

    fn installed(name: &str) -> Record {
        let mut record = repo("core", name);
        record.installed = true;
        record
    }

    fn joined(cmd: Res<Command>) -> String {
        cmd.map(|c| c.join(" ")).unwrap_or_else(|e| format!("ERROR {e}"))
    }

    #[test]
    fn repository_packages_go_to_pacman_with_their_repository() {
        let c = ctx("paru", "auto", true);
        assert_eq!(joined(transaction(&c, None, Action::Install, &[repo("core", "bash"), repo("extra", "zsh")], &[])),
                   "sudo pacman -S --needed -- core/bash extra/zsh");
    }

    #[test]
    fn aur_install_follows_the_helper_syntax() {
        let target = [Record::aur("foo")];
        let wrapper = Path::new("/w/makepkg wrapper");
        for (helper, style, wrap, expected) in [
            ("paru", "auto", false, "paru -S --needed --aur -- foo"),
            ("yay", "auto", true, "yay --makepkg /w/makepkg wrapper -S --needed --aur -- foo"),
            ("aura", "auto", false, "aura -A -- foo"),
            ("mytool", "custom", false, "mytool install a b;$(literal) foo"),
            ("paru", "auto", true, "paru -S --needed --aur -- foo"), // paru runs traur prebuild itself.
            ("aura", "auto", true, "aura -A -- foo"),
            ("yay", "custom", true, "yay install a b;$(literal) foo"),
            ("pacman", "auto", false, "ERROR AUR is disabled. Choose a helper in Settings."),
        ] {
            assert_eq!(joined(transaction(&ctx(helper, style, wrap), Some(wrapper), Action::Install, &target, &[])), expected, "{helper}");
        }
        let c = ctx("yay", "auto", true);
        assert_eq!(joined(transaction(&c, None, Action::Install, &target, &[])), "ERROR The bundled makepkg wrapper is missing. Reinstall package-menu.");
        assert_eq!(transaction(&c, Some(wrapper), Action::Install, &target, &[]).unwrap()[2], "/w/makepkg wrapper");
    }

    #[test]
    fn an_update_or_reinstall_target_is_rebuilt_even_when_its_version_is_unchanged() {
        let c = ctx("paru", "auto", false);
        assert_eq!(joined(aur_target(&c, None, "foo-git", true)), "paru -S --aur -- foo-git");
        assert_eq!(joined(aur_target(&c, None, "foo-git", false)), "paru -S --needed --aur -- foo-git");
        assert_eq!(joined(aur_target(&ctx("aura", "auto", false), None, "foo", true)), "aura -A -- foo");
        assert_eq!(joined(transaction(&c, None, Action::Reinstall, &[installed("bash")], &[])), "sudo pacman -S -- core/bash");
    }

    #[test]
    fn a_mixed_selection_says_which_packages_each_action_takes() {
        let mut local = Record::new(Kind::Installed, "installed/old".into(), "old", "local", "1");
        local.installed = true;
        let mut from_aur = local.clone();
        from_aur.name = "yay".into();
        from_aur.source = "aur".into();
        let selection = [installed("bash"), repo("extra", "zsh"), Record::aur("paru"), local, from_aur];
        let names = |p: &Plan| p.targets.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(" ");
        let reasons = |p: &Plan| p.excluded.iter().map(|(n, r)| format!("{n}: {r}")).collect::<Vec<_>>();
        let install = plan(Action::Install, &selection, true);
        assert_eq!(names(&install), "zsh paru");
        assert_eq!(reasons(&install), ["bash: already installed; Alt+R reinstalls it", "old: already installed; Alt+R reinstalls it",
                                       "yay: already installed; Alt+R reinstalls it"]);
        let reinstall = plan(Action::Reinstall, &selection, true);
        assert_eq!(names(&reinstall), "bash yay");
        assert_eq!(reasons(&reinstall), ["zsh: not installed", "paru: not installed", "old: not in the configured repositories or the AUR"]);
        assert_eq!(names(&plan(Action::Remove, &selection, true)), "bash old yay");
        assert_eq!(names(&plan(Action::Downgrade, &selection, true)), "bash old yay");
        assert_eq!(names(&plan(Action::Audit, &selection, true)), "paru yay");
        let pacman_only = plan(Action::Install, &selection, false);
        assert_eq!(names(&pacman_only), "zsh");
        assert!(reasons(&pacman_only).contains(&"paru: AUR is disabled; choose a helper in Settings".to_string()));
    }

    #[test]
    fn remove_and_downgrade_take_installed_packages_only() {
        let c = ctx("paru", "auto", false);
        assert_eq!(joined(transaction(&c, None, Action::Remove, &[installed("a"), installed("b")], &[])), "sudo pacman -Rns -- a b");
        let caches = [PathBuf::from("/"), PathBuf::from("/nonexistent-cache")];
        assert_eq!(joined(transaction(&c, None, Action::Downgrade, &[installed("a")], &caches)),
                   "sudo downgrade --cached-only --ignore=never --pacman-cache=/ a");
        assert_eq!(joined(transaction(&c, None, Action::Remove, &[repo("core", "a")], &[])), "ERROR Choose installed packages for this action.");
        let mut aur_installed = Record::new(Kind::Installed, "installed/yay".into(), "yay", "aur", "1");
        aur_installed.installed = true;
        assert_eq!(joined(transaction(&c, None, Action::Remove, &[aur_installed], &[])), "sudo pacman -Rns -- yay");
    }

    #[test]
    fn selections_are_validated_before_any_command_exists() {
        let c = ctx("paru", "auto", false);
        assert_eq!(joined(transaction(&c, None, Action::Install, &[], &[])), "ERROR No packages selected.");
        let many: Vec<Record> = (0..51).map(|i| repo("core", &format!("p{i}"))).collect();
        assert!(joined(transaction(&c, None, Action::Install, &many, &[])).starts_with("ERROR Select at most 50"));
        assert_eq!(joined(transaction(&c, None, Action::Install, &[repo("core", "a"), repo("extra", "a")], &[])),
                   "ERROR Select only one source/version of each package.");
        assert_eq!(joined(transaction(&c, None, Action::Install, &[repo("core", "a"), Record::aur("b")], &[])),
                   "ERROR Install one source category at a time.");
        assert_eq!(joined(transaction(&c, None, Action::Install, &[repo("core", "--overwrite")], &[])), "ERROR Invalid package/repository name.");
        assert_eq!(joined(transaction(&c, None, Action::Install, &[repo("-x", "a")], &[])), "ERROR Invalid package/repository name.");
    }

    #[test]
    fn full_update_commands_per_helper() {
        let wrapper = Path::new("/w");
        let lines = |c: &Ctx| update_commands(c, Some(wrapper)).map(|v| v.iter().map(|c| c.join(" ")).collect::<Vec<_>>().join(" | "));
        assert_eq!(lines(&ctx("pacman", "auto", false)).unwrap(), "sudo pacman -Syu");
        assert_eq!(lines(&ctx("paru", "auto", false)).unwrap(), "paru -Syu --repo | paru -Sua");
        assert_eq!(lines(&ctx("paru", "auto", true)).unwrap(), "paru -Syu --repo | paru -Sua");
        assert_eq!(lines(&ctx("yay", "auto", true)).unwrap(), "yay -Syu --repo | yay --makepkg /w -Sua");
        assert_eq!(lines(&ctx("aura", "auto", false)).unwrap(), "aura -Syu | aura -Au");
        assert_eq!(lines(&ctx("mytool", "custom", false)).unwrap(), "mytool upgrade --all");
        assert_eq!(lines(&ctx("mytool", "custom", true)).unwrap(), "mytool upgrade --all");
    }

    #[test]
    fn helper_update_list_skips_ignored_packages_and_rejects_anything_else() {
        assert_eq!(parse_helper_updates("a 1 -> 2\nb 1 -> 2 [ignored]\n\na 1 -> 2\nc-git r1 -> r2\n").unwrap(), ["a", "c-git"]);
        for bad in ["a 1 2", "a 1 => 2", "a 1 -> 2 extra", "-x 1 -> 2", ":: Searching AUR for updates..."] {
            assert!(parse_helper_updates(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_foreign("a 1-1\nb 2-1\n").unwrap(), [("a".to_string(), "1-1".to_string()), ("b".to_string(), "2-1".to_string())]);
        assert!(parse_foreign("a\n").is_err());
    }
}
