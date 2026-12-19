# vwm
#
#   make                build
#   make install        build, install to ~/.local/bin and start vwm from ~/.xinitrc
#   make uninstall      undo the install
#
# Pick a look at build time:
#   make install THEME=nord STYLE=pills
# or change the two defaults below.
#
# Works with both GNU make and BSD make.

# tokyo-night | gruvbox | catppuccin | nord
THEME ?= tokyo-night
# flat | pills | minimal
STYLE ?= flat
# The binary goes to $(PREFIX)/bin. For /usr/local, sudo is used for the copy only.
PREFIX ?= $(HOME)/.local

RUN = THEME="$(THEME)" STYLE="$(STYLE)" PREFIX="$(PREFIX)" ./install.sh

all: build

build:
	$(RUN) --build

install:
	$(RUN)

uninstall:
	$(RUN) --uninstall

test:
	cargo test

clean:
	cargo clean --target-dir target

.PHONY: all build install uninstall test clean
