//! The whole configuration. Edit, run `make install`, then press Super+Shift+R:
//! vwm re-executes in place and your windows stay where they are.

use crate::icons::Icon;
use crate::layout::Dir::{Down, Left, Right, Up};
use crate::theme::{self, Style, Theme};
use crate::wm::Action::{self, *};

// ---- Look -------------------------------------------------------------------

/// Selected by a Cargo feature (`make install THEME=nord`), or name one here:
/// theme::TOKYO_NIGHT, theme::GRUVBOX, theme::CATPPUCCIN, theme::NORD.
pub const THEME: Theme = theme::SELECTED;

/// Selected by a Cargo feature (`make install STYLE=pills`), or name one here:
/// theme::PILLS, theme::FLAT, theme::MINIMAL.
pub const STYLE: Style = theme::SELECTED_STYLE;

/// A fontconfig pattern ("monospace", "JetBrains Mono:bold") or the absolute
/// path of a .ttf/.otf file.
pub const FONT: &str = "monospace";

// Sizes are pixels at 96 dpi and grow with Xft.dpi on HiDPI screens.
pub const FONT_SIZE: f32 = 13.0;
pub const BAR_HEIGHT: u32 = 21;
/// Space between windows and around the screen edge. Use an even number.
pub const GAP: u32 = 6;
pub const BORDER: u32 = 1;

/// Force a UI scale (1.0, 1.5, 2.0, ...) instead of deriving it from Xft.dpi.
pub const SCALE: Option<f32> = None;

/// Paint the root window in the theme background. Skipped when a wallpaper
/// has been set (feh, nitrogen, ...).
pub const PAINT_ROOT: bool = true;

/// Show only pinned tags, tags that hold windows, and the current one.
pub const HIDE_EMPTY_TAGS: bool = false;

/// The hint line at the bottom of the screen.
pub const BOTTOM_BAR: bool = true;

/// The modifier key in the hint bars: `None` draws the four-pane Super-key
/// icon, `Some("[M]")` writes that text in its place.
pub const MOD_LABEL: Option<&str> = None;

/// The modifier key wherever it is written as plain text. The brackets set it
/// apart from the letter key: Mod+M reads `[M]+M`.
pub const MOD_TEXT: &str = "[M]";

// ---- Behaviour --------------------------------------------------------------

/// Tags 1 to 9, then 0: the keys of the number row, left to right.
pub const NTAGS: usize = 10;

/// The window under the pointer gets focus.
pub const FOCUS_FOLLOWS_MOUSE: bool = true;
/// Moving focus with the keyboard also moves the pointer onto that window.
pub const MOUSE_FOLLOWS_FOCUS: bool = false;

/// Master/stack layout: width of the master column, and windows in it.
pub const MFACT: f32 = 0.55;
pub const NMASTER: usize = 1;

/// One press of a resize key moves a divider by this fraction of its split.
pub const RESIZE_STEP: f32 = 0.05;
/// One press of a move/resize key shifts a floating window by this many pixels.
pub const FLOAT_STEP: i32 = 40;

/// Quit must be pressed twice within this many seconds. 0 quits at once.
pub const QUIT_CONFIRM_SECS: u64 = 2;

/// Drop-down terminal size, as fractions of the screen (width, height).
pub const SCRATCHPAD_SIZE: (f32, f32) = (0.7, 0.6);

/// Going to an empty pinned tag (and starting on one) launches its program.
pub const LAUNCH_PINNED: bool = true;

// ---- Status bar -------------------------------------------------------------

/// strftime(3) formats.
pub const CLOCK_FORMAT: &str = "%H:%M";
pub const DATE_FORMAT: &str = "%a %d %b";

/// The filesystem whose usage is shown.
pub const DISK_PATH: &str = "/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Keyboard,
    Volume,
    Cpu,
    Memory,
    Disk,
    Network,
    Battery,
    Date,
    Clock,
}

