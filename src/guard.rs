//! makepkg gate for yay: Traur's own `traur prebuild` decides before makepkg reads the recipe.
//!
//! yay has no pre-build hook and Traur's makepkg wrapper lets `--nobuild` (prepare(), pkgver())
//! and `--verifysource` run before it scans. This gate covers every call that reads the
//! PKGBUILD; the verdict, the questions and the blocking policy are Traur's. paru does not need
//! it: there `traur setup` makes paru run `traur prebuild` itself. This is a scanner gate, not a
//! sandbox. The helper runs this program in place of makepkg (`--makepkg`).

use crate::util::{hex, home, is_executable, which, xdg};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

const REAL_MAKEPKG: &str = "/usr/bin/makepkg";
const SHORT_OPTIONS: &str = "AcCdD:efFghiLmop:rRsSV";
const LONG_OPTIONS: &[&str] = &[
    "allsource", "check", "clean", "cleanbuild", "config=", "dir=", "force", "geninteg",
    "help", "holdver", "ignorearch", "install", "key=", "log", "noarchive", "nobuild",
    "nocolor", "nocheck", "nodeps", "noextract", "noprepare", "nosign", "packagelist",
    "printsrcinfo", "repackage", "rmdeps", "sign", "skipchecksums", "skipinteg",
    "skippgpcheck", "source", "syncdeps", "verifysource", "version", "asdeps",
    "noconfirm", "needed", "noprogressbar",
];
const SKIPPED_DIRS: [&str; 3] = [".git", "src", "pkg"];

#[derive(Debug, Clone, PartialEq)]
pub struct Blocked(pub String);

type Gate<T> = Result<T, Blocked>;
/// Parsed options (name, value) and the remaining arguments.
type Parsed = (Vec<(String, String)>, Vec<String>);

fn blocked<T>(message: impl Into<String>) -> Gate<T> {
    Err(Blocked(message.into()))
}

impl From<std::io::Error> for Blocked {
    fn from(error: std::io::Error) -> Self {
        Blocked(error.to_string())
    }
}

/// A user interrupt (Ctrl+C) while Traur ran: nothing is built and nothing is reported as a denial.
#[derive(Debug)]
enum Stop {
    Blocked(Blocked),
    Interrupted,
}

impl From<Blocked> for Stop {
    fn from(error: Blocked) -> Self {
        Stop::Blocked(error)
    }
}

impl From<std::io::Error> for Stop {
    fn from(error: std::io::Error) -> Self {
        Stop::Blocked(error.into())
    }
}

pub fn safe_text(value: &str) -> String {
    value.chars().take(800).map(|c| if matches!(c as u32, 0..=0x1f | 0x7f..=0x9f) { '?' } else { c }).collect()
}

/// GNU getopt: options may follow operands, `--` ends them, long options may be abbreviated.
pub fn getopt(argv: &[String]) -> Result<Parsed, String> {
    let mut options = Vec::new();
    let mut trailing = Vec::new();
    let mut index = 0;
    while index < argv.len() {
        let argument = &argv[index];
        index += 1;
        if argument == "--" {
            trailing.extend_from_slice(&argv[index..]);
            break;
        }
        if let Some(long) = argument.strip_prefix("--") {
            let (name, attached) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            let exact = LONG_OPTIONS.iter().find(|o| o.trim_end_matches('=') == name);
            let candidates: Vec<&&str> = LONG_OPTIONS.iter().filter(|o| o.starts_with(name)).collect();
            let option = match (exact, candidates.as_slice()) {
                (Some(option), _) => option,
                (None, [option]) => *option,
                (None, []) => return Err(format!("option --{name} not recognized")),
                _ => return Err(format!("option --{name} not a unique prefix")),
            };
            let full = option.trim_end_matches('=');
            let value = if option.ends_with('=') {
                match attached {
                    Some(value) => value,
                    None if index < argv.len() => {
                        index += 1;
                        argv[index - 1].clone()
                    }
                    None => return Err(format!("option --{full} requires argument")),
                }
            } else if attached.is_some() {
                return Err(format!("option --{full} must not have an argument"));
            } else {
                String::new()
            };
            options.push((format!("--{full}"), value));
        } else if argument.len() > 1 && argument.starts_with('-') {
            let cluster: Vec<char> = argument[1..].chars().collect();
            let mut at = 0;
            while at < cluster.len() {
                let letter = cluster[at];
                at += 1;
                let Some(position) = SHORT_OPTIONS.find(letter).filter(|_| letter != ':') else {
                    return Err(format!("option -{letter} not recognized"));
                };
                let mut value = String::new();
                if SHORT_OPTIONS[position + 1..].starts_with(':') {
                    if at < cluster.len() {
                        value = cluster[at..].iter().collect();
                        at = cluster.len();
                    } else if index < argv.len() {
                        value = argv[index].clone();
                        index += 1;
                    } else {
                        return Err(format!("option -{letter} requires argument"));
                    }
                }
                options.push((format!("-{letter}"), value));
            }
        } else {
            trailing.push(argument.clone());
        }
    }
    Ok((options, trailing))
}

