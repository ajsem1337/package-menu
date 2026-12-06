//! User settings (`config.json`, shared with the Python version) and the state derived from them.

use crate::util::{Error, Res, err, has_control, which, write_private, xdg};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub fn config_file() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("package-menu/config.json")
}

pub fn vt_key_file() -> PathBuf {
    crate::util::home().join(".config/package-menu/virustotal.key")
}

pub fn panel_file() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("package-menu/panel")
}

pub fn helper_executable(value: &Value) -> Res<String> {
    let Some(value) = value.as_str() else {
        return err("Enter a helper executable or choose Pacman only.");
    };
    let value = value.trim();
    if value.is_empty() || value.starts_with('-') || has_control(value) {
        return err("Set a valid helper executable or choose Pacman only.");
    }
    Ok(value.to_string())
}

pub fn helper_arguments(value: &Value) -> Res<Vec<String>> {
    let invalid = || err("Helper arguments must be a list of strings without control characters.");
    let Some(list) = value.as_array() else { return invalid() };
    let mut arguments = Vec::new();
    for item in list {
        match item.as_str() {
            Some(argument) if !has_control(argument) => arguments.push(argument.to_string()),
            _ => return invalid(),
        }
    }
    Ok(arguments)
}

/// The file's content over the defaults. Unknown keys are kept and written back.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings(pub Map<String, Value>);

impl Default for Settings {
    fn default() -> Self {
        let Value::Object(map) = json!({
            "helper_enabled": false, "helper": "paru", "style": "auto",
            "install_args": ["-S", "--needed", "--aur", "--"], "update_args": ["-Syu"],
            "traur_enabled": false, "preview_mode": "details",
            "search_mode": "exact",
        }) else { unreachable!() };
        Settings(map)
    }
}

impl Settings {
    pub fn read_from(path: &Path) -> Res<Self> {
        let mut settings = Settings::default();
        if path.exists() {
            let invalid = || Error::Msg(format!("Invalid settings file: {}", path.display()));
            let content = std::fs::read_to_string(path).map_err(|_| invalid())?;
            let Ok(Value::Object(saved)) = serde_json::from_str(&content) else { return Err(invalid()) };
            settings.0.extend(saved);
        }
        // Legacy settings: an external wrapper command, and the optional bundled wrapper that
        // Traur's own pre-build check replaced.
        settings.0.remove("wrapper_command");
        settings.0.remove("wrapper_enabled");
        settings.validate()?;
        Ok(settings)
    }

    pub fn read() -> Res<Self> {
        Self::read_from(&config_file())
    }

    pub fn validate(&self) -> Res<()> {
        for key in ["helper_enabled", "traur_enabled"] {
            if !self.0.get(key).is_some_and(Value::is_boolean) {
                return err(format!("{key} must be true or false."));
            }
        }
        helper_executable(self.0.get("helper").unwrap_or(&Value::Null))?;
        if !["auto", "pacman", "aura", "custom"].contains(&self.text("style")) {
            return err("Unknown helper command style.");
        }
        helper_arguments(self.0.get("install_args").unwrap_or(&Value::Null))?;
        helper_arguments(self.0.get("update_args").unwrap_or(&Value::Null))?;
        if !["details", "summary"].contains(&self.text("preview_mode")) {
            return err("Unknown package details mode.");
        }
        if !["exact", "fuzzy"].contains(&self.text("search_mode")) {
            return err("Unknown search mode.");
        }
        Ok(())
    }

    pub fn save_to(&self, path: &Path) -> Res<()> {
        self.validate()?;
        let mut content = serde_json::to_string_pretty(&self.0).map_err(|e| Error::Msg(e.to_string()))?;
        content.push('\n');
        write_private(path, content.as_bytes())
    }

    pub fn save(&self) -> Res<()> {
        self.save_to(&config_file())
    }

    pub fn flag(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or("")
    }

    pub fn set(&mut self, key: &str, value: Value) {
        self.0.insert(key.to_string(), value);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    /// paru / yay command syntax.
    Pacman,
    Aura,
    Custom,
}

/// How Traur checks an AUR package before its recipe runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gate {
    /// paru runs `traur prebuild` itself once `traur setup` configured it.
    Paru,
    /// yay runs through the bundled makepkg gate, which asks `traur prebuild`.
    Wrapper,
    /// Other helpers: Traur's report on the AUR package first.
    Audit,
}