/// Right side of the top bar, left to right. Delete or reorder freely; items
/// with nothing to report (no battery, no mixer) hide themselves.
pub const STATUS: &[Item] = &[
    Item::Keyboard,
    Item::Volume,
    Item::Cpu,
    Item::Memory,
    Item::Disk,
    Item::Network,
    Item::Battery,
    Item::Date,
    Item::Clock,
];

// ---- Programs ---------------------------------------------------------------

/// Command lines, run through `sh`. With several, the first whose program is
/// installed is the one that runs.
pub type Cmd = &'static [&'static str];

/// The fallbacks are started with dark colours, so nothing opens white.
pub const TERMINAL: Cmd = &[
    "st",
    "terminator",
    "xterm -bg '#1a1b26' -fg '#c0caf5' -cr '#c0caf5'",
    "x-terminal-emulator",
];

/// Not settled yet: the first one installed is used, and $BROWSER wins if set.
/// Once you have chosen, leave just that one.
pub const BROWSER: Cmd = &[
    "$BROWSER",
    "firefox",
    "firefox-esr",
    "librewolf",
    "chromium",
    "chromium-browser",
    "brave",
    "brave-browser",
    "google-chrome-stable",
];

pub const LAUNCHER: Cmd = &["rofi -show drun", "dmenu_run"];
pub const LOCK: Cmd = &["slock", "i3lock -c 1a1b26", "xsecurelock"];

macro_rules! shot {
    ($tool:literal) => {
        concat!($tool, r#" "$(mkdir -p ~/Pictures && echo ~/Pictures)/screenshot-$(date +%Y%m%d-%H%M%S).png""#)
    };
}
pub const SCREENSHOT: Cmd = &[shot!("maim"), shot!("scrot")];
pub const SCREENSHOT_AREA: Cmd = &[shot!("maim -s"), shot!("scrot -s")];

pub const VOLUME_UP: Cmd = &[
    "wpctl set-volume -l 1.0 @DEFAULT_AUDIO_SINK@ 5%+",
    "pactl set-sink-volume @DEFAULT_SINK@ +5%",
    "amixer -q set Master 5%+",
    "mixer vol=+5%",
];
pub const VOLUME_DOWN: Cmd = &[
    "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-",
    "pactl set-sink-volume @DEFAULT_SINK@ -5%",
    "amixer -q set Master 5%-",
    "mixer vol=-5%",
];
pub const VOLUME_MUTE: Cmd = &[
    "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle",
    "pactl set-sink-mute @DEFAULT_SINK@ toggle",
    "amixer -q set Master toggle",
    "mixer vol.mute=toggle",
];
pub const MIC_MUTE: Cmd = &[
    "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle",
    "pactl set-source-mute @DEFAULT_SOURCE@ toggle",
    "amixer -q set Capture toggle",
];
pub const BRIGHTNESS_UP: Cmd = &["brightnessctl -q set 5%+", "light -A 5", "xbacklight -inc 5", "backlight incr 5"];
pub const BRIGHTNESS_DOWN: Cmd = &["brightnessctl -q set 5%-", "light -U 5", "xbacklight -dec 5", "backlight decr 5"];

// ---- Applications and tags --------------------------------------------------

// Window classes (WM_CLASS instance or class, any case). A trailing `*`
// matches any ending. `xprop WM_CLASS` shows a window's class.

pub const TERMINALS: &[&str] = &[
    "terminator",
    "x-terminal-emulator",
    "xterm",
    "uxterm",
    "alacritty",
    "kitty",
    "st",
    "st-256color",
    "urxvt",
    "foot",
    "ghostty*",
    "wezterm*",
    "gnome-terminal*",
    "xfce4-terminal",
    "konsole",
    "tilix",
];

pub const BROWSERS: &[&str] = &[
    "firefox*",
    "navigator",
    "librewolf*",
    "chromium*",
    "google-chrome*",
    "brave*",
    "vivaldi*",
    "zen*",
    "floorp*",
    "microsoft-edge*",
    "opera*",
    "qutebrowser",
    "epiphany",
];

/// A tag that belongs to an application and always shows its icon.
pub struct Pin {
    /// Tag number, counting from 0.
    pub tag: usize,
    pub icon: Icon,
    /// Launched when you go to the tag while it is empty.
    pub cmd: Cmd,
    pub classes: &'static [&'static str],
    /// New windows of these classes always open on this tag, and the view
    /// follows them there.
    pub send: bool,
}

