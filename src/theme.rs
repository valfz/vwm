//! Colour themes and bar styles. One of each is selected at compile time by a
//! Cargo feature (see Cargo.toml); `config.rs` can also name one directly.

// All of them are always compiled; the ones not selected are simply unused.
#![allow(dead_code)]

/// Colours are 0xRRGGBB.
#[derive(Clone, Copy)]
pub struct Theme {
    /// Bar background, and the root window colour when no wallpaper is set.
    pub bg: u32,
    /// Background of a pill / cell.
    pub surface: u32,
    /// Key caps in the hint bar, anything that sits on top of `surface`.
    pub overlay: u32,
    /// Primary text.
    pub fg: u32,
    /// Secondary text, idle icons.
    pub dim: u32,
    /// Active tag, focused window border, status icons.
    pub accent: u32,
    /// Text drawn on top of `accent`, `warn` or `bad`.
    pub on_accent: u32,
    pub good: u32,
    pub warn: u32,
    pub bad: u32,
    /// Border of unfocused windows.
    pub border: u32,
}

pub const TOKYO_NIGHT: Theme = Theme {
    bg: 0x1a1b26,
    surface: 0x292e42,
    overlay: 0x414868,
    fg: 0xc0caf5,
    dim: 0x7982a9,
    accent: 0x7aa2f7,
    on_accent: 0x1a1b26,
    good: 0x9ece6a,
    warn: 0xe0af68,
    bad: 0xf7768e,
    border: 0x292e42,
};

pub const GRUVBOX: Theme = Theme {
    bg: 0x282828,
    surface: 0x3c3836,
    overlay: 0x504945,
    fg: 0xebdbb2,
    dim: 0xa89984,
    accent: 0xfabd2f,
    on_accent: 0x282828,
    good: 0xb8bb26,
    warn: 0xfe8019,
    bad: 0xfb4934,
    border: 0x3c3836,
};

pub const CATPPUCCIN: Theme = Theme {
    bg: 0x1e1e2e,
    surface: 0x313244,
    overlay: 0x45475a,
    fg: 0xcdd6f4,
    dim: 0x9399b2,
    accent: 0xcba6f7,
    on_accent: 0x1e1e2e,
    good: 0xa6e3a1,
    warn: 0xf9e2af,
    bad: 0xf38ba8,
    border: 0x313244,
};

pub const NORD: Theme = Theme {
    bg: 0x2e3440,
    surface: 0x3b4252,
    overlay: 0x4c566a,
    fg: 0xe5e9f0,
    dim: 0x9aa5b9,
    accent: 0x88c0d0,
    on_accent: 0x2e3440,
    good: 0xa3be8c,
    warn: 0xebcb8b,
    bad: 0xbf616a,
    border: 0x3b4252,
};

/// How bar cells (tags, status items, hints) are drawn. Lengths are pixels at
/// 96 dpi and are scaled with the screen.
#[derive(Clone, Copy)]
pub struct Style {
    /// Idle cells get a `surface` background.
    pub cell_bg: bool,
    /// The active tag is a filled block (otherwise: accent colour + underline).
    pub fill_active: bool,
    /// Corner radius as a fraction of the cell height: 0.5 is a full capsule.
    pub radius: f32,
    /// Space between a cell and the top/bottom edge of the bar.
    pub inset: f32,
    /// Space between neighbouring cells.
    pub gap: f32,
    /// Padding between a cell's edge and its content.
    pub pad: f32,
}

/// Rounded capsules with gaps.
pub const PILLS: Style = Style { cell_bg: true, fill_active: true, radius: 0.5, inset: 4.0, gap: 5.0, pad: 10.0 };

/// Classic dwm: square, edge-to-edge cells, the active tag a solid block.
pub const FLAT: Style = Style { cell_bg: false, fill_active: true, radius: 0.0, inset: 0.0, gap: 0.0, pad: 10.0 };

/// No backgrounds: the active tag is underlined.
pub const MINIMAL: Style = Style { cell_bg: false, fill_active: false, radius: 0.0, inset: 0.0, gap: 0.0, pad: 9.0 };

// ---- compile-time selection ------------------------------------------------

#[cfg(any(
    all(feature = "tokyo-night", any(feature = "gruvbox", feature = "catppuccin", feature = "nord")),
    all(feature = "gruvbox", any(feature = "catppuccin", feature = "nord")),
    all(feature = "catppuccin", feature = "nord"),
))]
compile_error!("enable only one theme feature: tokyo-night, gruvbox, catppuccin or nord");

#[cfg(any(
    all(feature = "pills", any(feature = "flat", feature = "minimal")),
    all(feature = "flat", feature = "minimal"),
))]
compile_error!("enable only one bar style feature: pills, flat or minimal");

#[cfg(feature = "gruvbox")]
pub const SELECTED: Theme = GRUVBOX;
#[cfg(feature = "catppuccin")]
pub const SELECTED: Theme = CATPPUCCIN;
#[cfg(feature = "nord")]
pub const SELECTED: Theme = NORD;
#[cfg(not(any(feature = "gruvbox", feature = "catppuccin", feature = "nord")))]
pub const SELECTED: Theme = TOKYO_NIGHT;

#[cfg(feature = "pills")]
pub const SELECTED_STYLE: Style = PILLS;
#[cfg(feature = "minimal")]
pub const SELECTED_STYLE: Style = MINIMAL;
#[cfg(not(any(feature = "pills", feature = "minimal")))]
pub const SELECTED_STYLE: Style = FLAT;