/// Parse options without sourcing the PKGBUILD, including metadata calls.
/// `None`: a help or version call that reads no recipe.
pub fn request_directory(argv: &[String], cwd: &Path) -> Gate<Option<PathBuf>> {
    let (options, trailing) = match getopt(argv) {
        Ok(parsed) => parsed,
        Err(error) => return blocked(format!("Unsupported makepkg arguments: {error}")),
    };
    if options.iter().any(|(option, _)| ["-h", "--help", "-V", "--version"].contains(&option.as_str())) {
        return Ok(None);
    }
    let mut directory = cwd.to_path_buf();
    let mut script = "PKGBUILD".to_string();
    let fakeroot = options.iter().any(|(option, _)| option == "-F");
    // yay downloads with --verifysource --skippgpcheck and verifies signatures in its
    // next call (--nobuild), where skipping them stays blocked.
    let verify_only = options.iter().any(|(option, _)| option == "--verifysource");
    for (option, value) in &options {
        match option.as_str() {
            "-D" | "--dir" if !fakeroot => directory = cwd.join(value),
            "-p" => script = value.clone(),
            "--skipchecksums" | "--skipinteg" => return blocked("Source integrity/signature checks must not be disabled."),
            "--skippgpcheck" if !verify_only => return blocked("Source integrity/signature checks must not be disabled."),
            _ => {}
        }
    }
    // makepkg accepts environment overrides after options. Do not accept overrides
    // that can select a different input file or executable after the scan.
    const ALLOWED: [&str; 8] = ["CFLAGS", "CXXFLAGS", "CPPFLAGS", "LDFLAGS", "MAKEFLAGS", "RUSTFLAGS", "CC", "CXX"];
    for argument in &trailing {
        let name = argument.split('=').next().unwrap_or("");
        if !argument.contains('=') || !ALLOWED.contains(&name.trim_end_matches('+')) {
            return blocked(format!("Unsupported makepkg environment override: {}", safe_text(name)));
        }
    }
    let directory = directory.canonicalize()?;
    let candidate = directory.join(&script);
    if candidate != directory.join("PKGBUILD") {
        return blocked("Alternate build scripts are not covered; use the standard PKGBUILD filename.");
    }
    if !candidate.exists() {
        return blocked(format!("No PKGBUILD in {}", safe_text(&directory.to_string_lossy())));
    }
    if candidate.symlink_metadata()?.file_type().is_symlink() || !candidate.is_file() {
        return blocked("PKGBUILD must be a regular, non-symlink file.");
    }
    Ok(Some(directory))
}

fn times(info: &std::fs::Metadata) -> String {
    format!("{}:{}", info.mtime() as i128 * 1_000_000_000 + info.mtime_nsec() as i128,
            info.ctime() as i128 * 1_000_000_000 + info.ctime_nsec() as i128)
}

/// Detect input edits during scanning; never reuse a pass by package name.
pub fn fingerprint(directory: &Path, include_times: bool) -> Gate<String> {
    let mut digest = Sha256::new();
    let mut count = 0;
    walk(directory, directory, include_times, &mut digest, &mut count)?;
    Ok(hex(&digest.finalize()))
}