/// Windows open on the tag you are on, whatever they are: a browser opened on
/// tag 3 stays on tag 3, which then shows the browser icon. Set `send: true`
/// on a pin to force its windows onto its own tag instead.
pub const PINS: &[Pin] = &[
    Pin { tag: 0, icon: Icon::Terminal, cmd: TERMINAL, classes: TERMINALS, send: false },
    Pin { tag: 1, icon: Icon::Browser, cmd: BROWSER, classes: BROWSERS, send: false },
];

/// Icons shown on the unpinned tags for the windows that live there. A window
/// matching none of these shows its own icon, or a generic one.
pub const ICONS: &[(&[&str], Icon)] = &[
    (TERMINALS, Icon::Terminal),
    (BROWSERS, Icon::Browser),
    (
        &["code*", "codium*", "vscodium", "emacs", "gvim", "neovide", "jetbrains-*", "zed*", "sublime_text", "kate", "geany"],
        Icon::Code,
    ),
    (&["thunar", "nautilus", "org.gnome.nautilus", "pcmanfm*", "dolphin", "nemo", "caja"], Icon::Files),
    (&["telegram*", "discord", "slack", "signal*", "element*", "teams*", "zoom"], Icon::Chat),
    (&["mpv", "vlc", "spotify", "rhythmbox", "audacious"], Icon::Media),
    (&["thunderbird*", "evolution", "geary"], Icon::Mail),
    (&["gimp*", "feh", "sxiv", "nsxiv", "inkscape", "eog", "krita"], Icon::Image),
    (&["zathura", "evince", "okular", "libreoffice*", "soffice*"], Icon::Doc),
];

/// Windows that should float instead of being tiled. Dialogs, pop-ups and
/// fixed-size windows float by themselves.
pub const FLOATING: &[&str] = &[
    "pavucontrol",
    "nm-connection-editor",
    "blueman-manager",
    "arandr",
    "lxappearance",
    "gcr-prompter",
    "pinentry*",
];

// ---- Keys -------------------------------------------------------------------

// X modifier bits.
pub const SHIFT: u16 = 1 << 0;
pub const CAPSLOCK: u16 = 1 << 1;
pub const CTRL: u16 = 1 << 2;
#[allow(dead_code)]
pub const ALT: u16 = 1 << 3;
pub const NUMLOCK: u16 = 1 << 4; // Mod2 on virtually every keymap
pub const SUPER: u16 = 1 << 6; // the Win / Cmd key

/// The modifier every binding hangs off.
pub const MOD: u16 = SUPER;

// Keysyms. A printable ASCII key is its own keysym, so 'j' works as is.
pub const XK_RETURN: u32 = 0xff0d;
pub const XK_TAB: u32 = 0xff09;
pub const XK_ESCAPE: u32 = 0xff1b;
pub const XK_LEFT: u32 = 0xff51;
pub const XK_UP: u32 = 0xff52;
pub const XK_RIGHT: u32 = 0xff53;
pub const XK_DOWN: u32 = 0xff54;
pub const XK_PAGE_UP: u32 = 0xff55;
pub const XK_PAGE_DOWN: u32 = 0xff56;
pub const XK_PRINT: u32 = 0xff61;
pub const XK_F1: u32 = 0xffbe;
pub const XF86_BRIGHTNESS_UP: u32 = 0x1008_ff02;
pub const XF86_BRIGHTNESS_DOWN: u32 = 0x1008_ff03;
pub const XF86_VOLUME_DOWN: u32 = 0x1008_ff11;
pub const XF86_VOLUME_MUTE: u32 = 0x1008_ff12;
pub const XF86_VOLUME_UP: u32 = 0x1008_ff13;
pub const XF86_MIC_MUTE: u32 = 0x1008_ffb2;

