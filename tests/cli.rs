//! The installed program end to end: command line, the yay makepkg gate, `make install` and the
//! interface in a pseudo-terminal. Package managers, sudo, Traur and the AUR are stand-ins in a
//! private PATH; nothing touches the system, the user's settings or the network.
//! Every terminal session has a deadline and is killed when it is exceeded.
//! Needs the stand-ins compiled in: `make test` (cargo test --features test-hooks).

#![cfg(feature = "test-hooks")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_package-menu");
const DEADLINE: Duration = Duration::from_secs(30);
const OUTPUT_LIMIT: usize = 4 << 20;

const SYNC: &str = "Repository      : core\nName            : bash\nVersion         : 5.2-2\nDescription     : The GNU Bourne Again shell\n\n\
    Repository      : extra\nName            : zsh\nVersion         : 5.9-5\nDescription     : Z shell\n\n";
const INSTALLED: &str = "Name            : bash\nVersion         : 5.2-2\nDescription     : shell\nInstalled From  : core\n\n";

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    /// A private PATH with stand-ins, empty settings and package-menu installed under `prefix`.
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["bin", "home", "config/package-menu", "state", "cache", "prefix/bin", "prefix/share/package-menu", "logs"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        // The same layout `make install` creates; a hard link keeps the 60 MB debug build on disk once.
        let program = root.join("prefix/bin/package-menu");
        if std::fs::hard_link(BIN, &program).is_err() {
            std::fs::copy(BIN, &program).unwrap();
        }
        symlink("../../bin/package-menu", root.join("prefix/share/package-menu/makepkg-wrapper")).unwrap();
        std::fs::write(root.join("sync.txt"), SYNC).unwrap();
        std::fs::write(root.join("installed.txt"), INSTALLED).unwrap();
        let sandbox = Sandbox { root };
        let logs = sandbox.root.join("logs");
        let root = sandbox.root.display().to_string();
        sandbox.script("pacman", &format!(r#"echo "$*" >> '{logs}/pacman.log'
case "$1" in
  -Si) exec /usr/bin/cat '{root}/sync.txt' ;;
  -Qi) exec /usr/bin/cat '{root}/installed.txt' ;;
  -Qdtq) [ -f '{root}/orphans.txt' ] && exec /usr/bin/cat '{root}/orphans.txt'; exit 1 ;;
  -Qm) exit 1 ;;