fn walk(directory: &Path, parent: &Path, include_times: bool, digest: &mut Sha256, count: &mut usize) -> Gate<()> {
    let mut names = Vec::new();
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(parent)? {
        let entry = entry?;
        let name = entry.file_name();
        let is_dir = entry.path().is_dir(); // Follows links, as the directory listing is classified.
        // Generated build outputs are not AUR recipes. They are NOT claimed to
        // have been audited by this gate; downloaded/upstream code is a limitation.
        if is_dir && parent == directory && SKIPPED_DIRS.iter().any(|skipped| name == *skipped) {
            continue;
        }
        if is_dir && !entry.file_type()?.is_symlink() {
            dirs.push(name.clone());
        }
        names.push(name);
    }
    names.sort();
    dirs.sort();
    for name in names {
        let mut path = parent.join(&name);
        let relative = path.strip_prefix(directory).unwrap_or(&path).to_string_lossy().into_owned();
        let mut info = path.symlink_metadata()?;
        if info.file_type().is_symlink() {
            let escapes = || Blocked(format!("Recipe symlink escapes the recipe or has no readable target: {}", safe_text(&relative)));
            let resolved = path.canonicalize().map_err(|_| escapes())?;
            let target_relative = resolved.strip_prefix(directory).map_err(|_| escapes())?.to_path_buf();
            let target_info = resolved.metadata().map_err(|_| escapes())?;
            let first = target_relative.components().next().map(|c| c.as_os_str().to_os_string());
            if !target_info.is_file() || first.is_some_and(|first| SKIPPED_DIRS.iter().any(|skipped| first == *skipped)) {
                return blocked(format!("Recipe symlink does not target a checked regular input: {}", safe_text(&relative)));
            }
            // REUSE license links such as LICENSES/0BSD.txt -> ../LICENSE
            // are normal. Bind the pass to BOTH the link and target bytes.
            digest.update(format!("symlink:{}", std::fs::read_link(&path)?.to_string_lossy()).as_bytes());
            digest.update([0]);
            if include_times {
                digest.update(times(&info).as_bytes());
            }
            path = resolved;
            info = target_info;
        }
        if info.is_dir() {
            continue;
        }
        if !info.is_file() {
            return blocked(format!("Non-regular recipe input: {}", safe_text(&relative)));
        }
        *count += 1;
        if *count > 4096 {
            return blocked("Too many local inputs to check automatically.");
        }
        digest.update(relative.as_bytes());
        digest.update([0]);
        digest.update(info.len().to_string().as_bytes());
        if include_times {
            digest.update(times(&info).as_bytes());
        }
        if !include_times || info.len() <= 1024 * 1024 {
            let limit = if include_times { 1024 * 1024 + 1 } else { u64::MAX };
            let mut content = Vec::new();
            std::fs::File::open(&path)?.take(limit).read_to_end(&mut content)?;
            digest.update(&content);
        }
    }
    for name in dirs {
        walk(directory, &parent.join(name), include_times, digest, count)?;
    }
    Ok(())
}

/// Identify the helper process (pid and start time) that makepkg calls belong to.
fn helper_session() -> String {
    let mut pid = std::os::unix::process::parent_id();
    for _ in 0..16 {
        let process = PathBuf::from(format!("/proc/{pid}"));
        let Ok(stat) = std::fs::read_to_string(process.join("stat")) else { break };
        let Some((_, rest)) = stat.rsplit_once(") ") else { break };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let Ok(comm) = std::fs::read_to_string(process.join("comm")) else { break };
        if fields.len() <= 19 {
            break;
        }
        if matches!(comm.trim(), "paru" | "yay") {
            return format!("{pid}:{}", fields[19]);
        }
        match fields[1].parse::<u32>() {
            Ok(parent) if parent > 1 => pid = parent,
            _ => break,
        }
    }
    format!("manual:{}", std::process::id())
}

