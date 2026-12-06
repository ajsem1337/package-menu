//! Small helpers shared by every module.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Shown to the user after "STOP:".
    Msg(String),
    /// Ctrl+C or end of input: the step is cancelled.
    Interrupted,
}

pub type Res<T> = Result<T, Error>;

pub fn err<T>(message: impl Into<String>) -> Res<T> {
    Err(Error::Msg(message.into()))
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Msg(message) => f.write_str(message),
            Error::Interrupted => f.write_str("Interrupted."),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Msg(error.to_string())
    }
}

fn is_control(c: char) -> bool {
    matches!(c as u32, 0..=0x1f | 0x7f..=0x9f)
}

/// Text from a package manager or the network, safe to print.
pub fn text(value: &str) -> String {
    value.chars().map(|c| if is_control(c) { ' ' } else { c }).collect::<String>().trim().to_string()
}

pub fn has_control(value: &str) -> bool {
    value.chars().any(|c| matches!(c as u32, 0..=0x1f | 0x7f))
}

pub fn is_name(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with(['-', '.'])
        && value.chars().all(|c| c.is_ascii_alphanumeric() || "@._+-".contains(c))
}

pub fn valid_name(value: &str) -> Res<&str> {
    if is_name(value) { Ok(value) } else { err("Invalid package/repository name.") }
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()))
}

/// `$VAR` when set and not empty, otherwise `~/fallback`.
pub fn xdg(variable: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(variable) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => home().join(fallback),
    }
}

pub fn is_executable(path: &Path) -> bool {
    path.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

pub fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        return is_executable(Path::new(name)).then(|| PathBuf::from(name));
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|candidate| is_executable(candidate))
}

pub struct Captured {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

/// Run a command in its own process group with `LC_ALL=C` and collect its output.
/// On timeout the whole group is killed and nothing is accepted.
pub fn run_captured(argv: &[String], timeout: Duration, env: Option<&[(String, String)]>) -> Res<Captured> {
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    match env {
        Some(env) => {
            command.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
        }
        None => {
            command.env("LC_ALL", "C");
        }
    }
    let mut child = command.spawn().map_err(|e| Error::Msg(format!("{}: {e}", argv[0])))?;
    let pid = child.id() as i32;
    let (sender, receiver) = mpsc::channel();
    let mut out = child.stdout.take().unwrap();
    let mut errors = child.stderr.take().unwrap();
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = errors.read_to_end(&mut buffer);
        buffer
    });
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = out.read_to_end(&mut buffer);
        let _ = sender.send(buffer);
    });
    let stdout = match receiver.recv_timeout(timeout) {
        Ok(stdout) => stdout,
        Err(_) => {
            unsafe { libc::killpg(pid, libc::SIGKILL) };
            let _ = child.wait();
            return err("Command cancelled or timed out; no result was accepted.");
        }
    };
    let stderr = stderr_reader.join().unwrap_or_default();
    let status = child.wait()?;
    Ok(Captured {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        code: status.code().unwrap_or(-1),
    })
}

#[derive(Default, Clone, Copy)]
pub struct Capture {
    pub timeout: u64,
    /// pacman prints nothing and exits 1 when a query has no results.
    pub empty_ok: bool,
    /// A report on stdout counts even with a failing exit status.
    pub accept_report: bool,
}

pub fn capture_with(argv: &[&str], options: Capture) -> Res<(String, i32)> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let timeout = Duration::from_secs(if options.timeout == 0 { 20 } else { options.timeout });
    let done = run_captured(&argv, timeout, None)?;
    let empty = options.empty_ok && done.code == 1 && done.stdout.is_empty() && done.stderr.is_empty();
    if done.code != 0 && !(options.accept_report && !done.stdout.is_empty()) && !empty {
        let message = text(&done.stderr);
        return err(if message.is_empty() { format!("{} failed ({}).", argv[0], done.code) } else { message });
    }
    Ok((done.stdout, done.code))
}

pub fn capture(argv: &[&str]) -> Res<String> {
    capture_with(argv, Capture::default()).map(|(output, _)| output)
}

/// Break text at whitespace into lines of at most `width` characters; longer words are split.
pub fn wrap(value: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut length = 0;
    for word in value.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        loop {
            let space = usize::from(length > 0);
            if length + space + word.len() <= width {
                if space == 1 {
                    line.push(' ');
                }
                line.extend(word.iter());
                length += space + word.len();
                break;
            }
            if length > 0 {
                lines.push(std::mem::take(&mut line));
                length = 0;
                continue;
            }
            lines.push(word.drain(..width).collect());
        }
    }
    if length > 0 {
        lines.push(line);
    }
    lines
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(data))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Write a private file next to its destination and move it into place.
pub fn write_private(path: &Path, content: &[u8]) -> Res<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let parent = path.parent().ok_or_else(|| Error::Msg("Invalid file path.".into()))?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
    let temporary = parent.join(format!(".{}.{}.tmp", path.file_name().unwrap().to_string_lossy(), std::process::id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(content)?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_replaces_control_characters_and_trims() {
        assert_eq!(text(" a\x1b[31mb\u{9b}c\n"), "a [31mb c");
    }

    #[test]
    fn names_reject_options_paths_and_shell_syntax() {
        for good in ["bash", "gtk4", "lib32-mesa", "c++", "foo@1.2_x"] {
            assert!(is_name(good), "{good}");
        }
        for bad in ["", "-S", ".hidden", "a b", "a/b", "a;b", "a$(x)", "ä"] {
            assert!(!is_name(bad), "{bad}");
        }
    }

    #[test]
    fn wrap_breaks_at_spaces_and_splits_long_words() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij kl", 4), ["abcd", "efgh", "ij", "kl"]);
        assert!(wrap("   ", 10).is_empty());
    }

    #[test]
    fn capture_reports_failures_and_accepts_the_documented_exceptions() {
        assert_eq!(capture(&["sh", "-c", "printf ok"]).unwrap(), "ok");
        assert_eq!(capture(&["sh", "-c", "echo bad >&2; exit 3"]), err("bad"));
        assert_eq!(capture(&["sh", "-c", "exit 3"]), err("sh failed (3)."));
        let empty = Capture { empty_ok: true, ..Default::default() };
        assert_eq!(capture_with(&["sh", "-c", "exit 1"], empty).unwrap().0, "");
        assert!(capture_with(&["sh", "-c", "exit 2"], empty).is_err());
        let report = Capture { accept_report: true, ..Default::default() };
        assert_eq!(capture_with(&["sh", "-c", "echo r; exit 1"], report).unwrap(), ("r\n".to_string(), 1));
    }

    #[test]
    fn a_command_that_outlives_its_timeout_is_killed_with_its_children() {
        let started = std::time::Instant::now();
        let argv = ["sh".to_string(), "-c".to_string(), "sleep 30 & sleep 30".to_string()];
        assert!(run_captured(&argv, Duration::from_millis(200), None).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
