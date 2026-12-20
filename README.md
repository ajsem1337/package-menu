# package-menu

![Made with AI](https://raw.githubusercontent.com/ajsem1337/ajsem1337/main/assets/made-with-ai.svg)
[![CI](https://img.shields.io/github/actions/workflow/status/ajsem1337/package-menu/tests.yml?branch=main&style=for-the-badge&logo=githubactions&logoColor=F2C9DC&label=CI&labelColor=161B22)](https://github.com/ajsem1337/package-menu/actions/workflows/tests.yml)

TUI for Arch Linux packages: pacman, AUR helpers, Traur, downgrade, VirusTotal.
One Rust program (Ratatui, Nucleo).

Version 2 replaces the Python and fzf version, which stays unmaintained on the
[`legacy-python`](https://github.com/ajsem1337/package-menu/tree/legacy-python)
branch. Changes: [CHANGELOG.md](CHANGELOG.md).

## Install

Requires pacman and sudo. Optional: `paru`, `yay` or Aura 4+ for the AUR,
`traur` (0.8.0+), `downgrade`, `xdg-utils`. Rust and Cargo are needed only to
build from source.

From the AUR, [`package-menu-bin`](https://aur.archlinux.org/packages/package-menu-bin)
(the prebuilt x86_64 binary from
[GitHub Releases](https://github.com/ajsem1337/package-menu/releases), checked
against its SHA-256):

```sh
paru -S package-menu-bin    # or: yay -S package-menu-bin
```

`paru -Syu` and `yay -Syu` update it like any AUR package. package-menu has no
updater of its own. Updates never touch settings in `~/.config/package-menu`.

To build from source, use the PKGBUILDs in [`packaging/`](packaging) (not in
the AUR); update with `git pull` and `makepkg -si` again:

```sh
git clone https://github.com/ajsem1337/package-menu.git
cd package-menu/packaging/package-menu   # or package-menu-git
makepkg -si
```

| Package | Source |
| --- | --- |
| `package-menu-bin` | AUR; prebuilt binary from GitHub Releases |
| `package-menu` | `packaging/`; release source, built with Cargo |
| `package-menu-git` | `packaging/`; latest `main`, built with Cargo |

Without pacman, from a checkout:

```sh
make
make install PREFIX="$HOME/.local"   # ~/.local/bin must be on PATH
```

`PREFIX`, `DESTDIR` and `BIN` (a prebuilt binary) are supported; `make uninstall`
removes the files again.

### Upgrading from 1.x

Settings, panel state and the VirusTotal key carry over. The 1.x **Update
package-menu** entry cannot install 2.0; it stops without changing anything.

- Installed with pacman (`package-menu-git`): install one of the packages above;
  pacman replaces the old package.
- Installed with `make install`: run `make install` for 2.0 with the same
  `PREFIX`, then remove the 1.x files it leaves behind:
  `rm -rf "$PREFIX"/share/package-menu/{app.py,guard.py,VERSION,__pycache__}`.

## Menu

| Entry | Action |
| --- | --- |
| Packages | Browse, install, remove, reinstall and downgrade packages from the repositories and the AUR |
| Remove orphans | Remove dependencies no longer required by installed packages |
| VirusTotal | Check existing malware reports using a file or SHA-256 hash; no files are uploaded |
| Update system | Update repository and AUR packages using the configured helper, or pacman |
| Settings | See below |

**Packages** filters all, installed or available packages (Alt+1/2/3) without
reading the lists again. Installed packages carry a mark and their own colour;
the source column tells repository, AUR and local packages apart. Columns are
as wide as the longest matching name and version. The description is in the
panel, under the name; with the panel hidden (Alt+P) it follows the version on
the list. Several packages can be selected for one action. When an action
applies to only part of a selection, the packages left out and the reason are
shown before anything runs. The lists are read again after every operation.

`package-menu --aur-helper yay` selects a helper for one launch;
`package-menu --list repos|installed|aur [query]` prints JSON.
AUR search starts after two characters; repository packages filter locally.

## Settings

Stored in `$XDG_CONFIG_HOME/package-menu/config.json`, the same file 1.x used.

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

The right panel shows the highlighted entry on top: its name bold in the
theme's highlight colour, a blank line, its description. For a package,
**Package details** (source, state, version, sizes, packager, dates and other
short facts, licences last), **AUR information** (maintainer, votes,
popularity, out-of-date flag) and **Dependencies** (provides, conflicts,
replaces, required by, optional, make and check dependencies, **Depends On**
last) follow, set apart by thin lines with space around them, values in one
column. **Keyboard shortcuts** close the panel in every menu, groups in pairs
side by side when the panel is wide enough. Panel width and visibility
are kept in `$XDG_STATE_HOME/package-menu/panel` (default `~/.local/state`).

Commands and data access: [OPERATIONS.md](OPERATIONS.md).

## Development

```sh
make test     # unit tests and end-to-end tests with stand-in package managers
cargo run
```

Releases: pushing a `vX.Y.Z` tag that matches `VERSION` makes GitHub Actions
test and build the release binary and create a **draft** release with the
archive and its `SHA256SUMS`; nothing is public until the draft is published.
Publishing it updates `package-menu-bin` in the AUR (version and SHA-256 from
`SHA256SUMS`, regenerated `.SRCINFO`) and the copy in `packaging/`.

MIT — [LICENSE](LICENSE).

---

<p align="center"><sub>Built by <a href="https://github.com/ajsem1337">ajsem</a> with AI assistance.</sub></p>