/// Traur runs with the user's own Traur configuration, as it does from a shell;
/// no caller-controlled loader or interpreter environment.
pub fn scanner_environment(config_home: &Path, cache_home: &Path) -> Vec<(String, String)> {
    let mut environment: Vec<(String, String)> = [
        ("PATH", "/usr/bin:/bin".to_string()), ("HOME", home().to_string_lossy().into_owned()), ("LANG", "C.UTF-8".into()),
        ("XDG_CONFIG_HOME", config_home.to_string_lossy().into_owned()), ("XDG_CACHE_HOME", cache_home.to_string_lossy().into_owned()),
    ].into_iter().map(|(key, value)| (key.to_string(), value)).collect();
    if let Some(term) = std::env::var_os("TERM").filter(|v| !v.is_empty()) {
        environment.push(("TERM".into(), term.to_string_lossy().into_owned()));
    }
    environment
}

/// Which Traur runs, with which settings, and where passes are kept.
pub struct Guard {
    pub scanner: PathBuf,
    pub passed: PathBuf,
    pub cache_home: PathBuf,
    pub config_home: PathBuf,
}

impl Guard {
    pub fn system() -> Self {
        Guard {
            scanner: which("traur").unwrap_or_else(|| "/usr/bin/traur".into()),
            passed: xdg("XDG_STATE_HOME", ".local/state").join("package-menu/guard/passed"),
            cache_home: xdg("XDG_CACHE_HOME", ".cache"),
            config_home: xdg("XDG_CONFIG_HOME", ".config"),
        }
    }

    /// Run `traur prebuild` on one recipe directory and decide whether makepkg may run in it.
    fn gate(&self, directory: &Path, session: &str) -> Result<(), Stop> {
        let before = fingerprint(directory, true)?;
        if !is_executable(&self.scanner) {
            // Enabled protection without its scanner is never an approval.
            return Err(Blocked("Traur is not installed; nothing was checked. Install traur or turn off Use Traur in package-menu Settings.".into()).into());
        }
        // A helper calls makepkg several times per package. A pass (a Trusted/Ok verdict or
        // a yes to Traur's question) covers the same helper run's later calls for the same
        // recipe bytes, Traur binary and Traur settings, and nothing else.
        let settings = std::fs::read(self.config_home.join("traur/config.toml")).unwrap_or_default();
        let key = hex(&Sha256::digest([
            session.to_string(), directory.to_string_lossy().into_owned(), fingerprint(directory, false)?,
            hex(&Sha256::digest(std::fs::read(&self.scanner)?)), hex(&Sha256::digest(&settings)),
        ].join("\0")));
        let marker = self.passed.join(&key);
        if marker.is_file() {
            return Ok(());
        }
        eprintln!("[AUR protection] traur prebuild {}", safe_text(&directory.to_string_lossy()));
        // Traur writes only to stderr and the terminal; keep the helper's stdout clean.
        let status = std::process::Command::new(&self.scanner)
            .arg("prebuild").arg(directory)
            .env_clear().envs(scanner_environment(&self.config_home, &self.cache_home))
            .stdin(Stdio::null()).stdout(std::io::stderr())
            .status()?;
        if status.code().is_none_or(|code| code == 130 || code == 143) {
            return Err(Stop::Interrupted);
        }
        if before != fingerprint(directory, true)? {
            return Err(Blocked("Recipe inputs changed during the scan. Run the command again.".into()).into());
        }
        if !status.success() {
            return Err(Blocked("Traur stopped the build; nothing was built.".into()).into());
        }
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.passed)?;
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&marker)?;
        Ok(())
    }
}

fn real_makepkg() -> String {
    // The end-to-end tests run a stand-in (`--features test-hooks`); a release build always
    // runs the system makepkg. Not debug_assertions: RUSTFLAGS such as -C opt-level=3
    // turn those off and the tests would run the real makepkg.
    #[cfg(feature = "test-hooks")]
    if let Ok(path) = std::env::var("PACKAGE_MENU_TEST_MAKEPKG") {
        return path;
    }
    REAL_MAKEPKG.to_string()
}

