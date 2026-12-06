"""makepkg gate for yay: Traur's own `traur prebuild` decides before makepkg reads the recipe.

yay has no pre-build hook and Traur's makepkg wrapper lets `--nobuild` (prepare(), pkgver())
and `--verifysource` run before it scans. This gate covers every call that reads the PKGBUILD;
the verdict, the questions and the blocking policy are Traur's. paru does not need it: there
`traur setup` makes paru run `traur prebuild` itself. This is a scanner gate, not a sandbox.
"""

import getopt
import hashlib
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys

HOME = Path.home()
STATE = Path(os.environ.get("XDG_STATE_HOME") or HOME / ".local/state") / "package-menu/guard"
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or HOME / ".cache")
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or HOME / ".config")
SCANNER = Path(shutil.which("traur") or "/usr/bin/traur")
PASSED = STATE / "passed"
REAL_MAKEPKG = "/usr/bin/makepkg"
SHORT_OPTIONS = "AcCdD:efFghiLmop:rRsSV"
LONG_OPTIONS = [
    "allsource", "check", "clean", "cleanbuild", "config=", "dir=", "force", "geninteg",
    "help", "holdver", "ignorearch", "install", "key=", "log", "noarchive", "nobuild",
    "nocolor", "nocheck", "nodeps", "noextract", "noprepare", "nosign", "packagelist",
    "printsrcinfo", "repackage", "rmdeps", "sign", "skipchecksums", "skipinteg",
    "skippgpcheck", "source", "syncdeps", "verifysource", "version", "asdeps",
    "noconfirm", "needed", "noprogressbar",
]


class Blocked(Exception):
    pass


def safe_text(value):
    return re.sub(r"[\x00-\x1f\x7f-\x9f]", "?", str(value))[:800]


def request_directory(argv, cwd):
    """Parse options without sourcing the PKGBUILD, including metadata calls."""
    try:
        options, trailing = getopt.gnu_getopt(argv, SHORT_OPTIONS, LONG_OPTIONS)
    except getopt.GetoptError as error:
        raise Blocked(f"Unsupported makepkg arguments: {error}") from error
    if any(option in ("-h", "--help", "-V", "--version") for option, _ in options):
        return None
    directory = Path(cwd)
    script = "PKGBUILD"
    fakeroot = any(option == "-F" for option, _ in options)
    # yay downloads with --verifysource --skippgpcheck and verifies signatures in its
    # next call (--nobuild), where skipping them stays blocked.
    verify_only = any(option == "--verifysource" for option, _ in options)
    for option, value in options:
        if option in ("-D", "--dir"):
            if not fakeroot:
                directory = Path(value) if Path(value).is_absolute() else Path(cwd) / value
        elif option == "-p":
            script = value
        elif option in ("--skipchecksums", "--skipinteg") or (option == "--skippgpcheck" and not verify_only):
            raise Blocked("Source integrity/signature checks must not be disabled.")
    # makepkg accepts environment overrides after options. Do not accept overrides
    # that can select a different input file or executable after the scan.
    allowed_overrides = {"CFLAGS", "CXXFLAGS", "CPPFLAGS", "LDFLAGS", "MAKEFLAGS", "RUSTFLAGS", "CC", "CXX"}
    for argument in trailing:
        name, separator, _ = argument.partition("=")
        if not separator or name.rstrip("+") not in allowed_overrides:
            raise Blocked(f"Unsupported makepkg environment override: {safe_text(name)}")
    directory = directory.resolve(strict=True)
    candidate = directory / script
    if candidate.absolute() != directory / "PKGBUILD":
        raise Blocked("Alternate build scripts are not covered; use the standard PKGBUILD filename.")
    if not candidate.exists():
        raise Blocked(f"No PKGBUILD in {safe_text(directory)}")
    if candidate.is_symlink() or not candidate.is_file():
        raise Blocked("PKGBUILD must be a regular, non-symlink file.")
    return directory


def fingerprint(directory, include_times=True):
    """Detect input edits during scanning; never reuse a pass by package name."""
    digest = hashlib.sha256()
    count = 0
    for parent, dirs, files in os.walk(directory, followlinks=False):
        # Generated build outputs are not AUR recipes. They are NOT claimed to
        # have been audited by this gate; downloaded/upstream code is a limitation.
        if Path(parent) == directory:
            dirs[:] = [name for name in dirs if name not in {".git", "src", "pkg"}]
        dirs.sort()
        for name in sorted(dirs + files):
            path = Path(parent) / name
            relative = str(path.relative_to(directory))
            info = path.lstat()
            if stat.S_ISLNK(info.st_mode):
                try:
                    resolved = path.resolve(strict=True)
                    target_relative = resolved.relative_to(directory)
                    target_info = resolved.stat()
                except (OSError, ValueError, RuntimeError):
                    raise Blocked(f"Recipe symlink escapes the recipe or has no readable target: {safe_text(relative)}") from None
                if not stat.S_ISREG(target_info.st_mode) or target_relative.parts[0] in {".git", "src", "pkg"}:
                    raise Blocked(f"Recipe symlink does not target a checked regular input: {safe_text(relative)}")
                # REUSE license links such as LICENSES/0BSD.txt -> ../LICENSE
                # are normal. Bind the pass to BOTH the link and target bytes.
                digest.update(f"symlink:{os.readlink(path)}".encode() + b"\0")
                if include_times:
                    digest.update(f"{info.st_mtime_ns}:{info.st_ctime_ns}".encode())
                path, info = resolved, target_info
            if stat.S_ISDIR(info.st_mode):
                continue
            if not stat.S_ISREG(info.st_mode):
                raise Blocked(f"Non-regular recipe input: {safe_text(relative)}")
            count += 1
            if count > 4096:
                raise Blocked("Too many local inputs to check automatically.")
            digest.update(relative.encode() + b"\0")
            digest.update(str(info.st_size).encode())
            if include_times:
                digest.update(f"{info.st_mtime_ns}:{info.st_ctime_ns}".encode())
            if not include_times:
                with path.open("rb") as source:
                    for chunk in iter(lambda: source.read(1024 * 1024), b""):
                        digest.update(chunk)
            elif info.st_size <= 1024 * 1024:
                with path.open("rb") as source:
                    digest.update(source.read(1024 * 1024 + 1))
    return digest.hexdigest()


