#!/bin/sh
# Build vwm, install it, and start it from ~/.xinitrc.
#
#   ./install.sh              build, install, hook into ~/.xinitrc
#   ./install.sh --build      build only
#   ./install.sh --uninstall  undo what the install did
#
# Settings, as environment variables (`make install THEME=nord` passes them on):
#   THEME    tokyo-night (default) | gruvbox | catppuccin | nord
#   STYLE    flat (default) | pills | minimal
#   PREFIX   where to install; default ~/.local (the binary goes to $PREFIX/bin)
#   XINITRC  set to 0 to leave ~/.xinitrc alone

set -eu

THEME=${THEME:-tokyo-night}
STYLE=${STYLE:-flat}
PREFIX=${PREFIX:-$HOME/.local}
XINITRC=${XINITRC:-1}

bindir=$PREFIX/bin
xinitrc=$HOME/.xinitrc
mark='# added by vwm install'

say() { printf '%s\n' "$*"; }
die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

cd "$(dirname "$0")"

# The path as it should be written into files: with $HOME left for the shell to expand.
case $bindir in
    "$HOME"/*) shown_bindir="\$HOME${bindir#"$HOME"}" ;;
    *) shown_bindir=$bindir ;;
esac

# Run a command, with sudo only when the target directory is not ours to write.
as_owner() {
    if [ -w "$bindir" ] || { [ ! -e "$bindir" ] && mkdir -p "$bindir" 2>/dev/null; }; then
        "$@"
    elif have sudo; then
        say "  $bindir needs root: using sudo"
        sudo "$@"
    else
        die "cannot write to $bindir (and there is no sudo). Choose another PREFIX."
    fi
}

# The file that sets PATH for the login shell.
profile_file() {
    case ${SHELL##*/} in
        fish) say "$HOME/.config/fish/conf.d/vwm.fish" ;;
        zsh) say "$HOME/.zprofile" ;;
        bash) if [ -f "$HOME/.bash_profile" ]; then say "$HOME/.bash_profile"; else say "$HOME/.profile"; fi ;;
        *) say "$HOME/.profile" ;;
    esac
}

# Remove the lines we marked from a file; delete the file if nothing else is left.
unmark() {
    [ -f "$1" ] || return 0
    grep -qF "$mark" "$1" || return 0
    grep -vF "$mark" "$1" > "$1.vwm-tmp" || true
    if [ -s "$1.vwm-tmp" ]; then
        cat "$1.vwm-tmp" > "$1"
    else
        rm -f "$1"
    fi
    rm -f "$1.vwm-tmp"
    say "  cleaned $1"
}

build() {
    have cargo || die "cargo not found. Install Rust first: your distribution's 'rust'/'cargo' package, or https://rustup.rs"
    case $THEME in tokyo-night | gruvbox | catppuccin | nord) ;; *) die "unknown THEME '$THEME' (tokyo-night, gruvbox, catppuccin, nord)" ;; esac
    case $STYLE in pills | flat | minimal) ;; *) die "unknown STYLE '$STYLE' (pills, flat, minimal)" ;; esac
    say "Building vwm ($THEME, $STYLE)"
    # --target-dir: the binary must be where install_binary looks for it, even
    # when CARGO_TARGET_DIR or a cargo config points builds somewhere else.
    cargo build --release --locked --target-dir target --features "$THEME $STYLE"
}

install_binary() {
    as_owner mkdir -p "$bindir"
    # Install under a new name and rename: replacing the file of a running vwm in place fails.
    as_owner install -m 755 target/release/vwm "$bindir/vwm.new"
    as_owner mv -f "$bindir/vwm.new" "$bindir/vwm"
    say "Installed $bindir/vwm"
}

add_to_path() {
    case ":$PATH:" in *":$bindir:"*) return 0 ;; esac
    file=$(profile_file)
    if [ -f "$file" ] && grep -qF "$mark" "$file"; then
        return 0
    fi
    mkdir -p "$(dirname "$file")"
    case $file in
        *.fish) say "fish_add_path -g \"$shown_bindir\"  $mark" >> "$file" ;;
        *) say "export PATH=\"$shown_bindir:\$PATH\"  $mark" >> "$file" ;;
    esac
    say "Added $bindir to PATH in $file (takes effect at your next login)"
}

hook_xinitrc() {
    [ "$XINITRC" = 0 ] && return 0
    line="exec \"$shown_bindir/vwm\"  $mark"

    if [ ! -f "$xinitrc" ]; then
        {
            say '#!/bin/sh'
            say '# Programs to start with your session go above the exec line, each ending in &'
            say "$line"
        } > "$xinitrc"
        say "Created $xinitrc"
        return 0
    fi
    if grep -Eq '^[[:space:]]*exec[[:space:]].*vwm' "$xinitrc"; then
        say "$xinitrc already starts vwm"
        return 0
    fi

    cp -p "$xinitrc" "$xinitrc.before-vwm"
    previous=$(grep -En '^[[:space:]]*exec[[:space:]]' "$xinitrc" | head -n 1 || true)
    if [ -n "$previous" ]; then
        # Nothing after an exec ever runs, so vwm has to go in front of the one
        # that is there. The old line stays, untouched, for when you uninstall.
        number=${previous%%:*}
        {
            head -n $((number - 1)) "$xinitrc.before-vwm"
            say "$line"
            tail -n +"$number" "$xinitrc.before-vwm"
        } > "$xinitrc"
        say "$xinitrc: vwm now starts in place of: ${previous#*:}"
    else
        say "$line" >> "$xinitrc"
        say "$xinitrc: added the line that starts vwm"
    fi
    say "  (previous version kept as $xinitrc.before-vwm)"
}

# What the default key bindings launch. None of it is needed to build.
check_tools() {
    missing=''
    need() {
        label=$1
        shift
        for tool in "$@"; do
            have "$tool" && return 0
        done
        missing="$missing\n  $label: $*"
    }
    need 'start X' startx
    need 'terminal' st terminator xterm x-terminal-emulator
    need 'browser' firefox firefox-esr librewolf chromium chromium-browser brave brave-browser google-chrome-stable
    need 'launcher' rofi dmenu_run
    need 'fonts' fc-match
    need 'volume keys' wpctl pactl amixer mixer
    need 'brightness keys' brightnessctl light xbacklight backlight
    need 'screenshots' maim scrot
    need 'screen lock' slock i3lock xsecurelock
    if [ -n "$missing" ]; then
        say ''
        say 'Not installed yet (any one per line will do):'
        printf '%b\n' "${missing#\\n}"
    fi
}

uninstall() {
    if [ -e "$bindir/vwm" ]; then
        as_owner rm -f "$bindir/vwm"
        say "Removed $bindir/vwm"
    fi
    unmark "$xinitrc"
    unmark "$(profile_file)"
    [ -f "$xinitrc.before-vwm" ] && say "  your earlier $xinitrc is still at $xinitrc.before-vwm"
    say 'vwm is uninstalled.'
}

case ${1:-} in
    '')
        build
        install_binary
        add_to_path
        hook_xinitrc
        check_tools
        say ''
        say 'Done. Log in on a text console and run: startx'
        say 'Inside vwm: [M]+/ shows every key, [M]+Shift+Q twice quits.  ([M] is the Super/Win key)'
        ;;
    --build) build ;;
    --uninstall) uninstall ;;
    *) die "unknown option '$1' (use --build, --uninstall, or nothing)" ;;
esac
