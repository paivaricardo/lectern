# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Build, test and install Lectern without a Rust toolchain on the host.
#
# Every Cargo and Meson command runs inside the GNOME 51 SDK (Flatpak), with the
# Rust and LLVM SDK extensions, sccache and a CARGO_HOME shared by all worktrees.
# Nothing here depends on the path of the main checkout, so the same targets
# work in any git worktree.
#
#   make build                      compile (debug)
#   make test [TEST_ARGS=filter]    run the tests on a headless GTK display
#                                   (LECTERN_TEST_PROCESSES=N: the GTK tests in N processes, 4 by default)
#   make lint                       rustfmt, clippy, cargo deny, cargo machete and reuse lint
#   make fmt                        format the code
#   make cargo ARGS='tree'          run any cargo command inside the SDK
#   make po                         regenerate po/lectern.pot and merge the translations
#   make package                    build the release Flatpak and run its tests; installs nothing
#   make install [MANIFEST=file]    build and install the Flatpak (user installation)
#   make run [MANIFEST=file]        install, then launch the app
#
#   Commands are quiet; V=1 prints them, and make -n always does.

.DEFAULT_GOAL := build

# Paths below are relative to the repository root.
ifneq ($(abspath $(dir $(lastword $(MAKEFILE_LIST)))),$(CURDIR))
$(error Run make from the repository root, or use make -C <root>)
endif
.PHONY: help dirs build test lint fmt cargo po package install run

# --- Settings (override on the command line) ---------------------------------

SDK           ?= org.gnome.Sdk//51
BUILDER       ?= org.flatpak.Builder
MANIFEST      ?= build-aux/io.github.paivaricardo.Lectern.Devel.json
JOBS          ?= 3
DEV_TOOLS     ?= $(HOME)/.local/share/lectern-dev/bin
CARGO_DIR     ?= $(HOME)/.cache/lectern-dev/cargo
SCCACHE_CACHE ?= $(HOME)/.cache/sccache
BUILD_DIR     ?= _build
CONFIG_RS     ?= crates/lectern-gtk/src/config.rs
ARGS          ?=
V             ?= 0
TEST_ARGS     ?=
TEST_RUNNER   ?= $(CURDIR)/build-aux/shard-tests.py

Q := $(if $(filter 1,$(V)),,@)

RUST_EXT := /usr/lib/sdk/rust-stable
LLVM_EXT := /usr/lib/sdk/llvm23

# The app ID comes from the manifest; only its "id" field is read.
APP_ID = $(shell python3 -B -c 'import json, sys; print(json.load(open(sys.argv[1]))["id"])' $(MANIFEST))

# In a worktree, the git metadata lives in the main checkout's .git directory.
GIT_COMMON_DIR := $(abspath $(shell git rev-parse --git-common-dir))

# --- The SDK sandbox ----------------------------------------------------------

SDK_FILESYSTEMS := \
	--filesystem=$(CURDIR) \
	--filesystem=$(GIT_COMMON_DIR):ro \
	--filesystem=$(CARGO_DIR) \
	--filesystem=$(SCCACHE_CACHE) \
	--filesystem=$(DEV_TOOLS):ro

# Flatpak shares /tmp and XDG_RUNTIME_DIR between all SDK sandboxes, so the
# per-run names (sccache socket, Broadway display) are set by the scripts in
# build-aux/, not here. DEV_TOOLS on PATH gives cargo its deny and machete
# subcommands.
SDK_ENV := \
	--env=PATH=$(RUST_EXT)/bin:$(LLVM_EXT)/bin:$(DEV_TOOLS):/usr/bin:/bin \
	--env=CARGO_HOME=$(CARGO_DIR) \
	--env=CARGO_BUILD_JOBS=$(JOBS) \
	--env=RUSTC_WRAPPER=$(DEV_TOOLS)/sccache \
	--env=SCCACHE_DIR=$(SCCACHE_CACHE) \
	--env=CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=clang \
	--env=CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS=-Clink-arg=-fuse-ld=$(RUST_EXT)/bin/mold \
	--env=GSETTINGS_BACKEND=memory

# Without network: the tests, so a test can never reach a real service (the
# sandbox then has a network namespace of its own).
SDK_RUN := flatpak run $(SDK_FILESYSTEMS) $(SDK_ENV) --cwd=$(CURDIR)
# With network: Meson and Cargo, which may download crates.
SDK_RUN_NET := $(SDK_RUN) --share=network

