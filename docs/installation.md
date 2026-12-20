# Installation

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

To build from source, use the PKGBUILDs in [`packaging/`](../packaging) (not in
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

## Upgrading from 1.x

Settings, panel state and the VirusTotal key carry over. The 1.x **Update
package-menu** entry cannot install 2.0; it stops without changing anything.

- Installed with pacman (`package-menu-git`): install one of the packages above;
  pacman replaces the old package.
- Installed with `make install`: run `make install` for 2.0 with the same
  `PREFIX`, then remove the 1.x files it leaves behind:
  `rm -rf "$PREFIX"/share/package-menu/{app.py,guard.py,VERSION,__pycache__}`.
