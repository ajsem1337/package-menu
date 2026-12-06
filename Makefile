PREFIX ?= /usr/local
DESTDIR ?=
CARGO ?= cargo
# The program to install: the release build, or a prebuilt binary (BIN=path).
BIN ?= target/release/package-menu

.PHONY: all build test install uninstall run

all: build

build:
	$(CARGO) build --release --locked

test:
	$(CARGO) test --locked --features test-hooks

# Installs files only. Settings in ~/.config/package-menu are never touched.
install:
	install -Dm755 "$(BIN)" "$(DESTDIR)$(PREFIX)/bin/package-menu"
	install -dm755 "$(DESTDIR)$(PREFIX)/share/package-menu"
	# The makepkg gate for yay is the same program under another name.
	ln -sfn ../../bin/package-menu "$(DESTDIR)$(PREFIX)/share/package-menu/makepkg-wrapper"
	install -Dm644 LICENSE "$(DESTDIR)$(PREFIX)/share/licenses/package-menu/LICENSE"
	install -Dm644 LICENSE-OMARCHY "$(DESTDIR)$(PREFIX)/share/licenses/package-menu/LICENSE-OMARCHY"

uninstall:
	rm -f "$(DESTDIR)$(PREFIX)/bin/package-menu" "$(DESTDIR)$(PREFIX)/share/package-menu/makepkg-wrapper"
	rm -rf "$(DESTDIR)$(PREFIX)/share/licenses/package-menu"
	-rmdir "$(DESTDIR)$(PREFIX)/share/package-menu"

run:
	$(CARGO) run --
