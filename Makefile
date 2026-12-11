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
#   make lint                       rustfmt check and clippy
#   make fmt                        format the code
#   make cargo ARGS='tree'          run any cargo command inside the SDK
#   make install [MANIFEST=file]    build and install the Flatpak (user installation)
#   make run [MANIFEST=file]        install, then launch the app

.DEFAULT_GOAL := build
.PHONY: help dirs build test lint fmt cargo install run

# --- Settings (override on the command line) ---------------------------------

SDK           ?= org.gnome.Sdk//51
BUILDER       ?= org.flatpak.Builder
MANIFEST      ?= build-aux/it.dottorblaster.cauldron.Devel.json
JOBS          ?= 3
DEV_TOOLS     ?= $(HOME)/.local/share/lectern-dev/bin
CARGO_DIR     ?= $(HOME)/.cache/lectern-dev/cargo
SCCACHE_CACHE ?= $(HOME)/.cache/sccache
BUILD_DIR     ?= _build
CONFIG_RS     ?= src/config.rs
ARGS          ?=
TEST_ARGS     ?=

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

# Each sandbox has a private /tmp, so the sccache server socket is never shared
# between worktrees that build at the same time; the disk cache is.
SDK_ENV := \
	--env=PATH=$(RUST_EXT)/bin:$(LLVM_EXT)/bin:/usr/bin:/bin \
	--env=CARGO_HOME=$(CARGO_DIR) \
	--env=CARGO_BUILD_JOBS=$(JOBS) \
	--env=RUSTC_WRAPPER=$(DEV_TOOLS)/sccache \
	--env=SCCACHE_DIR=$(SCCACHE_CACHE) \
	--env=SCCACHE_SERVER_UDS=/tmp/sccache.sock \
	--env=CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=clang \
	--env=CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS=-Clink-arg=-fuse-ld=$(RUST_EXT)/bin/mold \
	--env=GSETTINGS_BACKEND=memory

# Without network: the tests, so a test can never reach a real service.
SDK_RUN := flatpak run $(SDK_FILESYSTEMS) $(SDK_ENV) --cwd=$(CURDIR)
# With network: Meson and Cargo, which may download crates.
SDK_RUN_NET := $(SDK_RUN) --share=network

# sdk-exec.sh stops the sccache server when the command ends (see the script).
SDK_EXEC := $(CURDIR)/build-aux/sdk-exec.sh
CARGO    := $(SDK_RUN_NET) --command=$(SDK_EXEC) $(SDK) cargo
MESON    := $(SDK_RUN_NET) --command=$(SDK_EXEC) $(SDK) meson
HEADLESS := $(SDK_RUN) --command=$(SDK_EXEC) $(SDK) $(CURDIR)/build-aux/run-headless.sh

# --- Targets ------------------------------------------------------------------

help:
	@sed -n 's/^#   //p' $(firstword $(MAKEFILE_LIST))

dirs:
	@mkdir -p $(CARGO_DIR) $(SCCACHE_CACHE)

# Meson generates config.rs (app ID, version and paths). No secret option is
# passed here: the Instapaper keys only exist in the Flatpak manifest.
$(CONFIG_RS): $(CONFIG_RS).in meson.build meson_options.txt | dirs
	if [ -f $(BUILD_DIR)/meson/build.ninja ]; then \
		$(MESON) setup --reconfigure $(BUILD_DIR)/meson --prefix=/usr; \
	else \
		$(MESON) setup $(BUILD_DIR)/meson --prefix=/usr; \
	fi

build: $(CONFIG_RS)
	$(CARGO) build

# Compile with network (crates may need downloading), then run offline.
test: $(CONFIG_RS)
	$(CARGO) test --no-run
	$(HEADLESS) cargo test --offline $(TEST_ARGS)

lint: $(CONFIG_RS)
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --all-targets

fmt: $(CONFIG_RS)
	$(CARGO) fmt --all

cargo: $(CONFIG_RS)
	$(CARGO) $(ARGS)

install:
	flatpak run $(BUILDER) --user --install --force-clean \
		--state-dir=$(BUILD_DIR)/flatpak-builder $(BUILD_DIR)/flatpak $(MANIFEST)

run: install
	flatpak run $(APP_ID)
