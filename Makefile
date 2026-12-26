# GNU-standard install layout. A user install is the same target with a
# different prefix: `make install prefix=$HOME/.local`.
PREFIX ?= /usr/local
prefix ?= $(PREFIX)
exec_prefix ?= $(prefix)
bindir ?= $(exec_prefix)/bin
datarootdir ?= $(prefix)/share
datadir ?= $(datarootdir)

INSTALL ?= install
INSTALL_PROGRAM ?= $(INSTALL) -Dm755
INSTALL_DATA ?= $(INSTALL) -Dm644

APP_ID := io.github.ferrocull.Ferrocull
ICON_SIZES := 128x128 256x256

appsdir := $(DESTDIR)$(datadir)/applications
icondir := $(DESTDIR)$(datadir)/icons/hicolor

binary := target/release/ferrocull

app_name := Ferrocull.app
app_dir := target/release/osx
app_contents := $(app_dir)/$(app_name)/Contents

uname_s := $(shell uname -s)

.PHONY: build app install uninstall update-caches FORCE

build: $(binary)

# Cargo runs every time, because only it knows everything the binary is built
# from, such as the embedded fonts. Never under sudo, though: it would litter
# target/ with root-owned artifacts and rebuild against root's registry cache.
$(binary): FORCE
	@if [ -z "$$SUDO_USER" ] && [ -z "$$DOAS_USER" ]; then \
		cargo build --release; \
	elif [ -f $@ ]; then \
		echo "Using $@ as it is. If the source changed, run 'make build' as your own user first." >&2; \
	else \
		echo "$@ is missing. Run 'make build' as your own user first." >&2; \
		exit 1; \
	fi

FORCE:

# The platform is checked here rather than inside the recipes, so the wrong
# target fails before the release build starts.
ifeq ($(uname_s),Darwin)

# The old bundle is removed first: macOS can kill an app whose signed binary
# was overwritten in place.
app: $(binary)
	rm -rf $(app_dir)/$(app_name)
	mkdir -p $(app_contents)/MacOS $(app_contents)/Resources
	cp assets/macos/Info.plist $(app_contents)/Info.plist
	cp $(binary) $(app_contents)/MacOS/ferrocull
	cp assets/macos/Ferrocull.icns $(app_contents)/Resources/Ferrocull.icns
	codesign --force --deep --sign - $(app_dir)/$(app_name)
	@echo "Created $(app_dir)/$(app_name). Drag it to /Applications to install it."

install:
	@echo "'make install' is for Linux. On macOS, run 'make app' and drag $(app_name) to /Applications." >&2
	@exit 1

else

app:
	@echo "'make app' builds a macOS application bundle and only runs on macOS." >&2
	@exit 1

install: $(binary)
	$(INSTALL_PROGRAM) $(binary) $(DESTDIR)$(bindir)/ferrocull
	$(INSTALL_DATA) assets/$(APP_ID).desktop $(appsdir)/$(APP_ID).desktop
	$(INSTALL_DATA) logo.svg $(icondir)/scalable/apps/$(APP_ID).svg
	@for size in $(ICON_SIZES); do \
		$(INSTALL_DATA) "assets/icons/$$size.png" \
			"$(icondir)/$$size/apps/$(APP_ID).png" || exit 1; \
	done
	@$(MAKE) --no-print-directory update-caches

endif

uninstall:
	rm -f $(DESTDIR)$(bindir)/ferrocull
	rm -f $(appsdir)/$(APP_ID).desktop
	rm -f $(icondir)/scalable/apps/$(APP_ID).svg
	@for size in $(ICON_SIZES); do \
		rm -f "$(icondir)/$$size/apps/$(APP_ID).png" || exit 1; \
	done
	@$(MAKE) --no-print-directory update-caches

# Distro packaging runs these itself once the staged tree is unpacked, so skip
# them whenever DESTDIR points at a staging root.
update-caches:
	@if [ -z "$(DESTDIR)" ] && command -v update-desktop-database >/dev/null 2>&1; then \
		update-desktop-database "$(appsdir)"; \
	fi
	@if [ -z "$(DESTDIR)" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then \
		gtk-update-icon-cache --ignore-theme-index "$(icondir)"; \
	fi