def scanner_environment():
    # Traur runs with the user's own Traur configuration, as it does from a
    # shell; no caller-controlled loader or interpreter environment.
    environment = {"PATH": "/usr/bin:/bin", "HOME": str(HOME), "LANG": "C.UTF-8",
                   "XDG_CONFIG_HOME": str(CONFIG), "XDG_CACHE_HOME": str(CACHE)}
    if os.environ.get("TERM"):
        environment["TERM"] = os.environ["TERM"]
    return environment


def helper_session():
    """Identify the helper process (pid and start time) that makepkg calls belong to."""
    pid = os.getppid()
    for _ in range(16):
        try:
            process = Path("/proc") / str(pid)
            fields = (process / "stat").read_text().rsplit(") ", 1)[1].split()
            if (process / "comm").read_text().strip() in {"paru", "yay"}:
                return f"{pid}:{fields[19]}"
            pid = int(fields[1])
            if pid <= 1:
                break
        except (OSError, ValueError, IndexError):
            break
    return f"manual:{os.getpid()}"


def gate(directory, scanner=None, passed=None):
    scanner = SCANNER if scanner is None else scanner
    passed = PASSED if passed is None else passed
    before = fingerprint(directory)
    if not scanner.is_file() or not os.access(scanner, os.X_OK):
        # Enabled protection without its scanner is never an approval.
        raise Blocked("Traur is not installed; nothing was checked. Install traur or turn off Use Traur in package-menu Settings.")
    # A helper calls makepkg several times per package. A pass (a Trusted/Ok verdict or
    # a yes to Traur's question) covers the same helper run's later calls for the same
    # recipe bytes, Traur binary and Traur settings, and nothing else.
    try:
        settings = (CONFIG / "traur/config.toml").read_bytes()
    except OSError:
        settings = b""
    key = hashlib.sha256("\0".join([
        helper_session(), str(directory), fingerprint(directory, include_times=False),
        hashlib.sha256(scanner.read_bytes()).hexdigest(), hashlib.sha256(settings).hexdigest(),
    ]).encode()).hexdigest()
    marker = passed / key
    if marker.is_file():
        return
    print(f"[AUR protection] traur prebuild {safe_text(directory)}", file=sys.stderr, flush=True)
    # Traur writes only to stderr and the terminal; keep the helper's stdout clean.
    code = subprocess.call([str(scanner), "prebuild", str(directory)], env=scanner_environment(),
                           stdin=subprocess.DEVNULL, stdout=2)
    if code < 0 or code in (130, 143):
        raise KeyboardInterrupt
    if before != fingerprint(directory):
        raise Blocked("Recipe inputs changed during the scan. Run the command again.")
    if code:
        raise Blocked("Traur stopped the build; nothing was built.")
    passed.mkdir(mode=0o700, parents=True, exist_ok=True)
    marker.touch(mode=0o600)


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv == ["--package-menu-wrapper-version"]:
        print("package-menu wrapper " + (Path(__file__).resolve().parent / "VERSION").read_text().strip())
        return 0
    try:
        directory = request_directory(argv, Path.cwd())
        if directory is not None:
            gate(directory)
        # This is the original system binary, not this wrapper again.
        environment = dict(os.environ)
        for name in list(environment):
            if name in {"BUILDFILE", "CHDIR", "BASH_ENV", "ENV", "LD_PRELOAD", "LD_LIBRARY_PATH"} or name.startswith("BASH_FUNC_"):
                environment.pop(name)
        os.execve(REAL_MAKEPKG, [REAL_MAKEPKG, *argv], environment)
    except KeyboardInterrupt:
        print("\n[AUR protection] Scan cancelled.", file=sys.stderr)
        return 130
    except (Blocked, OSError, ValueError, UnicodeError, subprocess.SubprocessError) as error:
        for index, line in enumerate(str(error).splitlines()[:8]):
            prefix = "[AUR protection] BLOCKED: " if index == 0 else "  "
            print(prefix + safe_text(line), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
