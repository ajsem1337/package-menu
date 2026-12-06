# Operations and privacy

## Commands

| Action | Command |
| --- | --- |
| Repository install | `sudo pacman -S --needed -- repo/package ...` |
| AUR install (paru/yay) | `HELPER -S --needed --aur -- package ...` |
| AUR install (Aura 4+) | `aura -A -- package ...` |
| Remove | `sudo pacman -Rns -- package ...` |
| Orphan cleanup | `pacman -Qdtq`, then `sudo pacman -Rns --` with the results |
| Repository update (paru/yay) | `HELPER -Syu --repo` |
| Repository update (Aura 4+) | `aura -Syu` |
| AUR update (paru/yay) | Query upgrades, then `HELPER -S --aur -- package` per target |
| AUR update (Aura 4+) | Compare versions, then `aura -A -- package` per target |
| Update (no helper) | `sudo pacman -Syu` |
| Downgrade | `sudo downgrade --cached-only --ignore=never ...` |
| AUR report | `traur scan NAME --json` |

Mixed installs run repository packages before AUR. Downgrades use pacman and
paru/yay caches. Package managers handle transaction confirmation and sudo
authentication. Repository updates finish independently before the AUR phase.
AUR targets run separately; after a stopped target package-menu asks before the
remaining ones. Packages already upgraded as dependencies are not reinstalled.

With Traur enabled, every AUR install and update target is checked before its
recipe runs, by Traur's own `traur prebuild` decision where the helper allows it.
A scanner that is missing, fails or reports nothing valid is never a pass.

- **paru**: `PreBuildCommand = /usr/bin/traur prebuild` in the `[bin]` section of
  the configuration paru reads (`$PARU_CONF`, `$XDG_CONFIG_HOME/paru/paru.conf`,
  else `/etc/paru.conf`), written by `traur setup`. paru runs it in each package
  directory before any makepkg call, so `prepare()`, `pkgver()` and `build()` run
  only after Traur's decision. package-menu checks the entry before each AUR target
  and offers to run `traur setup`; without it nothing is built.
- **yay**: the bundled `makepkg-wrapper` is passed through `--makepkg`. Before every
  makepkg call that reads the PKGBUILD (metadata, source download, `--nobuild` and
  build calls) it runs `traur prebuild DIR` with the user's Traur configuration,
  then `/usr/bin/makepkg` with loader/shell control variables removed. A pass
  covers later calls of the same yay run for the same recipe bytes, Traur binary
  and Traur settings. It refuses alternate build scripts, symlinked or escaping
  inputs, inputs changed during the scan, environment overrides beyond compiler
  flags and disabled integrity checks (`--skippgpcheck` only with yay's
  `--verifysource` download; signatures are checked in its next call).
- **Aura, custom**: `traur scan NAME --json` before the helper runs; Trusted and Ok
  proceed, Malicious stops, anything else asks `[y/N]`. This checks the AUR
  package, not the local build directory.

Paru/yay update candidates come from `HELPER -Qua --color never`; Aura/custom use
AUR version comparisons with `vercmp`. No AUR upgrades means no Traur checks.
Aura/custom version checks do not predict VCS rebuilds or custom helper plans.
Custom helpers use the configured install/update argument lists. Missing helpers
select pacman-only mode before an operation. Generic custom full-update commands
retain their native behavior; select Paru/yay or Aura syntax for managed per-target updates.
Helper failures and cancellations are not retried. Traur's pacman hook and timer
belong to the Traur package; nothing is installed as a global `makepkg`.

## Network and files

- AUR RPC supplies search results and metadata. PKGBUILD previews use AUR cgit;
  previews are displayed as text, not executed.
- Package managers and Traur use their normal upstreams.
- **Update package-menu** downloads the latest `main` source archive from GitHub
  over HTTPS. After confirmation, it replaces installed application files and
  restarts the app. Configuration and state are untouched. Pacman-owned files
  are refused; failed replacements restore the previous files when possible.
- VirusTotal receives a SHA-256 and API key to retrieve an existing report.
  Files are never uploaded. Missing reports or zero detections do not prove safety.
- The optional key is stored in `~/.config/package-menu/virustotal.key` (0600).
- Helper settings are stored in `$XDG_CONFIG_HOME/package-menu/config.json`,
  defaulting to `~/.config/package-menu/config.json`.
- The yay gate keeps its per-run passes in `$XDG_STATE_HOME/package-menu/guard/passed`
  (default `~/.local/state/package-menu/guard/passed`, mode 0700).
- Preview/selector caches use private temporary files, removed on exit.
- Fzf theme settings are read as data. Shortcuts and package details appear in
  the right pane. AUR search failures show an error notice, not a status counter.
- AUR installs/updates with Traur pause after completion to keep
  reports readable. Returning to the menu clears terminal output/scrollback;
  external tools keep their own logs.

Python starts fzf, its preview/search callbacks, package queries and the
commands above. Transactions use argument arrays; fzf callbacks use shell-escaped
arguments. `pacman-conf` supplies cache directories.
