# Changelog

## 2.0.0 — 2026-12-07

package-menu is now one Rust program (Ratatui, Nucleo, Crossterm) instead of
Python and fzf. Python 3 and fzf are no longer needed. Settings, panel state
and the VirusTotal key are kept.

### Changed

- **Packages** replaces Find & install, Installed / uninstall and Downgrade: one
  list of repository, AUR and installed packages with All / Installed /
  Available filters (Alt+1/2/3), installed marks, multi-select and Install,
  Uninstall, Reinstall and Downgrade (Enter or Alt+I, Alt+U, Alt+R, Alt+G).
  When an action applies to only part of a selection, the packages left out are
  shown first.
- Package lists, AUR search, AUR details and PKGBUILD previews load in the
  background; the interface keeps responding.
- Settings show their current values on the list; the panel describes the option.
- Traur 0.8.0+: Traur's own `traur prebuild` decides before an AUR recipe runs.
  paru runs it itself (`PreBuildCommand`; package-menu offers `traur setup`), yay
  builds through the bundled makepkg gate, other helpers get `traur scan --json`
  first. Each AUR package runs in its own helper call.

### Added

- Search mode setting: Exact (default) or Fuzzy.
- GitHub Releases with a prebuilt x86_64 binary and `SHA256SUMS`, and PKGBUILDs
  for `package-menu`, `package-menu-bin` and `package-menu-git`.

### Removed

- **Update package-menu**: package-menu no longer updates itself; updates come
  from pacman.
- **Skipped packages** and the **Use makepkg wrapper** setting: with Use Traur on,
  yay uses the makepkg gate automatically and Traur decides.

### Upgrading from 1.x

- `~/.config/package-menu/config.json`, the panel state and `virustotal.key` are
  read as before. Settings 2.0 does not know are kept; `wrapper_enabled` and
  `wrapper_command` are dropped when settings are saved.
- The 1.x in-app updater cannot install 2.0: it stops with "missing required
  package-menu files" and changes nothing. Install 2.0 as the README describes.

## 1.3.4 and earlier

The Python and fzf version. It is kept, unmaintained, on the
[`legacy-python`](https://github.com/ajsem1337/package-menu/tree/legacy-python) branch.