/// What the running program works with: the settings after resolving the helper.
#[derive(Clone, Debug)]
pub struct Ctx {
    /// Empty: pacman only, AUR disabled.
    pub helper: String,
    pub style: Style,
    pub install_args: Vec<String>,
    pub update_args: Vec<String>,
    pub traur: bool,
    /// Expanded package details by default.
    pub details: bool,
    /// Fuzzy search instead of the exact name fragment.
    pub fuzzy: bool,
}

impl Ctx {
    pub fn new(settings: &Settings) -> Res<Self> {
        Self::with_lookup(settings, |name| which(name).is_some())
    }

    pub fn with_lookup(settings: &Settings, installed: impl Fn(&str) -> bool) -> Res<Self> {
        settings.validate()?;
        let mut helper = if settings.flag("helper_enabled") { settings.text("helper").trim().to_string() } else { "pacman".into() };
        if helper == "auto" {
            helper = ["paru", "yay", "aura"].into_iter().find(|name| installed(name)).unwrap_or("pacman").to_string();
        } else if helper != "pacman" && !installed(&helper) {
            helper = "pacman".into();
        }
        if helper == "pacman" {
            helper.clear();
        }
        let style = match settings.text("style") {
            "aura" => Style::Aura,
            "custom" => Style::Custom,
            "pacman" => Style::Pacman,
            _ if Path::new(&helper).file_name().is_some_and(|name| name == "aura") => Style::Aura,
            _ => Style::Pacman,
        };
        Ok(Ctx {
            helper,
            style,
            install_args: helper_arguments(&settings.0["install_args"])?,
            update_args: helper_arguments(&settings.0["update_args"])?,
            traur: settings.flag("traur_enabled"),
            details: settings.text("preview_mode") == "details",
            fuzzy: settings.text("search_mode") == "fuzzy",
        })
    }

    pub fn gate(&self) -> Gate {
        match Path::new(&self.helper).file_name().and_then(|name| name.to_str()) {
            Some("paru") => Gate::Paru,
            Some("yay") if self.style == Style::Pacman => Gate::Wrapper,
            _ => Gate::Audit,
        }
    }
}

/// Width in percent and visibility of the right panel; one panel for every menu, kept between runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub size: u16,
    pub hidden: bool,
}

impl Panel {
    pub fn read_from(path: &Path) -> Self {
        let content = std::fs::read_to_string(path).unwrap_or_default();
        let fields: Vec<&str> = content.split_whitespace().collect();
        if let [size, hidden @ ("0" | "1")] = fields[..]
            && let Ok(size @ 25..=75) = size.parse::<u16>()
        {
            return Panel { size, hidden: hidden == "1" };
        }
        Panel { size: 48, hidden: false }
    }

    pub fn save_to(&self, path: &Path) {
        // Losing this file only resets the panel; never fail an operation over it.
        let _ = write_private(path, format!("{} {}\n", self.size, u8::from(self.hidden)).as_bytes());
    }

    pub fn resize(&mut self, delta: i16) {
        self.size = (self.size as i16 + delta).clamp(25, 75) as u16;
        self.hidden = false; // Resizing shows a hidden panel.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("package-menu-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_gives_pacman_only_defaults() {
        let settings = Settings::read_from(Path::new("/nonexistent/config.json")).unwrap();
        let ctx = Ctx::with_lookup(&settings, |_| true).unwrap();
        assert_eq!(ctx.helper, "");
        assert!(!ctx.traur && ctx.details && !ctx.fuzzy);
    }

