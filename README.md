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
| Skipped packages | AUR targets declined in this session; confirm one again |
| Update package-menu | Install GitHub `main` |
| Settings | See below |

`package-menu --aur-helper yay` selects a helper for one launch.
AUR search starts after two characters; repository packages filter locally.

## Settings

Stored in `$XDG_CONFIG_HOME/package-menu/config.json`.

| Setting | Effect |
| --- | --- |
| Use AUR helper | paru, yay, Aura 4+ or custom commands. Without a helper AUR is off. |
| Use Traur | Scans AUR installs and updates with `traur` from PATH. Inactive while `traur` is not installed. |
| Use makepkg wrapper | Shown while Traur is on. Bundled build-time guard for paru/yay; used only by package-menu. |
| VirusTotal API key | Saved in `virustotal.key` (`0600`). `VT_API_KEY` overrides it. |
| Package details | Expanded or compact. |

## Traur

package-menu runs the system `traur` (JSON schema 2), shows its report and
follows its verdict. It adds no rules and never installs, configures or
whitelists anything in Traur.

| Verdict | Behaviour |
| --- | --- |
| Trusted, Ok | Proceed |
| Sketchy | `Continue? [Y/n]` |
| Suspicious, Malicious, no verdict | Report, then `Continue anyway? [y/N]` |

A declined target is skipped; other packages continue. With **Use Traur** off
nothing is scanned or blocked. If `traur` is removed while the setting is on,
AUR operations are blocked until it is reinstalled or the setting is turned off.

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
