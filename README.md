# package-menu

![Made with AI](https://raw.githubusercontent.com/ajsem1337/ajsem1337/main/assets/made-with-ai.svg)

TUI for Arch Linux packages: pacman, AUR helpers, Traur, downgrade, VirusTotal.
Inspired by [Omarchy](https://omarchy.org).

## Install

Requires Python 3.11+, fzf 0.74.5+, pacman. Optional: `downgrade`, `traur`, `xdg-open`.

```sh
git clone https://github.com/ajsem1337/package-menu.git
cd package-menu
make install PREFIX="$HOME/.local"   # ~/.local/bin must be on PATH
# or, pacman-managed:
makepkg -si
```

`PREFIX` and `DESTDIR` are supported. **Update package-menu** replaces a
`make install` installation with GitHub `main` and restarts; pacman-owned files
are updated with `git pull && makepkg -si`.

## Menu

| Entry | Action |
| --- | --- |
| Find & install | Search and install repository and AUR packages |
| Installed / uninstall | Remove installed packages |
| Remove orphans | Remove unused dependencies |
| Downgrade | Restore versions from local caches |
| VirusTotal | Look up a file or SHA-256; nothing is uploaded |
| Update system | Update with the selected helper or pacman |
| Update package-menu | Install GitHub `main` |
| Settings | See below |

`package-menu --aur-helper yay` selects a helper for one launch.
AUR search starts after two characters; repository packages filter locally.

## Settings

Stored in `$XDG_CONFIG_HOME/package-menu/config.json`.

| Setting | Effect |
| --- | --- |
| Use AUR helper | paru, yay, Aura 4+ or custom commands. Without a helper AUR is off. |
| Use Traur | Traur checks AUR packages before their recipe runs (see below). Inactive while `traur` is not installed. |
| VirusTotal API key | Saved in `virustotal.key` (`0600`). `VT_API_KEY` overrides it. |
| Package details | Expanded or compact. |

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
| Enter / Esc | Confirm / back |
| Tab / Shift+Tab | Select / unselect (package lists) |
| Ctrl+A | Update system (main menu) / select all (package lists) |
| Ctrl+D | Clear selection |
| Ctrl+O | Settings (main menu, package lists) |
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
flag) follow in an **AUR** section.

Panel width and visibility apply to every menu and are kept between runs in
`$XDG_STATE_HOME/package-menu/panel` (default `~/.local/state`).

Commands and data access: [OPERATIONS.md](OPERATIONS.md).

## Development

```sh
make test
python3 -I app.py
```

MIT — [LICENSE](LICENSE) · [Omarchy attribution](LICENSE-OMARCHY).

---

<p align="center"><sub>Built by <a href="https://github.com/ajsem1337">ajsem</a> with AI assistance.</sub></p>
