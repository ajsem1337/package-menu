# package-menu

![Made with AI](https://raw.githubusercontent.com/ajsem1337/ajsem1337/main/assets/made-with-ai.svg)
[![CI](https://img.shields.io/github/actions/workflow/status/ajsem1337/package-menu/tests.yml?branch=main&style=for-the-badge&logo=githubactions&logoColor=F2C9DC&label=CI&labelColor=161B22)](https://github.com/ajsem1337/package-menu/actions/workflows/tests.yml)

TUI for Arch Linux packages: pacman, AUR helpers, Traur, downgrade, VirusTotal.
One Rust program (Ratatui, Nucleo).

## Installation

From the AUR; it updates like any other AUR package:

```sh
paru -S package-menu-bin    # or: yay -S package-menu-bin
```

Requires pacman and sudo. Optional: `paru`, `yay` or Aura 4+ for the AUR, `traur` (0.8.0+),
`downgrade`, `xdg-utils`.

Building from source and upgrading from 1.x: [installation](https://github.com/ajsem1337/package-menu/blob/main/docs/installation.md).

## Usage

Run `package-menu`.

| Entry | Action |
| --- | --- |
| Packages | Browse, install, remove, reinstall and downgrade packages |
| Remove orphans | Remove dependencies nothing needs anymore |
| VirusTotal | Check a file or SHA-256 hash; no files are uploaded |
| Update system | Update repository and AUR packages |
| Settings | AUR helper, Traur, VirusTotal key, view and search mode |

| Key | Action |
| --- | --- |
| Enter / Esc | Confirm or install / back |
| Tab | Select several packages |
| Alt+I, Alt+U, Alt+R, Alt+G | Install, uninstall, reinstall, downgrade |
| Alt+1, Alt+2, Alt+3 | All, installed, available packages |
| Ctrl+O | Settings |

All keys, settings and Traur checks: [usage](https://github.com/ajsem1337/package-menu/blob/main/docs/usage.md).
Commands it runs and data it reads: [OPERATIONS.md](OPERATIONS.md).

## Development

```sh
make test
cargo run
```

Releases: [development](https://github.com/ajsem1337/package-menu/blob/main/docs/development.md). Changes: [CHANGELOG.md](CHANGELOG.md).
The Python version stays unmaintained on the
[`legacy-python`](https://github.com/ajsem1337/package-menu/tree/legacy-python) branch.

## License

MIT: [LICENSE](LICENSE).

---

<p align="center"><sub>Built by <a href="https://github.com/ajsem1337">ajsem</a> with AI assistance.</sub></p>