# sdk-exec.sh stops the sccache server when the command ends (see the script).
SDK_EXEC := $(CURDIR)/build-aux/sdk-exec.sh
CARGO    := $(SDK_RUN_NET) --command=$(SDK_EXEC) $(SDK) cargo
MESON    := $(SDK_RUN_NET) --command=$(SDK_EXEC) $(SDK) meson
# Nor the session bus: a test can never reach the keyring, its portal or any
# other service of the user's session.
HEADLESS := $(SDK_RUN) --no-session-bus --env=DBUS_SESSION_BUS_ADDRESS=disabled: \
	--command=$(SDK_EXEC) $(SDK) $(CURDIR)/build-aux/run-headless.sh

# --- Targets ------------------------------------------------------------------

help:
	@sed -n 's/^#   //p' $(firstword $(MAKEFILE_LIST))

dirs:
	@mkdir -p $(CARGO_DIR) $(SCCACHE_CACHE)

# Meson generates config.rs (app ID, version and paths).
$(CONFIG_RS): $(CONFIG_RS).in $(dir $(CONFIG_RS))meson.build meson.build meson_options.txt | dirs
	$(Q)if [ -f $(BUILD_DIR)/meson/build.ninja ]; then \
		$(MESON) setup --reconfigure $(BUILD_DIR)/meson --prefix=/usr; \
	else \
		$(MESON) setup $(BUILD_DIR)/meson --prefix=/usr; \
	fi

build: $(CONFIG_RS)
	$(Q)$(CARGO) build

# Compile with network (crates may need downloading), then run offline. The
# runner (build-aux/shard-tests.py) deals the tests of lectern-gtk out to a few
# processes, each on a Broadway display of its own; the others run as they are.
test: $(CONFIG_RS)
	$(Q)python3 -B build-aux/shard-tests-selftest.py
	$(Q)python3 -B build-aux/fetch-fonts-selftest.py
	$(Q)python3 -B build-aux/fonts-manifest.py --check
	$(Q)$(CARGO) test --no-run $(TEST_ARGS)
	$(Q)$(HEADLESS) cargo test --offline --config 'target."cfg(unix)".runner=["python3","-B","$(TEST_RUNNER)"]' $(TEST_ARGS)

# clippy fails on any warning (-D warnings), the pedantic ones included. The
# second pass is the core with its `testing` feature on (the fake Instapaper
# and the core for the tests of an interface): the feature only adds, and this
# keeps it so.
# cargo deny needs the network for the RustSec database. machete reads cargo
# metadata (--with-metadata) to know a crate's library name, such as gettextrs
# for gettext-rs. reuse runs on the host: it lives in a Python virtualenv.
# `check` compiles the app alone, as `build` does: the tests turn on features of
# the dependencies (`tokio/macros`) that would hide a use of them in the app.
lint: $(CONFIG_RS)
	$(Q)$(CARGO) fmt --all -- --check
	$(Q)$(CARGO) check --workspace
	$(Q)$(CARGO) clippy --workspace --all-targets -- -D warnings
	$(Q)$(CARGO) clippy -p lectern-core --all-targets --features testing -- -D warnings
	$(Q)$(CARGO) deny check
	$(Q)$(CARGO) machete --with-metadata
	$(Q)$(DEV_TOOLS)/reuse lint

fmt: $(CONFIG_RS)
	$(Q)$(CARGO) fmt --all

cargo: $(CONFIG_RS)
	$(Q)$(CARGO) $(ARGS)

# Meson's gettext targets: xgettext writes the template from po/POTFILES.in,
# then msgmerge brings every language in po/LINGUAS up to date with it.
po: $(CONFIG_RS)
	$(Q)$(MESON) compile -C $(BUILD_DIR)/meson lectern-pot
	$(Q)$(MESON) compile -C $(BUILD_DIR)/meson lectern-update-po

# The release package, as the CI builds it: the only build here with the full
# optimization, which once took 55 GB for one small function. The cap, in KB of
# address space for each process, makes such a build fail instead of the machine.
PACKAGE_CAP ?= 15000000
package:
	$(Q)ulimit -v $(PACKAGE_CAP) && flatpak run $(BUILDER) --force-clean --disable-rofiles-fuse \
		--state-dir=$(BUILD_DIR)/flatpak-builder $(BUILD_DIR)/flatpak build-aux/io.github.paivaricardo.Lectern.json

# Inside the org.flatpak.Builder sandbox, rofiles-fuse fails to mount
# ("fusermount: file descriptor 4 is not a socket"), so the build works on
# plain copies of the cache instead.
install:
	$(Q)flatpak run $(BUILDER) --user --install --force-clean --disable-rofiles-fuse \
		--state-dir=$(BUILD_DIR)/flatpak-builder $(BUILD_DIR)/flatpak $(MANIFEST)

run: install
	$(Q)flatpak run $(APP_ID)