    #[test]
    fn python_config_is_read_unknown_keys_survive_and_legacy_keys_are_dropped() {
        let dir = temp("compat");
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"helper_enabled": true, "helper": "yay", "style": "auto",
            "install_args": ["-S"], "update_args": ["-Syu"], "traur_enabled": true, "wrapper_enabled": true,
            "preview_mode": "summary", "wrapper_command": "x", "future_key": [1]}"#).unwrap();
        let settings = Settings::read_from(&path).unwrap();
        assert!(!settings.0.contains_key("wrapper_command") && !settings.0.contains_key("wrapper_enabled"));
        assert_eq!(settings.text("search_mode"), "exact"); // The Python version never wrote it.
        settings.save_to(&path).unwrap();
        let again = Settings::read_from(&path).unwrap();
        assert_eq!(again, settings);
        assert_eq!(again.0["future_key"], json!([1]));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(std::fs::read_to_string(&path).unwrap().ends_with("}\n"));
        let ctx = Ctx::with_lookup(&again, |name| name == "yay").unwrap();
        assert_eq!((ctx.helper.as_str(), ctx.style, ctx.traur, ctx.details), ("yay", Style::Pacman, true, false));
    }

    #[test]
    fn invalid_files_and_values_are_rejected_with_the_reason() {
        let dir = temp("invalid");
        let path = dir.join("config.json");
        for (content, message) in [
            ("not json", format!("Invalid settings file: {}", path.display())),
            ("[1]", format!("Invalid settings file: {}", path.display())),
            (r#"{"traur_enabled": "yes"}"#, "traur_enabled must be true or false.".to_string()),
            (r#"{"helper_enabled": 1}"#, "helper_enabled must be true or false.".to_string()),
            (r#"{"helper": "-rf"}"#, "Set a valid helper executable or choose Pacman only.".to_string()),
            (r#"{"helper": 3}"#, "Enter a helper executable or choose Pacman only.".to_string()),
            (r#"{"style": "nix"}"#, "Unknown helper command style.".to_string()),
            (r#"{"install_args": ["a\nb"]}"#, "Helper arguments must be a list of strings without control characters.".to_string()),
            (r#"{"update_args": "x"}"#, "Helper arguments must be a list of strings without control characters.".to_string()),
            (r#"{"preview_mode": "big"}"#, "Unknown package details mode.".to_string()),
            (r#"{"search_mode": "regex"}"#, "Unknown search mode.".to_string()),
        ] {
            std::fs::write(&path, content).unwrap();
            assert_eq!(Settings::read_from(&path), err(message), "{content}");
        }
    }

    #[test]
    fn helper_resolution_follows_the_setting_and_what_is_installed() {
        let mut settings = Settings::default();
        settings.set("helper_enabled", json!(true));
        for (helper, style, installed, expected, expected_style) in [
            ("auto", "auto", vec!["yay", "aura"], "yay", Style::Pacman),
            ("auto", "auto", vec!["aura"], "aura", Style::Aura),
            ("auto", "auto", vec![], "", Style::Pacman),
            ("paru", "auto", vec![], "", Style::Pacman),
            ("/opt/x/aura", "auto", vec!["/opt/x/aura"], "/opt/x/aura", Style::Aura),
            ("paru", "aura", vec!["paru"], "paru", Style::Aura),
            ("mytool", "custom", vec!["mytool"], "mytool", Style::Custom),
            ("pacman", "auto", vec!["pacman"], "", Style::Pacman),
        ] {
            settings.set("helper", json!(helper));
            settings.set("style", json!(style));
            let ctx = Ctx::with_lookup(&settings, |name| installed.contains(&name)).unwrap();
            assert_eq!((ctx.helper.as_str(), ctx.style), (expected, expected_style), "{helper} {style}");
        }
        settings.set("helper_enabled", json!(false));
        assert_eq!(Ctx::with_lookup(&settings, |_| true).unwrap().helper, "");
    }

    #[test]
    fn each_helper_gets_the_pre_build_check_it_supports() {
        let mut settings = Settings::default();
        settings.set("helper_enabled", json!(true));
        for (helper, style, gate) in [("paru", "auto", Gate::Paru), ("/usr/bin/paru", "custom", Gate::Paru), ("yay", "auto", Gate::Wrapper),
                                      ("yay", "custom", Gate::Audit), ("aura", "auto", Gate::Audit), ("mytool", "custom", Gate::Audit)] {
            settings.set("helper", json!(helper));
            settings.set("style", json!(style));
            assert_eq!(Ctx::with_lookup(&settings, |_| true).unwrap().gate(), gate, "{helper} {style}");
        }
    }

    #[test]
    fn panel_state_is_shared_with_the_python_version_and_survives_a_broken_file() {
        let dir = temp("panel");
        let path = dir.join("state/package-menu/panel");
        assert_eq!(Panel::read_from(&path), Panel { size: 48, hidden: false });
        let mut panel = Panel { size: 48, hidden: true };
        panel.resize(5);
        assert_eq!(panel, Panel { size: 53, hidden: false });
        panel.hidden = true;
        panel.save_to(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "53 1\n");
        assert_eq!(Panel::read_from(&path), panel);
        for _ in 0..20 {
            panel.resize(5);
        }
        assert_eq!(panel.size, 75);
        for _ in 0..20 {
            panel.resize(-5);
        }
        assert_eq!(panel.size, 25);
        for broken in ["", "999 1\n", "x; rm -rf /\n", "48\n", "48 2\n"] {
            std::fs::write(&path, broken).unwrap();
            assert_eq!(Panel::read_from(&path), Panel { size: 48, hidden: false }, "{broken:?}");
        }
    }
}
