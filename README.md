# package-menu

![Made with AI](https://raw.githubusercontent.com/ajsem1337/ajsem1337/main/assets/made-with-ai.svg)

A TUI for managing Arch Linux system packages, inspired by [Omarchy](https://omarchy.org).

## Install

Requires Python 3.11+ and fzf 0.74.5+.
Optional: `downgrade`, `traur`, `xdg-open`.

```sh
git clone https://github.com/ajsem1337/package-menu.git
cd package-menu
make install PREFIX="$HOME/.local"
```

Add `~/.local/bin` to PATH.
For a pacman-managed system installation, build the included package instead:

```sh
makepkg -si
```

**Update package-menu** installs the latest GitHub `main` code after confirmation
and restarts the app. It supports `make install` installations, not pacman-owned
files. To update a locally built pacman package, pull the checkout and run
`makepkg -si` again. A plain `pacman -Syu` cannot update it without a package repository.

## Usage

```sh
package-menu
```

Pacman is the default. **Settings** provides:

- **Use AUR helper**, with a choice of paru, yay, Aura 4+ or custom commands.
- **Use Traur** scans AUR installs/updates with the system's `traur` and follows
  its verdict. Inactive, with a note, while `traur` is not installed.
- **Use makepkg wrapper** (shown while Traur is on) adds the bundled build-time
  guard (Paru/yay syntax).
- **VirusTotal API key**, entered privately.
- **Package details:** expanded or compact.

Traur's verdict is handled as Traur's own makepkg wrapper handles it: Trusted and
Ok proceed, Sketchy asks `Continue? [Y/n]`, and Suspicious, Malicious or a scan
without a verdict ask `Continue anyway? [y/N]` after showing the report. A declined
target is skipped while unrelated packages continue, and stays under **Skipped
packages**, where it can be confirmed later for that one operation. Nothing is
whitelisted.
The wrapper runs only through package-menu when enabled; it does not replace
the system `makepkg` or change global helper configuration.
Traur is optional and is never installed or modified by package-menu. With
**Use Traur** off, nothing is scanned or blocked and the wrapper is not used.
If `traur` is removed while the setting is on, AUR operations are blocked until
it is installed again or the setting is turned off.

Settings are saved in `~/.config/package-menu/config.json` (`XDG_CONFIG_HOME`
is respected). Without an available helper, AUR is disabled.
`--aur-helper yay` selects a helper for one launch.

- **Find & install:** search and install repository/AUR packages.
- **Installed / uninstall:** browse and remove installed packages.
- **Remove orphans:** remove unused dependencies.
- **Downgrade:** restore versions from local caches.
- **Update system:** update using the selected helper or pacman.
- **VirusTotal:** look up an existing report by file hash.

| Key | Action |
| --- | --- |
| Up / Down | Move through the left list |
| Enter / Esc | Confirm / back |
| Tab / Shift+Tab | Select / unselect packages |
| Ctrl+A | Update system in the main menu / select all matches in package lists |
| Ctrl+D | Clear package selection |
| Ctrl+O | Open Settings |
| Alt+P | Show / hide the right panel |
| Alt+D | Toggle compact / full package details |
| Alt+B | View AUR PKGBUILD |
| Alt+T | Traur report (with Use Traur on) |
| Shift+Left/Right | Resize panel |
| Shift+Up/Down | Scroll panel |

The right-hand pane holds shortcuts and package details.
AUR shortcuts appear only for AUR packages. In **Find &
install**, AUR search starts after two characters in the search box; repository
packages are filtered locally without that minimum.

VirusTotal can prompt for an API key, saved in `~/.config/package-menu/virustotal.key`
with permissions `0600`. `VT_API_KEY` overrides it. Files are never uploaded.

See [operations and privacy](OPERATIONS.md) for commands and data access.

## Development

```sh
make test
python3 -I app.py
```

Installation supports `PREFIX` and `DESTDIR`.

MIT — [LICENSE](LICENSE) · [Omarchy attribution](LICENSE-OMARCHY).

---

<p align="center"><sub>Built by <a href="https://github.com/ajsem1337">ajsem</a> with AI assistance.</sub></p>