pub struct Key {
    pub mods: u16,
    pub sym: u32,
    pub action: Action,
}

/// A keysym, from a character or from one of the constants above.
pub struct Sym(u32);

impl From<char> for Sym {
    fn from(c: char) -> Sym {
        Sym(c as u32)
    }
}

impl From<u32> for Sym {
    fn from(sym: u32) -> Sym {
        Sym(sym)
    }
}

fn key(mods: u16, sym: impl Into<Sym>, action: Action) -> Key {
    Key { mods, sym: sym.into().0, action }
}

/// Terminator's letters on the Super key: Shift+E / Shift+O split, Shift+W
/// closes, Shift+X zooms, Shift+T opens a "tab", Shift+Q quits.
pub fn keys() -> Vec<Key> {
    let mut k = vec![
        // Open things.
        key(MOD, XK_RETURN, Spawn(TERMINAL)),
        key(MOD | SHIFT, 'e', SpawnSplit(Right, TERMINAL)),
        key(MOD | SHIFT, 'o', SpawnSplit(Down, TERMINAL)),
        key(MOD, 'b', Spawn(BROWSER)),
        key(MOD, 'p', Spawn(LAUNCHER)),
        key(MOD, '`', Scratchpad),
        // Windows.
        key(MOD | SHIFT, 'w', Close),
        key(MOD, XK_TAB, FocusCycle(1)),
        key(MOD | SHIFT, XK_TAB, FocusCycle(-1)),
        key(MOD | SHIFT, 'x', Zoom),
        key(MOD, 'f', Fullscreen),
        key(MOD | SHIFT, ' ', Float),
        // Layout.
        key(MOD, ' ', NextLayout),
        key(MOD, 'r', Rotate),
        // Tags.
        key(MOD | SHIFT, 't', NewTag(TERMINAL)),
        key(MOD, XK_PAGE_UP, ViewCycle(-1)),
        key(MOD, XK_PAGE_DOWN, ViewCycle(1)),
        key(MOD, ',', ViewCycle(-1)),
        key(MOD, '.', ViewCycle(1)),
        // Session.
        key(MOD, '/', Help),
        key(MOD, XK_F1, Help),
        key(MOD | SHIFT, 'b', ToggleBars),
        key(MOD, XK_ESCAPE, Spawn(LOCK)),
        key(0, XK_PRINT, Spawn(SCREENSHOT)),
        key(SHIFT, XK_PRINT, Spawn(SCREENSHOT_AREA)),
        key(MOD | SHIFT, 'r', Restart),
        key(MOD | SHIFT, 'q', Quit),
        // Media keys. SpawnStatus also refreshes the bar straight away.
        key(0, XF86_VOLUME_UP, SpawnStatus(VOLUME_UP)),
        key(0, XF86_VOLUME_DOWN, SpawnStatus(VOLUME_DOWN)),
        key(0, XF86_VOLUME_MUTE, SpawnStatus(VOLUME_MUTE)),
        key(0, XF86_MIC_MUTE, Spawn(MIC_MUTE)),
        key(0, XF86_BRIGHTNESS_UP, Spawn(BRIGHTNESS_UP)),
        key(0, XF86_BRIGHTNESS_DOWN, Spawn(BRIGHTNESS_DOWN)),
    ];
    // Arrows, with H J K L as a second set: focus, Shift moves, Ctrl resizes.
    for (arrow, vi, dir) in [(XK_LEFT, 'h', Left), (XK_DOWN, 'j', Down), (XK_UP, 'k', Up), (XK_RIGHT, 'l', Right)] {
        for sym in [Sym(arrow), Sym::from(vi)] {
            k.push(key(MOD, Sym(sym.0), Focus(dir)));
            k.push(key(MOD | SHIFT, Sym(sym.0), Move(dir)));
            k.push(key(MOD | CTRL, Sym(sym.0), Resize(dir)));
        }
    }
    for tag in 0..NTAGS.min(10) {
        // The tenth tag is on the 0 key.
        let digit = char::from(b'0' + ((tag + 1) % 10) as u8);
        k.push(key(MOD, digit, View(tag)));
        k.push(key(MOD | SHIFT, digit, SendTo(tag)));
    }
    k
}