pub fn main(argv: &[String]) -> i32 {
    if argv == ["--package-menu-wrapper-version"] {
        println!("package-menu wrapper {}", crate::VERSION);
        return 0;
    }
    let run = || -> Result<std::convert::Infallible, Stop> {
        if let Some(directory) = request_directory(argv, &std::env::current_dir()?)? {
            Guard::system().gate(&directory, &helper_session())?;
        }
        // This is the original system binary, not this wrapper again.
        let mut command = std::process::Command::new(real_makepkg());
        command.args(argv);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy();
            if ["BUILDFILE", "CHDIR", "BASH_ENV", "ENV", "LD_PRELOAD", "LD_LIBRARY_PATH"].contains(&name.as_ref()) || name.starts_with("BASH_FUNC_") {
                command.env_remove(name.as_ref());
            }
        }
        Err(Stop::from(command.exec()))
    };
    match run() {
        Err(Stop::Interrupted) => {
            eprintln!("\n[AUR protection] Scan cancelled.");
            130
        }
        Err(Stop::Blocked(Blocked(message))) => {
            for (index, line) in message.lines().take(8).enumerate() {
                eprintln!("{}{}", if index == 0 { "[AUR protection] BLOCKED: " } else { "  " }, safe_text(line));
            }
            1
        }
        Ok(never) => match never {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A recipe directory and a stand-in for `traur prebuild` that logs its arguments.
    /// Never the developer's scanner, passes or Traur settings.
    struct Fixture {
        root: PathBuf,
        recipe: PathBuf,
        guard: Guard,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("package-menu-guard-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let recipe = root.join("recipe");
            std::fs::create_dir_all(&recipe).unwrap();
            std::fs::write(recipe.join("PKGBUILD"), "pkgname=test\npkgver=1\npkgrel=1\n").unwrap();
            let guard = Guard { scanner: root.join("missing"), passed: root.join("passed"), cache_home: root.join("cache"),
                                config_home: root.join("config") };
            Fixture { root, recipe, guard }
        }

        fn scanner(&mut self, code: i32, body: &str) {
            let scanner = self.root.join("traur");
            let log = self.root.join("scanner.log");
            write_script(&scanner, &format!("echo \"$*\" >> '{}'\n{body}\nexit {code}", log.display()));
            self.guard.scanner = scanner;
        }

        fn scans(&self) -> Vec<String> {
            std::fs::read_to_string(self.root.join("scanner.log")).unwrap_or_default().lines().map(str::to_string).collect()
        }

        fn gate(&self, session: &str) -> Result<(), Stop> {
            self.guard.gate(&self.recipe, session)
        }

        fn request(&self, args: &[&str], cwd: &Path) -> Gate<Option<PathBuf>> {
            request_directory(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), cwd)
        }
    }

    /// Write a stand-in and make sure it can run. Another test thread that forks while the file
    /// is open for writing keeps it open until its child execs; running it then fails with
    /// ETXTBSY. `--probe` runs nothing.
    fn write_script(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        for _ in 0..200 {
            match std::process::Command::new(path).arg("--probe").status() {
                Err(error) if error.raw_os_error() == Some(libc::ETXTBSY) => std::thread::sleep(std::time::Duration::from_millis(10)),
                result => return assert!(result.unwrap().success()),
            }
        }
        panic!("{} stayed busy", path.display());
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn stopped_with(result: Result<(), Stop>, text: &str) -> bool {
        matches!(result, Err(Stop::Blocked(Blocked(message))) if message.contains(text))
    }

    #[test]
    fn metadata_and_source_options_are_not_bypasses() {
        // Traur's own makepkg wrapper passes these through unscanned; prepare(), pkgver()
        // and top-level PKGBUILD code run in them.
        let f = Fixture::new("metadata");
        for option in ["--printsrcinfo", "--packagelist", "--verifysource", "--nobuild", "-o", "--source", "--geninteg", "--print"] {
            assert_eq!(f.request(&[option], &f.recipe), Ok(Some(f.recipe.clone())), "{option}");
        }
    }

    #[test]
    fn help_and_version_need_no_recipe() {
        let f = Fixture::new("help");
        assert_eq!(f.request(&["--help"], &f.root), Ok(None));
        assert_eq!(f.request(&["-V"], &f.root), Ok(None));
    }

    #[test]
    fn directory_and_fakeroot_match_makepkg() {
        let f = Fixture::new("directory");
        assert_eq!(f.request(&["-D", "recipe"], &f.root), Ok(Some(f.recipe.clone())));
        assert_eq!(f.request(&["--dir=recipe"], &f.root), Ok(Some(f.recipe.clone())));
        assert_eq!(f.request(&["-F", "-D", "/not-used"], &f.recipe), Ok(Some(f.recipe.clone())));
    }

    #[test]
    fn no_alternate_script_unknown_option_or_integrity_bypass() {
        let f = Fixture::new("bypass");
        for args in [&["-p", "other"][..], &["-pother"], &["--skipinteg"], &["--skippgpcheck"], &["--skipchecksums"], &["--skipc"],
                     &["--nobuild", "--skippgpcheck"], &["--verifysource", "--skipinteg"], &["--verifysource", "--skipchecksums"],
                     &["BUILDFILE=other"], &["CHDIR=/elsewhere"], &["other-target"], &["--no-such-option"], &["-Z"], &["--s"]] {
            assert!(f.request(args, &f.recipe).is_err(), "{args:?}");
        }
        assert_eq!(f.request(&["MAKEFLAGS=-j4", "CFLAGS+=-O2"], &f.recipe), Ok(Some(f.recipe.clone())));
        assert_eq!(f.request(&["-p", "PKGBUILD"], &f.recipe), Ok(Some(f.recipe.clone())));
    }

    #[test]
    fn yays_source_download_is_not_blocked() {
        // yay downloads with --verifysource --skippgpcheck, then verifies signatures in
        // its --nobuild call, where skipping them stays blocked.
        let f = Fixture::new("yay");
        assert_eq!(f.request(&["--verifysource", "--skippgpcheck", "-f", "-Cc"], &f.recipe), Ok(Some(f.recipe.clone())));
    }

    #[test]
    fn a_symlinked_or_missing_recipe_is_blocked() {
        let f = Fixture::new("symlinked");
        assert!(f.request(&[], &f.root).is_err());
        std::fs::remove_file(f.recipe.join("PKGBUILD")).unwrap();
        std::fs::write(f.root.join("payload"), "not evaluated").unwrap();
        symlink(f.root.join("payload"), f.recipe.join("PKGBUILD")).unwrap();
        assert!(f.request(&[], &f.recipe).is_err());
    }

    #[test]
    fn a_confined_license_symlink_is_hashed_with_its_target() {
        let f = Fixture::new("license");
        std::fs::write(f.recipe.join("LICENSE"), "first license").unwrap();
        std::fs::create_dir(f.recipe.join("LICENSES")).unwrap();
        symlink("../LICENSE", f.recipe.join("LICENSES/0BSD.txt")).unwrap();
        let before = fingerprint(&f.recipe, false).unwrap();
        std::fs::write(f.recipe.join("LICENSE"), "changed license").unwrap();
        assert_ne!(fingerprint(&f.recipe, false).unwrap(), before);
    }

    #[test]
    fn escaping_broken_and_build_output_links_are_blocked() {
        let f = Fixture::new("links");
        std::fs::write(f.root.join("outside"), "unreviewed").unwrap();
        std::fs::create_dir(f.recipe.join("src")).unwrap();
        std::fs::write(f.recipe.join("src/download"), "downloaded").unwrap();
        for target in [f.root.join("outside"), f.root.clone(), f.root.join("missing"), f.recipe.join("src/download")] {
            let link = f.recipe.join("link");
            symlink(&target, &link).unwrap();
            assert!(fingerprint(&f.recipe, true).is_err(), "{}", target.display());
            std::fs::remove_file(&link).unwrap();
        }
        // Build outputs themselves are not recipe inputs.
        assert!(fingerprint(&f.recipe, true).is_ok());
    }

    #[test]
    fn traur_prebuild_decides_for_the_recipe_directory() {
        let mut f = Fixture::new("decides");
        f.scanner(0, "");
        assert!(f.gate("1:1").is_ok());
        assert_eq!(f.scans(), [format!("prebuild {}", f.recipe.display())]);
    }

    #[test]
    fn a_stopped_build_is_blocked_and_never_reused() {
        let mut f = Fixture::new("stopped");
        f.scanner(1, "");
        for _ in 0..2 {
            assert!(stopped_with(f.gate("1:1"), "Traur stopped the build"));
        }
        assert_eq!(f.scans().len(), 2);
        assert!(!f.guard.passed.exists());
    }

    #[test]
    fn a_pass_covers_one_helper_run_and_these_exact_inputs() {
        let mut f = Fixture::new("pass");
        f.scanner(0, "");
        for _ in 0..4 {
            // A helper calls makepkg several times per package.
            assert!(f.gate("1:1").is_ok());
        }
        assert_eq!(f.scans().len(), 1);
        let original = std::fs::read_to_string(f.recipe.join("PKGBUILD")).unwrap();
        std::fs::write(f.recipe.join("PKGBUILD"), &original).unwrap(); // Same bytes, new timestamps.
        assert!(f.gate("1:1").is_ok());
        assert_eq!(f.scans().len(), 1);
        std::fs::write(f.recipe.join("PKGBUILD"), original + "# edited\n").unwrap();
        assert!(f.gate("1:1").is_ok());
        assert_eq!(f.scans().len(), 2);
        let scanner = std::fs::read_to_string(&f.guard.scanner).unwrap();
        let body = scanner.lines().skip(2).collect::<Vec<_>>().join("\n");
        write_script(&f.guard.scanner, &(body + "\n# a new Traur release"));
        assert!(f.gate("1:1").is_ok());
        assert_eq!(f.scans().len(), 3);
        std::fs::create_dir_all(f.root.join("config/traur")).unwrap();
        std::fs::write(f.root.join("config/traur/config.toml"), "[ignored]\nsignals = []\n").unwrap();
        assert!(f.gate("1:1").is_ok());
        assert_eq!(f.scans().len(), 4);
        assert!(f.gate("2:2").is_ok()); // A new helper run asks Traur again.
        assert_eq!(f.scans().len(), 5);
        assert_eq!(f.guard.passed.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn changed_inputs_block() {
        let mut f = Fixture::new("changed");
        f.scanner(0, &format!("echo changed >> '{}'", f.recipe.join("PKGBUILD").display()));
        assert!(stopped_with(f.gate("1:1"), "changed during the scan"));
        assert!(!f.guard.passed.exists());
    }

    #[test]
    fn a_missing_scanner_blocks_with_an_actionable_message() {
        let f = Fixture::new("missing");
        assert!(stopped_with(f.gate("1:1"), "Traur is not installed; nothing was checked"));
    }

    #[test]
    fn an_interrupted_scan_never_builds() {
        let mut f = Fixture::new("interrupted");
        for code in [130, 143] {
            f.scanner(code, "");
            let result = f.gate("1:1");
            assert!(matches!(result, Err(Stop::Interrupted)), "{code}: {result:?}");
        }
        // Killed by a signal (SIGKILL: an inherited "ignore SIGINT" cannot hide it).
        f.scanner(0, "kill -KILL $$");
        let result = f.gate("1:1");
        assert!(matches!(result, Err(Stop::Interrupted)), "{result:?}");
        assert!(!f.guard.passed.exists());
    }

    #[test]
    fn traur_gets_the_users_own_configuration_and_nothing_from_the_caller() {
        let environment = scanner_environment(Path::new("/c"), Path::new("/k"));
        let keys: Vec<&str> = environment.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys[..5], ["PATH", "HOME", "LANG", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"]);
        assert!(environment.contains(&("PATH".into(), "/usr/bin:/bin".into())));
        assert!(environment.contains(&("XDG_CONFIG_HOME".into(), "/c".into())));
        assert!(keys.iter().all(|key| ["PATH", "HOME", "LANG", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "TERM"].contains(key)));
        assert!(!include_str!("guard.rs").contains(&format!("/home/{}", "ajsem")));
    }
}
