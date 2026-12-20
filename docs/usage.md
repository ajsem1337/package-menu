# Usage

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

Commands and data access: [OPERATIONS.md](../OPERATIONS.md).