// ---- Hints ------------------------------------------------------------------

// These only describe the bindings above: keep them in step when you rebind.
// In `keys`, parts are joined by `+`; `mod` is drawn as MOD_LABEL and `arrows`
// as the four arrow keys.

pub struct Hint {
    pub keys: &'static str,
    pub label: &'static str,
}

const fn hint(keys: &'static str, label: &'static str) -> Hint {
    Hint { keys, label }
}

/// The bottom line, left to right, for as long as they fit.
pub const HINTS: &[Hint] = &[
    hint("mod+Enter", "terminal"),
    hint("mod+B", "browser"),
    hint("mod+Shift+W", "close"),
    hint("mod+arrows", "focus"),
    hint("mod+Shift+arrows", "move"),
    hint("mod+Shift+E/O", "split right/below"),
    hint("mod+1-0", "tag"),
    hint("mod+Ctrl+arrows", "resize"),
    hint("mod+P", "run"),
];

/// Always kept at the right end of the bottom line.
pub const HINTS_RIGHT: &[Hint] = &[hint("mod+/", "all keys"), hint("mod+Shift+Q", "quit")];

/// The Super+/ cheat sheet: sections of bindings.
pub const CHEATSHEET: &[(&str, &[Hint])] = &[
    (
        "Open",
        &[
            hint("mod+Enter", "terminal"),
            hint("mod+Shift+E", "terminal to the right"),
            hint("mod+Shift+O", "terminal below"),
            hint("mod+B", "browser"),
            hint("mod+P", "run a program"),
            hint("mod+`", "drop-down terminal"),
        ],
    ),
    (
        "Windows",
        &[
            hint("mod+arrows", "focus (also H J K L)"),
            hint("mod+Tab", "focus next (Shift: previous)"),
            hint("mod+Shift+arrows", "move window"),
            hint("mod+Ctrl+arrows", "resize"),
            hint("mod+Shift+W", "close window"),
            hint("mod+Shift+X", "zoom window"),
            hint("mod+F", "fullscreen"),
            hint("mod+Shift+Space", "float / tile"),
        ],
    ),
    (
        "Layout",
        &[hint("mod+Space", "splits / master-stack"), hint("mod+R", "rotate split")],
    ),
    (
        "Tags",
        &[
            hint("mod+1-0", "go to tag"),
            hint("mod+Shift+1-0", "send window to tag"),
            hint("mod+Shift+T", "new tag with a terminal"),
            hint("mod+,/.", "previous / next tag"),
        ],
    ),
    (
        "Mouse",
        &[
            hint("mod+drag", "move; drop on a window to swap"),
            hint("mod+right-drag", "resize a floating window"),
        ],
    ),
    (
        "Session",
        &[
            hint("mod+Esc", "lock the screen"),
            hint("Print", "screenshot (Shift: pick an area)"),
            hint("mod+Shift+B", "hide / show the bars"),
            hint("mod+Shift+R", "reload vwm after a rebuild"),
            hint("mod+Shift+Q", "quit vwm (press twice)"),
        ],
    ),
];