esac"#, logs = logs.display()));
        sandbox.script("sudo", &format!("echo \"$*\" >> '{}/sudo.log'\n[ -f '{root}/sudo-sleeps' ] && /usr/bin/sleep 20\nexit 0", logs.display()));
        sandbox
    }

    /// A stand-in, ready to run. Another test thread that forks while the file is open for
    /// writing keeps it open until its child execs; running it then fails with ETXTBSY.
    /// `--probe` runs nothing.
    fn script(&self, name: &str, body: &str) {
        let path = self.root.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        for _ in 0..200 {
            match Command::new(&path).arg("--probe").status() {
                Err(error) if error.raw_os_error() == Some(libc::ETXTBSY) => std::thread::sleep(Duration::from_millis(10)),
                result => return assert!(result.unwrap().success()),
            }
        }
        panic!("{} stayed busy", path.display());
    }

    fn settings(&self, json: &str) {
        std::fs::write(self.root.join("config/package-menu/config.json"), json).unwrap();
    }

    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join("logs").join(format!("{name}.log"))).unwrap_or_default()
    }

    fn program(&self) -> PathBuf {
        self.root.join("prefix/bin/package-menu")
    }

    /// Only the sandbox's PATH: the system's paru, yay and traur are never found.
    fn command(&self, program: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command.args(args).env_clear().current_dir(&self.root)
            .env("PATH", self.root.join("bin"))
            .env("HOME", self.root.join("home"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_STATE_HOME", self.root.join("state"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("PARU_CONF", self.root.join("paru.conf"))
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color")
            .env("PACKAGE_MENU_TEST_MAKEPKG", self.root.join("bin/makepkg"));
        command
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.command(&self.program(), args).stdin(Stdio::null()).output().unwrap();
        (output.status.code().unwrap_or(-1), String::from_utf8_lossy(&output.stdout).into(), String::from_utf8_lossy(&output.stderr).into())
    }

    /// A stand-in AUR: one package for searches and details, every request logged.
    fn aur(&self, command: &mut Command) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        command.env("PACKAGE_MENU_TEST_AUR", format!("http://{}", listener.local_addr().unwrap()));
        let log = self.root.join("logs/aur.log");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = Vec::new();
                let mut byte = [0u8];
                while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 && stream.read(&mut byte).is_ok_and(|n| n == 1) {
                    request.push(byte[0]);
                }
                let line = String::from_utf8_lossy(&request).lines().next().unwrap_or_default().to_string();
                let _ = std::fs::OpenOptions::new().create(true).append(true).open(&log).and_then(|mut f| writeln!(f, "{line}"));
                let item = r#"{"Name":"demo-pkg","Version":"1-1","Description":"demo","PackageBase":"demo-pkg","Maintainer":"someone","NumVotes":1,"Popularity":0.1}"#;
                let body = if line.contains("/rpc/v5/search/") {
                    format!(r#"{{"type":"search","resultcount":1,"results":[{item}]}}"#)
                } else if line.contains("/rpc/v5/info") {
                    format!(r#"{{"type":"multiple","resultcount":1,"results":[{item}]}}"#)
                } else {
                    String::from("pkgname=demo-pkg\n")
                };
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
    }

    /// yay as package-menu calls it with Traur on: `--makepkg WRAPPER`, then makepkg calls
    /// in the downloaded recipe the way yay makes them.
    fn fake_yay(&self) {
        let build = self.root.join("build/demo-pkg");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join("PKGBUILD"), "pkgname=demo-pkg\npkgver=1\npkgrel=1\narch=(any)\npackage() { :; }\n").unwrap();
        self.script("yay", &format!(r#"echo "$*" >> '{logs}/yay.log'
makepkg=/usr/bin/makepkg
if [ "$1" = --makepkg ]; then makepkg="$2"; fi
cd '{build}' || exit 1
"$makepkg" --verifysource --skippgpcheck -f -Cc || exit 1
"$makepkg" --nobuild -fC || exit 1
"$makepkg" -cfei || exit 1"#, logs = self.root.join("logs").display(), build = build.display()));
        self.script("makepkg", &format!("echo \"$PWD $*\" >> '{}/makepkg.log'\necho \"BUILDFILE=$BUILDFILE BASH_ENV=$BASH_ENV\" >> '{}/makepkg-env.log'",
                                        self.root.join("logs").display(), self.root.join("logs").display()));
    }

    /// `traur prebuild` with the exit code in `traur-code` (0 when missing); stdout on purpose.
    fn fake_traur(&self) {
        let root = self.root.display();
        self.script("traur", &format!(r#"echo "$*" >> '{root}/logs/traur.log'
echo "traur says hello on stdout"
case "$1" in
  setup) printf '[bin]\nPreBuildCommand = traur prebuild\n' > '{root}/paru.conf'; exit 0 ;;
esac
code=0
[ -f '{root}/traur-code' ] && read -r code < '{root}/traur-code'
exit "$code""#));
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// package-menu on a pseudo-terminal of its own. Killed if still running when dropped.
struct Terminal {
    master: std::fs::File,
    child: Child,
    output: Arc<Mutex<Vec<u8>>>,
    started: Instant,
}

impl Terminal {
    fn spawn(mut command: Command) -> Self {
        let (mut master, mut slave) = (0, 0);
        let size = libc::winsize { ws_row: 40, ws_col: 150, ws_xpixel: 0, ws_ypixel: 0 };
        assert_eq!(unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null(), &size) }, 0);
        let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        command.stdin(slave.try_clone().unwrap()).stdout(slave.try_clone().unwrap()).stderr(slave);
        unsafe {
            command.pre_exec(|| {
                // The pseudo-terminal becomes the controlling terminal, as in a real session,
                // where Ctrl+C is not ignored (CI and background jobs may ignore it).
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        let child = command.spawn().unwrap();
        drop(command); // Closes the parent's copies of the terminal's slave side.
        let output = Arc::new(Mutex::new(Vec::new()));
        let mut reader = std::fs::File::from(master.try_clone().unwrap());
        let sink = Arc::clone(&output);
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buffer) {
                let mut output = sink.lock().unwrap();
                if n == 0 || output.len() > OUTPUT_LIMIT {
                    break;
                }
                output.extend_from_slice(&buffer[..n]);
            }
        });
        Terminal { master: std::fs::File::from(master), child, output, started: Instant::now() }
    }

    fn keys(&mut self, bytes: &[u8]) {
        self.master.write_all(bytes).unwrap();
        std::thread::sleep(Duration::from_millis(250));
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }

    /// The end of the output without escape sequences, for failure messages.
    fn tail(&self) -> String {
        let text = self.text();
        let mut plain = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    while chars.next().is_some_and(|c| !c.is_ascii_alphabetic() && c != '~') {}
                }
                plain.push(' ');
            } else {
                plain.push(c);
            }
        }
        let collapsed: String = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        collapsed.chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect()
    }

    /// Wait for a condition, failing the test with what the terminal showed at the deadline.
    fn wait(&self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        while !done(self) {
            assert!(self.started.elapsed() < DEADLINE, "timed out waiting for {what}; terminal ends with:\n{}", self.tail());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn shows(&self, needle: &str) {
        self.wait(needle, |t| t.text().contains(needle));
    }

    fn exit(mut self) -> ExitStatus {
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(self.started.elapsed() < DEADLINE, "package-menu did not exit; terminal ends with:\n{}", self.tail());
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

const ENTER: &[u8] = b"\r";
const ESC: &[u8] = b"\x1b";
const DOWN: &[u8] = b"\x1b[B";
const UP: &[u8] = b"\x1b[A";

fn loaded(s: &Sandbox) -> impl FnMut(&Terminal) -> bool + '_ {
    |_| s.log("pacman").contains("-Qi")
}

#[test]
fn version_help_and_usage_errors() {
    let s = Sandbox::new("version");
    let (code, out, _) = s.run(&["--version"]);
    assert_eq!((code, out.trim()), (0, format!("package-menu {}", include_str!("../VERSION").trim()).as_str()));
    let (code, out, _) = s.run(&["--help"]);
    assert!(code == 0 && out.starts_with("Usage: package-menu"));
    let (code, out, err) = s.run(&["--bogus"]);
    assert!(code == 1 && out.is_empty() && err.starts_with("Usage: package-menu"), "{err}");
    s.settings("{\"helper_enabled\": \"yes\"}");
    let (code, _, err) = s.run(&["--list", "repos"]);
    assert_eq!(code, 1);
    assert!(!err.is_empty() && !err.contains("panicked"), "{err}");
}

#[test]
fn package_lists_are_json_for_scripts() {
    let s = Sandbox::new("list");
    let (code, out, err) = s.run(&["--list", "repos"]);
    assert_eq!(code, 0, "{err}");
    let names: Vec<String> = serde_json::from_str::<serde_json::Value>(&out).unwrap().as_array().unwrap()
        .iter().map(|r| r["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["core/bash", "extra/zsh"]);
    let (_, out, _) = s.run(&["--list", "installed", "ba"]);
    assert!(out.contains("\"bash\"") && !out.contains("zsh"));
    let (code, _, err) = s.run(&["--aur-helper", "pacman", "--list", "aur", "demo"]);
    assert!(code == 1 && err.contains("AUR is disabled"), "{err}");
    s.script("yay", "exit 0"); // A helper that is not installed means no AUR.
    let mut command = s.command(&s.program(), &["--aur-helper", "yay", "--list", "aur", "demo"]);
    s.aur(&mut command);
    let output = command.output().unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("aur/demo-pkg"), "{}", String::from_utf8_lossy(&output.stderr));
    // --aur-helper is for one launch: the saved settings stay as they were.
    assert!(!s.root.join("config/package-menu/config.json").exists());
}

#[test]
fn the_makepkg_gate_runs_traur_prebuild_and_keeps_stdout_for_makepkg() {
    let s = Sandbox::new("gate");
    s.fake_traur();
    s.fake_yay();
    let wrapper = s.root.join("prefix/share/package-menu/makepkg-wrapper");
    let build = s.root.join("build/demo-pkg");
    let gate = |args: &[&str], extra: &[(&str, &str)]| {
        let mut command = s.command(&wrapper, args);
        command.current_dir(&build).envs(extra.iter().copied());
        let output = command.output().unwrap();
        (output.status.code().unwrap_or(-1), String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let (code, out, _) = gate(&["--package-menu-wrapper-version"], &[]);
    assert_eq!((code, out.trim()), (0, format!("package-menu wrapper {}", include_str!("../VERSION").trim()).as_str()));

    let (code, out, err) = gate(&["--printsrcinfo"], &[("BUILDFILE", "/elsewhere"), ("BASH_ENV", "/payload")]);
    assert_eq!(code, 0, "{err}");
    assert!(out.is_empty(), "the helper reads makepkg's stdout: {out}");
    assert!(err.contains("traur prebuild") && err.contains("traur says hello on stdout"), "{err}");
    assert_eq!(s.log("traur").trim(), format!("prebuild {}", build.display()));
    assert_eq!(s.log("makepkg").trim(), format!("{} --printsrcinfo", build.display()));
    assert_eq!(s.log("makepkg-env").trim(), "BUILDFILE= BASH_ENV=");

    std::fs::write(s.root.join("traur-code"), "1").unwrap();
    std::fs::write(build.join("PKGBUILD"), "pkgname=demo-pkg\npkgver=2\n").unwrap();
    let (code, _, err) = gate(&["--nobuild"], &[]);
    assert!(code == 1 && err.contains("BLOCKED: Traur stopped the build"), "{err}");
    let (code, _, err) = gate(&["--skipinteg"], &[]);
    assert!(code == 1 && err.contains("must not be disabled"), "{err}");
    assert_eq!(s.log("makepkg").lines().count(), 1, "makepkg ran after a stop");
    assert_eq!(s.log("traur").lines().count(), 2, "options refused before the scan must not reach Traur");
    // A missing scanner is covered by the unit tests: here /usr/bin/traur, the fallback, may exist.
}

#[test]
fn make_install_puts_the_gate_next_to_the_program_and_leaves_settings_alone() {
    let s = Sandbox::new("install");
    s.settings("{\"search_mode\": \"fuzzy\"}");
    let destination = s.root.join("dest");
    let make = |target: &str| Command::new("make").current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([target, &format!("DESTDIR={}", destination.display()), "PREFIX=/usr", &format!("BIN={BIN}")])
        .stdout(Stdio::null()).status().unwrap();
    assert!(make("install").success());
    let program = destination.join("usr/bin/package-menu");
    assert_eq!(program.metadata().unwrap().permissions().mode() & 0o777, 0o755);
    let wrapper = destination.join("usr/share/package-menu/makepkg-wrapper");
    assert_eq!(std::fs::read_link(&wrapper).unwrap(), Path::new("../../bin/package-menu"));
    assert!(destination.join("usr/share/licenses/package-menu/LICENSE").is_file());
    assert!(destination.join("usr/share/licenses/package-menu/LICENSE-OMARCHY").is_file());
    let version = s.command(&wrapper, &["--package-menu-wrapper-version"]).output().unwrap();
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("package-menu wrapper "));
    assert!(make("uninstall").success());
    assert!(!program.exists() && wrapper.symlink_metadata().is_err());
    assert_eq!(std::fs::read_to_string(s.root.join("config/package-menu/config.json")).unwrap(), "{\"search_mode\": \"fuzzy\"}");
}

#[test]
fn repository_install_runs_pacman_and_returns_to_the_list() {
    let s = Sandbox::new("repo-install");
    s.settings("{\"helper_enabled\": false}");
    let mut t = Terminal::spawn(s.command(&s.program(), &[]));
    t.wait("the package lists", loaded(&s));
    t.keys(ENTER); // Packages
    t.keys(b"zsh");
    t.keys(ENTER); // Install the only match.
    t.wait("pacman", |_| s.log("sudo").contains("pacman"));
    assert_eq!(s.log("sudo").trim(), "pacman -S --needed -- extra/zsh");
    // The lists are read again after an operation.
    t.wait("the reload", |_| s.log("pacman").matches("-Qi").count() >= 2);
    t.keys(ESC);
    t.keys(ESC);
    let status = t.exit();
    assert!(status.success(), "{status:?}");
}

#[test]
fn ctrl_c_stops_the_running_command_and_not_package_menu() {
    let s = Sandbox::new("interrupt");
    s.settings("{\"helper_enabled\": false}");
    std::fs::write(s.root.join("sudo-sleeps"), "").unwrap();
    let mut t = Terminal::spawn(s.command(&s.program(), &[]));
    t.wait("the package lists", loaded(&s));
    t.keys(ENTER);
    t.keys(b"zsh");
    t.keys(ENTER);
    t.wait("pacman", |_| s.log("sudo").contains("pacman"));
    t.keys(b"\x03");
    t.shows("Cancelled.");
    t.keys(ESC);
    t.keys(ESC);
    let status = t.exit();
    assert!(status.success(), "{status:?}");
}

#[test]
fn system_update_and_orphan_removal_run_pacman() {
    let s = Sandbox::new("update");
    s.settings("{\"helper_enabled\": false}");
    let mut t = Terminal::spawn(s.command(&s.program(), &[]));
    t.wait("the package lists", loaded(&s));
    t.keys(b"\x01"); // Ctrl+A
    t.wait("the update", |_| s.log("sudo").contains("pacman -Syu"));
    t.keys(DOWN); // Remove orphans
    t.keys(ENTER);
    t.wait("the orphan query", |_| s.log("pacman").contains("-Qdtq"));
    t.keys(ENTER); // Closes "No unused dependencies."
    assert!(!s.log("sudo").contains("-Rns"));
    std::fs::write(s.root.join("orphans.txt"), "libold\nlibolder\n").unwrap();
    t.keys(ENTER);
    t.wait("the removal", |_| s.log("sudo").contains("-Rns"));
    assert_eq!(s.log("sudo").lines().collect::<Vec<_>>(), ["pacman -Syu", "pacman -Rns -- libold libolder"]);
    t.keys(ESC);
    assert!(t.exit().success());
}

#[test]
fn settings_are_saved_for_the_next_start_and_unknown_keys_survive() {
    let s = Sandbox::new("settings");
    s.settings(r#"{"helper_enabled": false, "wrapper_command": "old", "from_a_newer_version": 7}"#);
    let mut t = Terminal::spawn(s.command(&s.program(), &[]));
    t.wait("the package lists", loaded(&s));
    t.keys(b"\x0f"); // Ctrl+O
    // The current values are on the list.
    for value in ["Off", "Not installed", "Not configured", "Expanded", "Exact"] {
        t.shows(value);
    }
    // Use AUR helper, Use Traur, VirusTotal API key, Package details, Search mode, Back
    for _ in 0..4 {
        t.keys(DOWN);
    }
    t.keys(ENTER);
    t.shows("Fuzzy");
    t.keys(UP);
    t.keys(ENTER);
    t.shows("Compact");
    t.keys(ESC);
    t.keys(ESC);
    assert!(t.exit().success());
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(s.root.join("config/package-menu/config.json")).unwrap()).unwrap();
    assert_eq!(saved["search_mode"], "fuzzy");
    assert_eq!(saved["preview_mode"], "summary");
    assert_eq!(saved["from_a_newer_version"], 7);
    assert!(saved.get("wrapper_command").is_none());
}

#[test]
fn virustotal_key_is_entered_hidden_and_saved_owner_only() {
    let s = Sandbox::new("vt-key");
    s.settings("{\"helper_enabled\": false}");
    let secret = "0123456789abcdef".repeat(4);
    let mut t = Terminal::spawn(s.command(&s.program(), &[]));
    t.wait("the package lists", loaded(&s));
    t.keys(b"\x0f");
    t.shows("Not configured");
    t.keys(DOWN); // Use Traur
    t.keys(DOWN); // VirusTotal API key
    t.keys(ENTER);
    t.keys(b"not-a-key");
    t.keys(ENTER);
    t.shows("Invalid API key format.");
    t.keys(ENTER);
    t.keys(ENTER);
    t.keys(secret.as_bytes());
    t.keys(ENTER);
    t.wait("the saved key", |_| s.root.join("home/.config/package-menu/virustotal.key").exists());
    t.shows("Configured"); // Only the state, never the key.
    t.keys(ESC);
    t.keys(ESC);
    let shown = t.text();
    assert!(t.exit().success());
    let key = s.root.join("home/.config/package-menu/virustotal.key");
    assert_eq!(std::fs::read_to_string(&key).unwrap().trim(), secret);
    assert_eq!(key.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    // Typed, but never shown: the dialog draws a dot per character (one cell at a time).
    assert!(shown.matches('•').count() >= secret.len());
    assert!(!shown.contains(&secret[..8]) && !shown.contains("not-a-key"));
}

#[test]
fn virustotal_without_a_key_shows_the_report_link_and_uploads_nothing() {
    let s = Sandbox::new("vt");
    s.settings("{\"helper_enabled\": false}");
    s.script("xdg-open", &format!("echo \"$*\" >> '{}/xdg-open.log'", s.root.join("logs").display()));
    let digest = "ab".repeat(32);
    let mut t = Terminal::spawn(s.command(&s.program(), &[]));
    t.wait("the package lists", loaded(&s));
    t.keys(DOWN);
    t.keys(DOWN); // VirusTotal
    t.keys(ENTER);
    t.keys(digest.as_bytes());
    t.keys(ENTER);
    t.keys(b"n"); // No API key: only the link.
    t.shows("Open the report in your browser? [y/N]");
    t.keys(b"y\r");
    t.wait("the browser", |_| !s.log("xdg-open").is_empty());
    assert_eq!(s.log("xdg-open").trim(), format!("https://www.virustotal.com/gui/file/{digest}"));
    t.shows("Enter to return to package-menu");
    t.keys(ENTER);
    t.keys(ESC);
    assert!(t.exit().success());
}

fn aur_install(s: &Sandbox, helper: &str) -> Terminal {
    s.settings(&format!(r#"{{"helper_enabled": true, "helper": "{helper}", "traur_enabled": true}}"#));
    let mut command = s.command(&s.program(), &[]);
    s.aur(&mut command);
    let mut t = Terminal::spawn(command);
    t.wait("the package lists", loaded(s));
    t.keys(ENTER);
    t.keys(b"demo");
    t.wait("the AUR search", |_| s.log("aur").contains("/rpc/v5/search/demo"));
    std::thread::sleep(Duration::from_millis(300));
    t.keys(ENTER);
    t
}

#[test]
fn yay_builds_through_traur_prebuild_once_per_recipe() {
    let s = Sandbox::new("yay");
    s.fake_traur();
    s.fake_yay();
    let mut t = aur_install(&s, "yay");
    t.shows("Enter to return to package-menu");
    let wrapper = s.root.join("prefix/share/package-menu/makepkg-wrapper");
    assert_eq!(s.log("yay").trim(), format!("--makepkg {} -S --needed --aur -- demo-pkg", wrapper.display()));
    // One helper run: Traur decides once, the three makepkg calls run.
    assert_eq!(s.log("traur").trim(), format!("prebuild {}", s.root.join("build/demo-pkg").display()));
    assert_eq!(s.log("makepkg").lines().count(), 3, "{}", s.log("makepkg"));
    assert!(s.log("makepkg").contains("--verifysource --skippgpcheck -f -Cc"));
    t.keys(ENTER);
    t.keys(ESC);
    t.keys(ESC);
    assert!(t.exit().success());
}

#[test]
fn yay_build_stopped_by_traur_reports_what_was_not_installed() {
    let s = Sandbox::new("yay-stop");
    s.fake_traur();
    s.fake_yay();
    std::fs::write(s.root.join("traur-code"), "1").unwrap();
    let mut t = aur_install(&s, "yay");
    t.shows("Enter to return to package-menu");
    let text = t.text();
    assert!(text.contains("BLOCKED: Traur stopped the build"), "{text}");
    assert!(text.contains("Not installed: demo-pkg"), "{text}");
    assert!(s.log("makepkg").is_empty(), "makepkg ran: {}", s.log("makepkg"));
    t.keys(ENTER);
    t.keys(ESC);
    t.keys(ESC);
    assert!(t.exit().success());
}

#[test]
fn paru_without_traur_prebuild_builds_nothing_until_traur_setup_ran() {
    let s = Sandbox::new("paru");
    s.fake_traur();
    s.script("paru", &format!("echo \"$*\" >> '{}/paru.log'", s.root.join("logs").display()));
    std::fs::write(s.root.join("paru.conf"), "[options]\n").unwrap();
    let mut t = aur_install(&s, "paru");
    t.shows("Run traur setup now? [y/N]");
    t.keys(b"n\r");
    t.shows("paru does not run traur prebuild; nothing was built");
    t.shows("Enter to return to package-menu");
    assert!(s.log("paru").is_empty());
    t.keys(ENTER);
    // Again, and this time let traur setup configure paru.
    t.keys(ENTER);
    t.wait("the second question", |t| t.text().matches("Run traur setup now?").count() >= 2);
    t.keys(b"y\r");
    t.wait("paru", |_| !s.log("paru").is_empty());
    assert_eq!(s.log("paru").trim(), "-S --needed --aur -- demo-pkg");
    assert!(s.log("traur").contains("setup"));
    t.shows("Enter to return to package-menu");
    t.keys(ENTER);
    t.keys(ESC);
    t.keys(ESC);
    assert!(t.exit().success());
}
