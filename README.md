# vwm

A small tiling window manager for X11, written in Rust.

- Windows split like panes in [Terminator](https://gnome-terminator.org): a new
  one opens to the right of, or below, the one you are in. Nothing rearranges
  by itself. One key switches a tag to automatic master/stack instead.
- The keys are Terminator's letters, moved to the Super key.
- A top bar with tags shown as application icons, the window title, and
  keyboard layout, volume, CPU, memory, disk, network, battery, date and time.
- A bottom line that shows the most useful keys, and a full cheat sheet.

Everything is configured in one Rust file and compiled in.

## Install

    git clone https://github.com/valfz/vwm
    cd vwm
    make install

This builds vwm, puts it in `~/.local/bin`, adds that directory to your `PATH`
if it is missing, and makes `~/.xinitrc` start vwm (your previous `~/.xinitrc`
is kept as `~/.xinitrc.before-vwm`). Then log in on a text console and run
`startx`.

To update later: `git pull && ./update.sh`, then press `[M]+Shift+R`.

You need Rust 1.78 or newer (`cargo`) and an X server with `startx`. The default
keys expect `st` (or another terminal), a browser, and `rofi` or `dmenu`; the installer lists
what is missing. `make uninstall` undoes all of it.

## Keys

`[M]` is the Super key (Win, or Cmd on an Apple keyboard).

| Keys | Action |
| --- | --- |
| `[M]+Enter` | terminal |
| `[M]+Shift+E` / `[M]+Shift+O` | terminal to the right / below |
| `[M]+B` | browser |
| `[M]+P` | run a program |
| ``[M]+` `` | drop-down terminal |
| `[M]+arrows` or `[M]+H/J/K/L` | focus the window in that direction |
| `[M]+Tab` | focus the next window (`Shift`: previous) |
| `[M]+Shift+arrows` | move the window: swap with its neighbour, or take that edge of the screen |
| `[M]+Ctrl+arrows` | resize |
| `[M]+Shift+W` | close the window |
| `[M]+Shift+X` | zoom: the window fills the screen, the others wait behind it |
| `[M]+F` | fullscreen |
| `[M]+Shift+Space` | float / tile |
| `[M]+Space` | switch between splits and master/stack |
| `[M]+R` | rotate a split (side by side / stacked) |
| `[M]+1`…`9`, `0` | go to a tag |
| `[M]+Shift+1`…`9`, `0` | send the window to a tag |
| `[M]+Shift+T` | open a terminal on a new tag |
| `[M]+,` / `[M]+.` | previous / next tag |
| `[M]+Esc` | lock the screen |
| `Print` | screenshot (`Shift`: pick an area) |
| `[M]+Shift+B` | hide / show the bars |
| `[M]+/` | show every key |
| `[M]+Shift+R` | reload vwm in place, keeping all windows |
| `[M]+Shift+Q`, twice | quit vwm |

Focus follows the mouse. Hold `[M]` and drag a window onto another to swap
them; floating windows move with `[M]`+drag and resize with `[M]`+right-drag.
Click a tag to go to it, right-click to send the focused window there.

Tag 1 belongs to the terminal and tag 2 to the browser: going to one while it
is empty starts its program. Windows always open on the tag you are on.

## Stopping vwm

- `[M]+Shift+Q` twice within two seconds ends the session and closes every
  program in it.
- From a terminal: `pkill -x vwm`.
- If the screen is stuck: `Ctrl+Alt+F2`, log in, `pkill -x vwm`.

## Configure

Edit `src/config.rs` (keys, programs, fonts, sizes, which status items to
show), run `make install`, then press `[M]+Shift+R`.

Themes and bar styles are chosen when building:

    make install THEME=nord STYLE=pills

`THEME` is `tokyo-night` (default), `gruvbox`, `catppuccin` or `nord`.
`STYLE` is `flat` (default), `pills` or `minimal`.

## License

BSD 3-Clause. See [LICENSE](LICENSE).
