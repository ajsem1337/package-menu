//! Package operations. They run on the normal terminal, where pacman, the AUR helper and
//! Traur talk to the user directly; the interface is suspended meanwhile.

use crate::aur;
use crate::commands::{self, Action, Command, Plan, aur_target, parse_foreign, parse_helper_updates, update_commands};
use crate::settings::{Ctx, Gate, Style, vt_key_file};
use crate::util::{Capture, Error, Res, capture, capture_with, err, home, text, valid_name, which, write_private, xdg};
use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub const TRAUR_MISSING: &str = "Traur is not installed. Install the traur package, or turn off Use Traur in Settings.";

/// One line from the terminal. Ctrl+C (an interrupted read) and end of input cancel.
pub fn read_line() -> Res<String> {
    let mut line = Vec::new();
    let mut byte = [0u8];
    loop {
        // Not std's reader: it retries after Ctrl+C instead of cancelling.
        match unsafe { libc::read(0, byte.as_mut_ptr().cast(), 1) } {
            1 if byte[0] == b'\n' => break,
            1 => line.push(byte[0]),
            0 if !line.is_empty() => break,
            _ => return Err(Error::Interrupted),
        }
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

pub fn prompt(message: &str) -> Res<String> {
    print!("{message}");
    let _ = std::io::stdout().flush();
    read_line()
}

pub fn confirm(message: &str) -> Res<bool> {
    Ok(prompt(&format!("{message} [y/N] "))?.trim().eq_ignore_ascii_case("y"))
}

pub fn pause(destination: &str) -> Res<()> {
    prompt(&format!("\nEnter to return to {destination}…")).map(|_| ())
}

pub fn show_error(error: &Error) {
    println!("\nSTOP: {}", text(&error.to_string()));
}

pub fn traur_available() -> bool {
    which("traur").is_some()
}

/// Run a command on the terminal and return its exit status; a signal is an interruption.
fn call(command: &[String]) -> Res<i32> {
    let status = std::process::Command::new(&command[0]).args(&command[1..]).status()
        .map_err(|e| Error::Msg(format!("{}: {e}", command[0])))?;
    status.code().ok_or(Error::Interrupted)
}

pub fn run_transaction(command: &[String], system_update: bool) -> Res<()> {
    match call(command)? {
        0 => Ok(()),
        code => err(format!("{} stopped (exit {code}).", if system_update { "System update" } else { "Package operation" })),
    }
}

/// The configuration paru reads: `$PARU_CONF`, the user's, else the system one (a user file replaces it).
fn paru_config() -> PathBuf {
    if let Some(path) = std::env::var_os("PARU_CONF").filter(|v| !v.is_empty()) {
        return PathBuf::from(path);
    }
    let user = xdg("XDG_CONFIG_HOME", ".config").join("paru/paru.conf");
    if user.exists() { user } else { PathBuf::from("/etc/paru.conf") }
}

/// Whether a paru configuration runs `traur prebuild` (what `traur setup` writes).
pub fn prebuild_configured(content: &str) -> bool {
    let mut section = String::new();
    for line in content.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.to_ascii_lowercase();
            continue;
        }
        if section == "[bin]"
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "PreBuildCommand"
        {
            return value.contains("traur") && value.contains("prebuild");
        }
    }
    false
}

fn paru_scans_before_build() -> bool {
    std::fs::read_to_string(paru_config()).is_ok_and(|content| prebuild_configured(&content))
}

fn require_paru_prebuild() -> Res<()> {
    if paru_scans_before_build() {
        return Ok(());
    }
    println!("\nUse Traur is on, but paru does not run Traur before it builds AUR packages.");
    println!("traur setup adds Traur's pre-build check to paru's configuration; it shows the change and asks first.");
    if confirm("Run traur setup now?")? {
        call(&["traur".into(), "setup".into()])?;
    }
    if !paru_scans_before_build() {
        return err("paru does not run traur prebuild; nothing was built. Run traur setup, or turn off Use Traur in Settings.");
    }
    Ok(())
}

