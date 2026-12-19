# vwm
#
#   make                build
#   make install        build, install to ~/.local/bin and start vwm from ~/.xinitrc
#   make uninstall      undo the install
#   make test           run the unit tests
#
# Pick a look at build time:
#   make install THEME=nord STYLE=flat
# or change the two defaults below.

# tokyo-night | gruvbox | catppuccin | nord
THEME ?= tokyo-night
# pills | flat | minimal
STYLE ?= pills
# The binary goes to $(PREFIX)/bin. For /usr/local, sudo is used for the copy only.
PREFIX ?= $(HOME)/.local

export THEME STYLE PREFIX

all: build

build:
	./install.sh --build

install:
	./install.sh

uninstall:
	./install.sh --uninstall

test:
	cargo test

clean:
	cargo clean --target-dir target

.PHONY: all build install uninstall test clean
