# Makefile for rust-system-monitor
# SPDX-License-Identifier: GPL-2.0-or-later

PREFIX      ?= /usr/local
BINDIR      ?= $(PREFIX)/bin
APPDIR      ?= $(PREFIX)/share/applications
METAINDIR   ?= $(PREFIX)/share/metainfo
ICONDIR     ?= $(PREFIX)/share/icons/hicolor

APP_ID       = com.github.rust-system-monitor
BIN_NAME     = rust-system-monitor
RELEASE_BIN  = target/release/$(BIN_NAME)

# Default target: build the release binary.
all: $(RELEASE_BIN)

# Cargo decides what is out of date.
$(RELEASE_BIN): FORCE
	cargo build --release --locked

FORCE:

# Developer convenience: build debug + run unit tests.
dev:
	cargo build

test:
	cargo test

# Tests of the widgets; needs a display (or xvfb-run).
ui-test:
	cargo test --lib -- --ignored

screenshots:
	./scripts/grab-screenshot.sh

fmt:
	cargo fmt

clippy:
	cargo clippy --all-targets -- -D warnings

clean:
	cargo clean

# Install system-wide (needs root) or into a home directory with
# `make install PREFIX=$$HOME/.local`.
install:
	@test -x $(RELEASE_BIN) || { echo "Run 'make' first."; exit 1; }
	install -d $(DESTDIR)$(BINDIR)
	install -d $(DESTDIR)$(APPDIR)
	install -d $(DESTDIR)$(METAINDIR)
	install -d $(DESTDIR)$(ICONDIR)/scalable/apps
	install -d $(DESTDIR)$(ICONDIR)/symbolic/apps

	install -m 0755 $(RELEASE_BIN) $(DESTDIR)$(BINDIR)/$(BIN_NAME)
	install -m 0644 data/$(APP_ID).desktop $(DESTDIR)$(APPDIR)/
	install -m 0644 data/$(APP_ID).appdata.xml $(DESTDIR)$(METAINDIR)/
	install -m 0644 data/icons/scalable/$(APP_ID).svg \
		$(DESTDIR)$(ICONDIR)/scalable/apps/
	install -m 0644 data/icons/symbolic/$(APP_ID)-symbolic.svg \
		$(DESTDIR)$(ICONDIR)/symbolic/apps/

	gtk-update-icon-cache -f -t $(DESTDIR)$(ICONDIR) || true
	update-desktop-database $(DESTDIR)$(APPDIR) || true

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/$(BIN_NAME)
	rm -f $(DESTDIR)$(APPDIR)/$(APP_ID).desktop
	rm -f $(DESTDIR)$(METAINDIR)/$(APP_ID).appdata.xml
	rm -f $(DESTDIR)$(ICONDIR)/scalable/apps/$(APP_ID).svg
	rm -f $(DESTDIR)$(ICONDIR)/symbolic/apps/$(APP_ID)-symbolic.svg
	gtk-update-icon-cache -f -t $(DESTDIR)$(ICONDIR) || true

# Debian package build (requires dpkg-buildpackage / dh-cargo).
deb: clean
	dpkg-buildpackage -us -uc -b

# RPM package build.
rpm: clean
	rpmbuild -ba packaging/$(BIN_NAME).spec

# AppImage universal binary. Requires linuxdeploy + gtk4 plugin.
appimage: $(RELEASE_BIN)
	./build-appimage.sh

.PHONY: all dev FORCE ui-test screenshots test fmt clippy clean install uninstall deb rpm appimage