/// Traur must be able to stop an AUR package before its recipe runs.
fn check_before_build(ctx: &Ctx, names: &[String]) -> Res<()> {
    if !traur_available() {
        // An enabled integration without its scanner is never an approval.
        return err(TRAUR_MISSING);
    }
    match ctx.gate() {
        Gate::Paru => require_paru_prebuild(),
        Gate::Wrapper => Ok(()), // The bundled gate asks traur prebuild during the build.
        Gate::Audit => audit(ctx, names, true),
    }
}

/// Install or update one AUR package in its own helper call.
fn run_aur_target(ctx: &Ctx, wrapper: Option<&Path>, name: &str, updating: bool) -> Res<()> {
    let command = aur_target(ctx, wrapper, name, updating)?;
    if ctx.traur {
        check_before_build(ctx, &[name.to_string()])?;
    }
    match call(&command)? {
        0 => Ok(()),
        130 | 143 => Err(Error::Interrupted),
        code => err(format!("AUR package {name} was not {} (exit {code}).", if updating { "updated" } else { "installed" })),
    }
}

/// One helper call per AUR package, so a package Traur stopped does not silently stop
/// unrelated ones. Never fakes a successful makepkg run.
fn run_aur_targets(ctx: &Ctx, wrapper: Option<&Path>, names: &[String], updating: bool) -> Res<()> {
    let mut pending = names.to_vec();
    let mut failed: Vec<String> = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if !pending.contains(name) {
            continue;
        }
        if updating {
            println!("\nUpdating AUR package {}/{}: {name}", index + 1, names.len());
        }
        match run_aur_target(ctx, wrapper, name, updating) {
            Err(Error::Msg(message)) => {
                println!("\nSTOP: {}", text(&message));
                failed.push(name.clone());
                let rest: Vec<String> = names[index + 1..].iter().filter(|n| pending.contains(n)).cloned().collect();
                if !rest.is_empty() && !confirm(&format!("Continue with the remaining {} AUR package(s)?", rest.len()))? {
                    failed.extend(rest);
                    break;
                }
            }
            Err(Error::Interrupted) => return Err(Error::Interrupted),
            Ok(()) if updating => {
                println!("Finished AUR package: {name}");
                if index + 1 < names.len() {
                    // A successful target may have upgraded other targets as dependencies.
                    // Query again before the next one instead of reinstalling it.
                    pending = aur_update_names(ctx)?;
                }
            }
            Ok(()) => {}
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    err(format!("{}{}", if updating { "Not updated: " } else { "Not installed: " }, failed.join(", ")))
}

/// Traur's own pre-build question for a verdict other than Trusted, Ok and Malicious.
/// `None`: Traur reached no verdict.
fn confirm_build(name: &str, tier: Option<&str>) -> bool {
    let question = match tier {
        None => format!("Traur could not conclude for {name} (this is not a verdict). Build it anyway?"),
        Some(tier) => format!("Traur: {name} is {tier}. Build it anyway?"),
    };
    confirm(&format!("\n{question}")).unwrap_or(false)
}

/// Traur's report for AUR packages. `strict`: before building, deciding as `traur prebuild`
/// does: Trusted and Ok proceed, Malicious stops, anything else asks; a failed scan is never a pass.
pub fn audit(ctx: &Ctx, names: &[String], strict: bool) -> Res<()> {
    if !ctx.traur {
        return err("Traur is turned off in Settings.");
    }
    if !traur_available() {
        return err(TRAUR_MISSING);
    }
    for name in names {
        println!("\nTraur: {name}");
        let scanned = (|| -> Res<(Value, i32)> {
            let options = Capture { timeout: 90, accept_report: true, ..Default::default() };
            let (output, code) = capture_with(&["traur", "scan", valid_name(name)?, "--json"], options)?;
            let report: Value = serde_json::from_str(&output).map_err(|e| Error::Msg(e.to_string()))?;
            let tier = report.get("tier").and_then(Value::as_str);
            if !report.is_object() || report.get("status").and_then(Value::as_str) != Some("complete") || tier.is_none()
                || !report.get("signals").is_some_and(Value::is_array)
            {
                return err("Incomplete or invalid Traur report.");
            }
            let score_ok = report.get("score").and_then(Value::as_i64).is_some_and(|s| (0..=100).contains(&s));
            if strict && (report.get("schema_version").and_then(Value::as_i64) != Some(2) || report.get("package").and_then(Value::as_str) != Some(name)
                || !score_ok || !matches!(tier, Some("Trusted" | "Ok" | "Sketchy" | "Suspicious" | "Malicious")) || !(code == 0 || code == 1))
            {
                return err("Incomplete or invalid Traur score.");
            }
            println!("Result: {} — complete", text(tier.unwrap_or_default()));
            if let Some(score) = report.get("score").and_then(Value::as_i64) {
                println!("Trust score: {score} / 100");
            }
            for finding in report["signals"].as_array().into_iter().flatten() {
                if finding.is_object() && !matches!(finding.get("role").and_then(Value::as_str), Some("Fact" | "Provenance")) {
                    println!("  {}", text(finding.get("description").and_then(Value::as_str).unwrap_or("")));
                }
            }
            Ok((report, code))
        })();
        let (report, code) = match scanned {
            Ok(scanned) => scanned,
            Err(Error::Interrupted) => return Err(Error::Interrupted),
            Err(error) => {
                println!("NO VALID AUDIT RESULT: {}", text(&error.to_string()));
                if strict && !confirm_build(name, None) {
                    return err("Traur could not complete the scan. Not confirmed.");
                }
                continue;
            }
        };
        let tier = text(report["tier"].as_str().unwrap_or_default());
        let gate_fired = report.get("override_gate_fired").is_some_and(|v| !v.is_null());
        if !strict || (code == 0 && matches!(tier.as_str(), "Trusted" | "Ok") && !gate_fired) {
            continue;
        }
        if tier == "Malicious" || gate_fired {
            return err(format!("Traur: {name} is Malicious; nothing was built."));
        }
        if !confirm_build(name, Some(&tier)) {
            return err(format!("Traur: {tier}. Not confirmed."));
        }
    }
    if !names.is_empty() {
        println!("\nTraur's report on the AUR package; it does not check the files of a local build.");
    }
    Ok(())
}

fn downgrade_caches() -> Res<Vec<PathBuf>> {
    let mut caches: Vec<PathBuf> = capture(&["pacman-conf", "CacheDir"])?.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    caches.extend([home().join(".cache/paru/clone"), home().join(".cache/yay")]);
    Ok(caches)
}

/// Run a planned package action. Returns true when its output should stay on screen.
pub fn perform(ctx: &Ctx, wrapper: Option<&Path>, plan: &Plan) -> Res<bool> {
    let targets = &plan.targets;
    if plan.action == Action::Audit {
        let names: Vec<String> = targets.iter().map(|r| r.name.clone()).collect();
        audit(ctx, &names, false)?;
        return Ok(true);
    }
    commands::validate_selection(targets)?;
    println!("\n{}", plan.action.label());
    for record in targets {
        println!("  {}   [{}]   {}", record.name, record.source, record.version);
    }
    for (name, reason) in &plan.excluded {
        println!("  not included: {name} — {reason}");
    }
    if matches!(plan.action, Action::Install | Action::Reinstall) {
        let (aur, repositories): (Vec<_>, Vec<_>) = targets.iter().cloned().partition(|r| r.is_aur());
        if !repositories.is_empty() {
            run_transaction(&commands::transaction(ctx, wrapper, plan.action, &repositories, &[])?, false)?;
        }
        let names: Vec<String> = aur.iter().map(|r| r.name.clone()).collect();
        run_aur_targets(ctx, wrapper, &names, plan.action == Action::Reinstall)?;
        return Ok(!aur.is_empty() && ctx.traur);
    }
    let caches = if plan.action == Action::Downgrade { downgrade_caches()? } else { Vec::new() };
    let command = commands::transaction(ctx, wrapper, plan.action, targets, &caches)?;
    if plan.action == Action::Remove {
        println!("Pacman will also show any unused dependencies selected for removal.");
    } else {
        println!("Local cache only. No Arch archive fallback and no automatic IgnorePkg changes.");
        println!("A downgrade can break dependencies; review pacman's transaction.");
    }
    run_transaction(&command, false)?;
    Ok(false)
}

/// Dependencies nothing needs any more, optional ones included.
pub fn orphans() -> Res<Vec<String>> {
    // A single -t excludes packages still required, including optional deps.
    // pacman returns 1 without output when no orphaned dependencies exist.
    let (output, _) = capture_with(&["pacman", "-Qdtq"], Capture { empty_ok: true, ..Default::default() })?;
    let mut names: Vec<String> = Vec::new();
    for name in output.lines().filter(|l| !l.is_empty()) {
        names.push(valid_name(name)?.to_string());
    }
    names.sort();
    Ok(names)
}

pub fn remove_orphans(names: &[String]) -> Res<()> {
    let mut command: Command = ["sudo", "pacman", "-Rns", "--"].map(String::from).to_vec();
    command.extend(names.iter().cloned());
    run_transaction(&command, false)
}

/// AUR packages with an update, as the helper itself sees them.
pub fn aur_update_names(ctx: &Ctx) -> Res<Vec<String>> {
    let empty_ok = Capture { empty_ok: true, timeout: 60, ..Default::default() };
    if ctx.style == Style::Pacman {
        // Paru/yay expose a read-only AUR upgrade query, including devel checks.
        return parse_helper_updates(&capture_with(&[&ctx.helper, "-Qua", "--color", "never"], empty_ok)?.0);
    }
    // Aura/custom helpers do not share Paru/yay's query syntax. Compare AUR versions without
    // running their update command or treating every foreign package as an upgrade.
    let installed = parse_foreign(&capture_with(&["pacman", "-Qm"], empty_ok)?.0)?;
    let metadata = if installed.is_empty() { Vec::new() } else { aur::info(&installed.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>())? };
    let mut names = Vec::new();
    for (name, version) in installed {
        let Some((_, item)) = metadata.iter().find(|(n, _)| *n == name) else { continue };
        let remote = item.get("Version").and_then(Value::as_str).unwrap_or("");
        if remote.is_empty() || remote.contains(char::is_whitespace) {
            return err("Invalid AUR update version.");
        }
        // vercmp handles Arch epochs and package releases.
        let comparison = capture(&["vercmp", remote, &version])?;
        let Ok(comparison) = comparison.trim().parse::<i64>() else { return err("Could not compare AUR package versions.") };
        if comparison > 0 {
            names.push(name);
        }
    }
    Ok(names)
}

/// Update repository packages, then each AUR package on its own. Returns true when the output should stay on screen.
pub fn update_system(ctx: &Ctx, wrapper: Option<&Path>) -> Res<bool> {
    if ctx.helper.is_empty() || ctx.style == Style::Custom {
        // An arbitrary custom update command cannot be safely split or rewritten; its native
        // behaviour stays intact. Compatible helpers can choose Paru/yay or Aura syntax instead.
        let commands = update_commands(ctx, wrapper)?;
        let names = if !ctx.helper.is_empty() && ctx.traur { aur_update_names(ctx)? } else { Vec::new() };
        if !names.is_empty() {
            check_before_build(ctx, &names)?;
        }
        for command in commands {
            println!("Updating system packages...");
            run_transaction(&command, true)?;
        }
        return Ok(!names.is_empty());
    }
    let mut repository: Command = vec![ctx.helper.clone(), "-Syu".into()];
    if ctx.style == Style::Pacman {
        repository.push("--repo".into());
    }
    println!("Updating repository packages...");
    run_transaction(&repository, true)?;
    println!("Checking for AUR updates...");
    let names = aur_update_names(ctx)?;
    if names.is_empty() {
        println!("No AUR updates found.");
        return Ok(false);
    }
    println!("Found {} AUR update(s).", names.len());
    run_aur_targets(ctx, wrapper, &names, true)?;
    Ok(ctx.traur)
}

pub fn file_digest(value: &str) -> Res<String> {
    let value = value.trim();
    if value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(value.to_lowercase());
    }
    let path = match value.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(value),
    };
    if !path.is_file() {
        return err("Enter a regular file path or a SHA-256 digest.");
    }
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    let mut file = std::fs::File::open(&path)?;
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(crate::util::hex(&digest.finalize()))
}

