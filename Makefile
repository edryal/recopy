APP_ID := org.codeberg.edryal.recopy
PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
DATADIR := $(PREFIX)/share
BIN := target/release/recopy

.PHONY: build install uninstall

build:
	cargo build --release --locked

$(BIN): $(wildcard src/*) $(wildcard assets/*) Cargo.toml Cargo.lock
	cargo build --release --locked

install: $(BIN)
	install -Dm755 "$(BIN)" "$(DESTDIR)$(BINDIR)/recopy"
	install -d "$(DESTDIR)$(DATADIR)/applications"
	sed "s|@BINDIR@|$(BINDIR)|" "assets/$(APP_ID).desktop" > "$(DESTDIR)$(DATADIR)/applications/$(APP_ID).desktop"

uninstall:
	rm -f "$(DESTDIR)$(BINDIR)/recopy"
	rm -f "$(DESTDIR)$(DATADIR)/applications/$(APP_ID).desktop"
