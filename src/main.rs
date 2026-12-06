//! package-menu: a terminal interface for pacman, AUR helpers, Traur, downgrade and VirusTotal.
//! It manages no packages itself; it builds commands for the system tools and shows their results.

mod app;
mod aur;
mod catalog;
mod commands;
mod guard;
mod ops;
mod panel;
mod settings;
mod theme;
mod tui;
mod util;

use catalog::{Kind, Record};
use serde_json::{Value, json};
use settings::{Ctx, Settings};
use util::{Error, Res, err, text};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "Usage: package-menu [--aur-helper EXECUTABLE|pacman] [--settings | --list repos|installed|aur [query]]";

extern "C" fn interrupted(_: libc::c_int) {}

/// Ctrl+C belongs to the command in the foreground (pacman, the helper, Traur): this program
/// only stops waiting at its own prompts. The handler is reset for every command it starts.
fn handle_interrupts() {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = interrupted as *const () as libc::sighandler_t;
        // No SA_RESTART: a prompt waiting for input returns, which cancels it.
        action.sa_flags = 0;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut());
    }
}

fn list(ctx: &Ctx, mode: &str, query: &str) -> Res<()> {
    let query_lower = query.to_lowercase();
    let records: Vec<Record> = match mode {
        "repos" | "installed" => catalog::load()?.records.into_iter()
            .filter(|r| if mode == "repos" { r.kind == Kind::Repo } else { r.installed })
            .filter(|r| r.name.to_lowercase().contains(&query_lower))
            .collect(),
        "aur" if ctx.helper.is_empty() => return err("AUR is disabled. Choose a helper in Settings."),
        "aur" => aur::search(query)?,
        _ => return err(USAGE),
    };
    println!("{}", Value::Array(records.iter().map(Record::to_json).collect()));
    Ok(())
}

fn cli(argv: &[String]) -> Res<()> {
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    match argv[..] {
        ["--version"] => {
            println!("package-menu {VERSION}");
            return Ok(());
        }
        ["--help"] | ["-h"] => {
            println!("{USAGE}");
            println!("Choose a helper in Settings. Without a helper, repository actions use pacman.");
            println!("--help, -h  Show this help\n--version   Show the installed version");
            return Ok(());
        }
        _ => {}
    }
    let mut settings = Settings::read()?;
    let mut rest = &argv[..];
    if let ["--aur-helper", helper, tail @ ..] = rest {
        // For this launch only; Settings keeps what was saved.
        settings.set("style", json!("auto"));
        settings.set("helper_enabled", json!(*helper != "pacman"));
        settings.set("helper", json!(helper));
        rest = tail;
    }
    let ctx = Ctx::new(&settings)?;
    match rest {
        [] => app::run(ctx, false),
        ["--settings"] => app::run(ctx, true),
        ["--list", mode, query @ ..] => list(&ctx, mode, &query.join(" ")),
        _ => err(USAGE),
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    // The bundled makepkg gate is a link to this program under that name.
    if std::path::Path::new(argv.first().map(String::as_str).unwrap_or_default()).file_name().is_some_and(|name| name == "makepkg-wrapper") {
        std::process::exit(guard::main(&argv[1..]));
    }
    handle_interrupts();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tui::restore();
        default_hook(info);
    }));
    match cli(&argv[1..]) {
        Ok(()) => {}
        Err(Error::Interrupted) => std::process::exit(130),
        Err(error) => {
            eprintln!("{}", text(&error.to_string()));
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_file_and_cargo_version_agree() {
        assert_eq!(include_str!("../VERSION").trim(), super::VERSION);
    }
}
