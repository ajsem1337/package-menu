# package-menu

![Made with AI](https://raw.githubusercontent.com/ajsem1337/ajsem1337/main/assets/made-with-ai.svg)

TUI for Arch Linux packages: pacman, AUR helpers, Traur, downgrade, VirusTotal.
Inspired by [Omarchy](https://omarchy.org). One Rust program (Ratatui, Nucleo).

## Install

Installation and updates go through pacman. Your settings in
`~/.config/package-menu` are never touched by an install or update.

| Package | Source |
| --- | --- |
| `package-menu-bin` | Prebuilt binary from GitHub Releases, checked against its SHA-256 |
| `package-menu` | Release source, built locally with Cargo |
| `package-menu-git` | Latest `main`, built locally with Cargo |

The PKGBUILDs are in [`packaging/`](packaging). Rust and Cargo are needed only
to build. Runtime needs pacman; optional: `paru`/`yay`/Aura, `traur`,
`downgrade`, `xdg-utils`.

From a checkout, for a personal install:

```sh
make
make install PREFIX="$HOME/.local"   # ~/.local/bin must be on PATH
```

`PREFIX`, `DESTDIR` and `BIN` (a prebuilt binary) are supported; `make uninstall`
removes the files again. package-menu has no updater of its own.

## Menu

| Entry | Action |
| --- | --- |
| Packages | Repository, AUR and installed packages in one list |
| Remove orphans | Remove unused dependencies |
| VirusTotal | Look up a file or SHA-256; nothing is uploaded |
| Update system | Update with the selected helper or pacman |
| Settings | See below |

**Packages** filters all, installed or available packages (Alt+1/2/3) without
reading the lists again. Installed packages carry a mark and their own colour;
the source column tells repository, AUR and local packages apart. Several
packages can be selected for one action. When an action applies to only part of
a selection, the packages left out and the reason are shown before anything
runs. The lists are read again after every operation.

`package-menu --aur-helper yay` selects a helper for one launch;
`package-menu --list repos|installed|aur [query]` prints JSON.
AUR search starts after two characters; repository packages filter locally.

## Settings

Stored in `$XDG_CONFIG_HOME/package-menu/config.json`, shared with the Python
version.

| Setting | Effect |
| --- | --- |
| Use AUR helper | paru, yay, Aura 4+ or custom commands. Without a helper AUR is off. |
| Use Traur | Traur checks AUR packages before their recipe runs (see below). Inactive while `traur` is not installed. |
| VirusTotal API key | Saved in `virustotal.key` (`0600`). `VT_API_KEY` overrides it. |
| Package details | Expanded or compact. |
| Search mode | Exact (default): the typed text is part of the name, list order. Fuzzy: its letters in order, best matches first. |

## Traur

package-menu uses the system `traur` (0.8.0+) and its own decision,
`traur prebuild`: Trusted and Ok build; Sketchy, Suspicious and inconclusive
scans ask `[y/N]`; Malicious stops (`traur allow NAME` is Traur's own,
permanent override). package-menu adds no rules.

| Helper | Check before the recipe runs |
| --- | --- |
| paru | paru runs `traur prebuild` itself (`PreBuildCommand`). If it is not configured, package-menu offers `traur setup`, which shows the change to `paru.conf` and asks. |
| yay | Bundled makepkg gate (`--makepkg`) runs `traur prebuild` before every makepkg call that reads the recipe. Traur's own yay wrapper lets `--nobuild` and `--verifysource` run unscanned. |
| Aura, custom | Traur's report on the AUR package (`traur scan NAME --json`), same decisions. |

Each AUR package runs in its own helper call; after one is stopped,
package-menu asks before the rest. With **Use Traur** off package-menu scans
nothing (a paru configured by `traur setup` still runs `traur prebuild`). If
`traur` is removed while the setting is on, AUR operations stop until it is
reinstalled or the setting is turned off.

## Keys

| Key | Action |
| --- | --- |
| Up / Down | Move |
| Enter / Esc | Confirm or install / back |
| Alt+I, Alt+U, Alt+R, Alt+G | Install, uninstall, reinstall, downgrade (Packages) |
| Alt+1, Alt+2, Alt+3 | All, installed, available packages |
| Tab / Shift+Tab | Select or unselect, then move |
| Ctrl+A | Update system (main menu) / select all matches (Packages) |
| Ctrl+D | Clear selected matches |
| Ctrl+O | Settings (main menu, Packages) |
| Alt+P | Show / hide the right panel |
| Shift+Left/Right | Resize the panel |
| Shift+Up/Down | Scroll the panel |
| Alt+D | Compact / full package details |
| Alt+B | AUR PKGBUILD |
| Alt+T | Traur report (Use Traur on) |

The right panel is the same in every menu: navigation and panel shortcuts on
top, then what the open menu adds (its shortcuts, the description of the
highlighted entry or setting, package details). Repository and AUR packages use
one field layout; AUR-only facts (maintainer, votes, popularity, out-of-date
flag) follow in an **AUR** section. Panel width and visibility are kept in
`$XDG_STATE_HOME/package-menu/panel` (default `~/.local/state`).

Commands and data access: [OPERATIONS.md](OPERATIONS.md).

## Development

```sh
make test     # unit tests and end-to-end tests with stand-in package managers
cargo run
```

Releases: pushing a `vX.Y.Z` tag that matches `VERSION` makes GitHub Actions
test and build the release binary and create a **draft** release with the
archive and its `SHA256SUMS`; nothing is public until the draft is published.

MIT — [LICENSE](LICENSE) · [Omarchy attribution](LICENSE-OMARCHY).

---

<p align="center"><sub>Built by <a href="https://github.com/ajsem1337">ajsem</a> with AI assistance.</sub></p>
