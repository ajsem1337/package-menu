# Operations and privacy

## Commands

| Action | Command |
| --- | --- |
| Repository install | `sudo pacman -S --needed -- repo/package ...` |
| Repository reinstall | `sudo pacman -S -- repo/package ...` |
| AUR install (paru/yay) | `HELPER -S --needed --aur -- package`, one call per package |
| AUR install (Aura 4+) | `aura -A -- package`, one call per package |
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
remaining ones and names the packages that were not installed or updated.
Packages already upgraded as dependencies are not reinstalled.

The interface is suspended while a command runs: pacman, the helper and Traur
use the normal terminal, and Ctrl+C reaches them, not package-menu. Their
output stays in the terminal's normal screen. After AUR operations with Traur
and after errors package-menu waits for Enter so reports stay readable.

With Traur enabled, every AUR install and update target is checked before its
recipe runs, by Traur's own `traur prebuild` decision where the helper allows it.
A scanner that is missing, fails or reports nothing valid is never a pass.

- **paru**: `PreBuildCommand = /usr/bin/traur prebuild` in the `[bin]` section of
  the configuration paru reads (`$PARU_CONF`, `$XDG_CONFIG_HOME/paru/paru.conf`,
  else `/etc/paru.conf`), written by `traur setup`. paru runs it in each package
  directory before any makepkg call, so `prepare()`, `pkgver()` and `build()` run
  only after Traur's decision. package-menu checks the entry before each AUR target
  and offers to run `traur setup`; without it nothing is built.
- **yay**: `/usr/share/package-menu/makepkg-wrapper` (a link to the package-menu
  program) is passed through `--makepkg`. Before every makepkg call that reads the
  PKGBUILD (metadata, source download, `--nobuild` and build calls) it runs
  `traur prebuild DIR` with the user's Traur configuration, then `/usr/bin/makepkg`
  with loader/shell control variables removed. Traur's output goes to stderr, so
  yay reads only makepkg's. A pass covers later calls of the same yay run for the
  same recipe bytes, Traur binary and Traur settings. It refuses alternate build
  scripts, symlinked or escaping inputs, inputs changed during the scan,
  environment overrides beyond compiler flags and disabled integrity checks
  (`--skippgpcheck` only with yay's `--verifysource` download; signatures are
  checked in its next call).
- **Aura, custom**: `traur scan NAME --json` before the helper runs; Trusted and Ok
  proceed, Malicious stops, anything else asks `[y/N]`. This checks the AUR
  package, not the local build directory.

Paru/yay update candidates come from `HELPER -Qua --color never`; Aura/custom use
AUR version comparisons with `vercmp`. No AUR upgrades means no Traur checks.
Aura/custom version checks do not predict VCS rebuilds or custom helper plans.
Custom helpers use the configured install/update argument lists. A configured
helper that is not installed means pacman-only mode. Generic custom full-update
commands retain their native behavior; select Paru/yay or Aura syntax for managed
per-target updates. Helper failures and cancellations are not retried. Traur's
pacman hook and timer belong to the Traur package; nothing is installed as a
global `makepkg`.

## Network and files

- AUR RPC supplies search results and metadata. PKGBUILD previews use AUR cgit;
  previews are displayed as text, not executed.
- Package managers and Traur use their normal upstreams.
- package-menu downloads no updates of itself. New versions come from pacman
  (`package-menu`, `package-menu-bin`, `package-menu-git`).
- VirusTotal receives a SHA-256 and API key to retrieve an existing report.
  Files are never uploaded. Missing reports or zero detections do not prove safety.
- The optional key is stored in `~/.config/package-menu/virustotal.key` (0600).
- Settings are stored in `$XDG_CONFIG_HOME/package-menu/config.json`, defaulting
  to `~/.config/package-menu/config.json`. Keys it does not know are kept.
- Panel width and visibility: `$XDG_STATE_HOME/package-menu/panel`.
- The yay gate keeps its per-run passes in `$XDG_STATE_HOME/package-menu/guard/passed`
  (default `~/.local/state/package-menu/guard/passed`, mode 0700).
- Colours come from the generated fzf theme when one exists (read as data),
  otherwise Catppuccin Mocha.

Repository and installed package lists come from `pacman -Si` and `pacman -Qi`,
read in the background; AUR searches, details and PKGBUILD previews also load in
the background, so the interface keeps responding. Commands are argument arrays;
nothing goes through a shell. `pacman-conf` supplies cache directories.