pub fn save_vt_key(key: &str) -> Res<()> {
    let key = key.trim();
    if !(20..=200).contains(&key.chars().count()) || key.contains(char::is_whitespace) {
        return err("Invalid API key format.");
    }
    write_private(&vt_key_file(), key.as_bytes())
}

/// The saved key or `VT_API_KEY`; None when there is neither.
pub fn vt_key() -> Res<Option<String>> {
    if let Ok(key) = std::env::var("VT_API_KEY")
        && !key.trim().is_empty()
    {
        return Ok(Some(key.trim().to_string()));
    }
    let path = vt_key_file();
    if !path.is_file() {
        return Ok(None);
    }
    if path.metadata()?.mode() & 0o077 != 0 {
        return err("VT key file is not private (expected permissions 0600).");
    }
    Ok(Some(std::fs::read_to_string(path)?.trim().to_string()).filter(|k| !k.is_empty()))
}

/// Show an existing VirusTotal report and its link. Nothing is uploaded.
pub fn virustotal(digest: &str, key: Option<&str>) -> Res<()> {
    println!("\nVIRUSTOTAL — existing reports only; files are never uploaded.");
    println!("SHA-256: {digest}");
    let link = format!("https://www.virustotal.com/gui/file/{digest}");
    if let Some(key) = key {
        match aur::vt_lookup(digest, key)? {
            None => println!("UNKNOWN: no existing report. This does NOT mean the file is safe."),
            Some(attributes) => {
                let stats = attributes.get("last_analysis_stats").filter(|s| s.as_object().is_some_and(|o| !o.is_empty()));
                match stats {
                    None => println!("UNKNOWN: report contains no engine results."),
                    Some(stats) => {
                        let count = |key: &str| stats.get(key).and_then(Value::as_i64).unwrap_or(0);
                        println!("Malicious: {}  Suspicious: {}  Undetected: {}", count("malicious"), count("suspicious"), count("undetected"));
                        if let Some(stamp) = attributes.get("last_analysis_date").and_then(Value::as_i64) {
                            println!("Last analysis: {}", crate::panel::utc_minutes(stamp));
                        }
                        println!("No detections is NOT a safety guarantee. This is the existing report, not a new scan.");
                    }
                }
            }
        }
    }
    println!("{link}");
    if confirm("Open the report in your browser?")? {
        let _ = std::process::Command::new("xdg-open").arg(&link).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paru_runs_traur_prebuild_only_from_its_bin_section() {
        for (content, expected) in [
            ("[options]\nBottomUp\n\n[bin]\nPreBuildCommand = /usr/bin/traur prebuild\n", true),
            ("[bin]\nPreBuildCommand = ~/bin/check && traur prebuild\n", true),
            ("[BIN]\n  PreBuildCommand=traur prebuild\n", true),
            ("[options]\nPreBuildCommand = /usr/bin/traur prebuild\n", false), // Not a key paru reads there.
            ("[bin]\nPreBuildCommand = ~/bin/check\n", false),
            ("[bin]\nSudo = doas\n", false),
            ("", false),
        ] {
            assert_eq!(prebuild_configured(content), expected, "{content}");
        }
    }

    #[test]
    fn digests_are_hashed_or_taken_as_given() {
        assert_eq!(file_digest(&"AB".repeat(32)).unwrap(), "ab".repeat(32));
        let path = std::env::temp_dir().join(format!("package-menu-digest-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(file_digest(&path.to_string_lossy()).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(file_digest("/nonexistent"), err("Enter a regular file path or a SHA-256 digest."));
        assert_eq!(file_digest("/"), err("Enter a regular file path or a SHA-256 digest."));
    }

    #[test]
    fn vt_keys_are_checked_before_saving() {
        assert_eq!(save_vt_key("short"), err("Invalid API key format."));
        assert_eq!(save_vt_key(&format!("{} {}", "a".repeat(20), "b")), err("Invalid API key format."));
    }
}
