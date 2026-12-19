//! Draws the top bar, the bottom hint line and the cheat sheet into a Canvas.
//! No X in here: the window manager hands in a model and gets pixels (and
//! click regions) back.

use std::rc::Rc;

use crate::config::{self, Hint, Item};
use crate::draw::{Argb, Canvas, Fonts};
use crate::icons::{self, Icon};
use crate::status::{self, Net, Status};
use crate::theme::{Style, Theme};

/// What stands for a window on its tag.
#[derive(Clone)]
pub enum Glyph {
    Icon(Icon),
    /// The application's own icon.
    App(Rc<Argb>),
}

pub struct TagCell {
    pub index: usize,
    /// Empty: the tag number is shown instead.
    pub glyphs: Vec<Glyph>,
    pub selected: bool,
    pub occupied: bool,
    pub urgent: bool,
}

pub struct Top<'a> {
    pub tags: &'a [TagCell],
    pub layout: Icon,
    pub title: &'a str,
    pub status: &'a Status,
    /// Active keyboard layout, e.g. "US". Empty when unknown.
    pub keyboard: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tag(usize),
    Layout,
    Status(Item),
}

pub struct Ui<'a> {
    pub fonts: &'a mut Fonts,
    pub theme: Theme,
    pub style: Style,
    /// 1.0 at 96 dpi.
    pub scale: f32,
}

/// The band of a bar in which cells sit.
#[derive(Clone, Copy)]
struct Band {
    top: f32,
    height: f32,
    cy: f32,
}

/// One status item: an icon, a text, or both.
struct Cell {
    icon: Option<(Icon, f32, u32)>,
    text: String,
    /// The widest text this item shows, so the bar does not jitter as numbers change.
    widest: &'static str,
}

/// Side of the square icons in the bars, in pixels.
pub fn icon_size(scale: f32) -> u32 {
    (config::FONT_SIZE * 1.25 * scale).round() as u32
}

/// The key that goes to a tag: 1 to 9, then 0 for the tenth.
fn tag_label(index: usize) -> String {
    ((index + 1) % 10).to_string()
}

impl Ui<'_> {
    fn px(&self, v: f32) -> f32 {
        v * self.scale
    }

    fn icon_size(&self) -> u32 {
        icon_size(self.scale)
    }

    /// Bars keep the screen-edge margin of the windows below them when cells float.
    fn margin(&self) -> f32 {
        if self.style.cell_bg {
            self.px(config::GAP as f32)
        } else {
            0.0
        }
    }

    fn band(&self, c: &Canvas) -> Band {
        let inset = self.px(self.style.inset).round();
        Band { top: inset, height: c.h as f32 - 2.0 * inset, cy: c.h as f32 / 2.0 }
    }

    fn background(&self, c: &mut Canvas, band: Band, x: f32, w: f32, color: u32) {
        c.round_rect(x, band.top, w, band.height, band.height * self.style.radius, color);
    }

    fn icon(&self, c: &mut Canvas, icon: Icon, level: f32, x: f32, cy: f32, size: u32, color: u32) {
        icons::draw(c, icon, level, x.round() as i32, (cy - size as f32 / 2.0).round() as i32, size, color);
    }

    // ---- key caps ---------------------------------------------------------

    fn cap_height(&self) -> f32 {
        (config::FONT_SIZE * 1.4 * self.scale).round()
    }

    /// What a key token is drawn as: icons, or the text itself.
    fn cap_content(token: &str) -> Result<&'static [Icon], &str> {
        match (token, config::MOD_LABEL) {
            ("mod", None) => Ok(&[Icon::Super]),
            ("mod", Some(label)) => Err(label),
            ("arrows", _) => Ok(&[Icon::ArrowLeft, Icon::ArrowDown, Icon::ArrowUp, Icon::ArrowRight]),
            _ => Err(token),
        }
    }

    fn cap_icon_size(&self) -> f32 {
        (self.cap_height() * 0.72).round()
    }

    fn cap_width(&mut self, token: &str) -> f32 {
        match Self::cap_content(token) {
            Ok([_]) => self.cap_height(),
            Ok(icons) => icons.len() as f32 * (self.cap_icon_size() * 0.8).round() + self.px(8.0),
            Err(text) => (self.fonts.width(text) + self.px(10.0)).max(self.cap_height()),
        }
    }

    fn caps_width(&mut self, keys: &str) -> f32 {
        let gap = self.px(3.0);
        keys.split('+').map(|t| self.cap_width(t) + gap).sum::<f32>() - gap
    }

    /// Draw `keys` ("mod+Shift+W") as a row of key caps. Returns the width used.
    fn caps(&mut self, c: &mut Canvas, x: f32, cy: f32, keys: &str, cap_bg: u32) -> f32 {
        let (h, gap) = (self.cap_height(), self.px(3.0));
        let mut cx = x;
        for token in keys.split('+') {
            let w = self.cap_width(token);
            c.round_rect(cx, cy - h / 2.0, w, h, self.px(4.0), cap_bg);
            match Self::cap_content(token) {
                Ok([icon]) => {
                    let size = self.cap_icon_size();
                    self.icon(c, *icon, 1.0, cx + (w - size) / 2.0, cy, size as u32, self.theme.accent);
                }
                Ok(icons) => {
                    // Several small icons side by side: the four arrow keys.
                    let size = (self.cap_icon_size() * 0.8).round();
                    let mut ix = cx + (w - icons.len() as f32 * size) / 2.0;
                    for icon in icons {
                        self.icon(c, *icon, 1.0, ix, cy, size as u32, self.theme.fg);
                        ix += size;
                    }
                }
                Err(text) => {
                    // The modifier stands out in the accent colour, as its icon does.
                    let color = if token == "mod" { self.theme.accent } else { self.theme.fg };
                    let tw = self.fonts.width(text);
                    self.fonts.draw(c, cx + (w - tw) / 2.0, cy, text, color);
                }
            }
            cx += w + gap;
        }
        cx - gap - x
    }

    // ---- top bar ----------------------------------------------------------

    fn tag_width(&mut self, tag: &TagCell) -> f32 {
        // Its icons, then always its number, so you can tell which key goes there.
        let icons = tag.glyphs.len() as f32 * (self.icon_size() as f32 + self.px(5.0));
        icons + self.fonts.width(&tag_label(tag.index)) + 2.0 * self.px(self.style.pad)
    }

    fn tag(&mut self, c: &mut Canvas, band: Band, x: f32, tag: &TagCell) -> f32 {
        let (t, st) = (self.theme, self.style);
        let w = self.tag_width(tag);
        let active = if tag.urgent && !tag.selected { Some(t.bad) } else if tag.selected { Some(t.accent) } else { None };
        let fg = match active {
            Some(_) if st.fill_active => t.on_accent,
            Some(color) => color,
            None if tag.occupied => t.fg,
            None => t.dim,
        };
        match active {
            Some(color) if st.fill_active => self.background(c, band, x, w, color),
            Some(color) => {
                let thick = self.px(2.0).round().max(1.0);
                c.fill_rect(x.round() as i32, (c.h as f32 - thick) as i32, w.round() as i32, thick as i32, color);
            }
            None if st.cell_bg => self.background(c, band, x, w, t.surface),
            None => {}
        }
        let size = self.icon_size();
        let mut cx = x + self.px(st.pad);
        for glyph in &tag.glyphs {
            match glyph {
                Glyph::Icon(icon) => self.icon(c, *icon, 1.0, cx, band.cy, size, fg),
                Glyph::App(img) => c.image(cx.round() as i32, (band.cy - img.size as f32 / 2.0).round() as i32, img),
            }
            cx += size as f32 + self.px(5.0);
        }
        self.fonts.draw(c, cx, band.cy, &tag_label(tag.index), fg);
        w
    }

    fn cell_width(&mut self, cell: &Cell) -> f32 {
        let text = self.fonts.width(&cell.text).max(self.fonts.width(cell.widest));
        let icon = if cell.icon.is_some() { self.icon_size() as f32 } else { 0.0 };
        let between = if cell.icon.is_some() && text > 0.0 { self.px(6.0) } else { 0.0 };
        icon + between + text + 2.0 * self.px(self.style.pad)
    }

    fn cell(&mut self, c: &mut Canvas, band: Band, x: f32, cell: &Cell) {
        let w = self.cell_width(cell);
        if self.style.cell_bg {
            self.background(c, band, x, w, self.theme.surface);
        }
        if let Some((icon, level, color)) = cell.icon {
            self.icon(c, icon, level, x + self.px(self.style.pad), band.cy, self.icon_size(), color);
        }
        // Right-aligned, so "5%" and "100%" end at the same place.
        let tw = self.fonts.width(&cell.text);
        self.fonts.draw(c, x + w - self.px(self.style.pad) - tw, band.cy, &cell.text, self.theme.fg);
    }

    fn status_cell(&self, item: Item, m: &Top) -> Option<Cell> {
        let t = self.theme;
        let s = m.status;
        let cell = |icon: Icon, level: f32, color: u32, text: String, widest: &'static str| {
            Some(Cell { icon: Some((icon, level, color)), text, widest })
        };
        match item {
            Item::Keyboard if m.keyboard.is_empty() => None,
            Item::Keyboard => cell(Icon::Keyboard, 1.0, t.accent, m.keyboard.to_owned(), ""),
            Item::Volume => {
                let v = s.volume?;
                let (icon, color) = if v.muted || v.percent == 0 { (Icon::Muted, t.dim) } else { (Icon::Volume, t.accent) };
                cell(icon, v.percent as f32 / 100.0, color, format!("{}%", v.percent), "99%")
            }
            Item::Cpu => {
                let p = s.cpu?;
                let color = if p >= 90 { t.bad } else if p >= 70 { t.warn } else { t.accent };
                cell(Icon::Cpu, 1.0, color, format!("{p}%"), "99%")
            }
            Item::Memory => {
                let (used, total) = s.mem?;
                let color = if used as f64 >= total as f64 * 0.9 { t.bad } else { t.accent };
                cell(Icon::Memory, 1.0, color, status::pair(used, total), "")
            }
            Item::Disk => {
                let (used, total) = s.disk?;
                let color = if used as f64 >= total as f64 * 0.9 { t.bad } else { t.accent };
                cell(Icon::Disk, 1.0, color, status::pair(used, total), "")
            }
            Item::Network => match s.net {
                Net::Wifi(q) => cell(Icon::Wifi, q, t.accent, String::new(), ""),
                Net::Wired => cell(Icon::Wired, 1.0, t.accent, String::new(), ""),
                Net::Offline => cell(Icon::Offline, 0.0, t.bad, String::new(), ""),
            },
            Item::Battery => {
                let b = s.battery?;
                let (icon, color) = match b {
                    b if b.plugged => (Icon::Charging, t.good),
                    b if b.percent <= 15 => (Icon::Battery, t.bad),
                    b if b.percent <= 30 => (Icon::Battery, t.warn),
                    _ => (Icon::Battery, t.accent),
                };
                cell(icon, b.percent as f32 / 100.0, color, format!("{}%", b.percent), "99%")
            }
            Item::Date if s.date.is_empty() => None,
            Item::Date => cell(Icon::Calendar, 1.0, t.accent, s.date.clone(), ""),
            Item::Clock if s.time.is_empty() => None,
            Item::Clock => cell(Icon::Clock, 1.0, t.accent, s.time.clone(), ""),
        }
    }

    /// Paint the top bar. Returns the clickable regions as (from x, to x, what).
    pub fn top(&mut self, c: &mut Canvas, m: &Top) -> Vec<(i32, i32, Hit)> {
        let (t, st) = (self.theme, self.style);
        c.px.fill(t.bg);
        let band = self.band(c);
        let gap = self.px(st.gap);
        let mut hits = Vec::new();

        let mut x = self.margin();
        for tag in m.tags {
            let w = self.tag(c, band, x, tag);
            hits.push((x as i32, (x + w) as i32, Hit::Tag(tag.index)));
            x += w + gap;
        }

        // Layout indicator.
        let size = self.icon_size();
        let lx = x + self.px(6.0);
        self.icon(c, m.layout, 1.0, lx, band.cy, size, t.dim);
        hits.push((x as i32, (lx + size as f32 + self.px(6.0)) as i32, Hit::Layout));
        x = lx + size as f32 + self.px(12.0);

        // Status, from the right edge inwards: whatever does not fit is dropped.
        let mut right = c.w as f32 - self.margin();
        for item in config::STATUS.iter().rev() {
            let Some(cell) = self.status_cell(*item, m) else { continue };
            let w = self.cell_width(&cell);
            if right - w < x {
                break;
            }
            self.cell(c, band, right - w, &cell);
            hits.push(((right - w) as i32, right as i32, Hit::Status(*item)));
            right -= w + gap;
        }

        // The focused window's title gets what is left in between.
        let room = right - x - self.px(12.0);
        if room > self.px(60.0) && !m.title.is_empty() {
            let title = self.fonts.fit(m.title, room);
            self.fonts.draw(c, x, band.cy, &title, t.fg);
        }
        hits
    }

    // ---- bottom bar -------------------------------------------------------

    fn cap_color(&self) -> u32 {
        if self.style.cell_bg {
            self.theme.overlay
        } else {
            self.theme.surface
        }
    }

    fn hint_width(&mut self, h: &Hint) -> f32 {
        self.caps_width(h.keys) + self.px(7.0) + self.fonts.width(h.label) + 2.0 * self.px(self.style.pad * 0.7)
    }

    fn hint(&mut self, c: &mut Canvas, band: Band, x: f32, h: &Hint) {
        let w = self.hint_width(h);
        if self.style.cell_bg {
            self.background(c, band, x, w, self.theme.surface);
        }
        let start = x + self.px(self.style.pad * 0.7);
        let used = self.caps(c, start, band.cy, h.keys, self.cap_color());
        self.fonts.draw(c, start + used + self.px(7.0), band.cy, h.label, self.theme.dim);
    }

    /// Paint the hint line. A `message` replaces the hints on the left.
    pub fn bottom(&mut self, c: &mut Canvas, message: Option<&str>) {
        let t = self.theme;
        c.px.fill(t.bg);
        let band = self.band(c);
        let gap = self.px(self.style.gap).max(self.px(4.0));

        let mut right = c.w as f32 - self.margin();
        for h in config::HINTS_RIGHT.iter().rev() {
            let w = self.hint_width(h);
            self.hint(c, band, right - w, h);
            right -= w + gap;
        }

        let mut x = self.margin();
        if let Some(text) = message {
            let pad = self.px(self.style.pad);
            let text = self.fonts.fit(text, right - x - 2.0 * pad);
            let w = self.fonts.width(&text) + 2.0 * pad;
            self.background(c, band, x, w, t.warn);
            self.fonts.draw(c, x + pad, band.cy, &text, t.on_accent);
            return;
        }
        for h in config::HINTS {
            let w = self.hint_width(h);
            if x + w > right {
                break;
            }
            self.hint(c, band, x, h);
            x += w + gap;
        }
    }

    /// A small framed box of text lines, shown while hovering a status item.
    pub fn tooltip(&mut self, lines: &[String]) -> Canvas {
        let t = self.theme;
        let (pad, row) = (self.px(8.0), (config::FONT_SIZE * 1.6 * self.scale).round());
        let width = lines.iter().map(|l| self.fonts.width(l)).fold(0.0, f32::max);
        let frame = self.px(1.0).round().max(1.0) as i32;
        let mut c = Canvas::new((width + 2.0 * pad).ceil() as u32, (lines.len() as f32 * row + pad).ceil() as u32, t.accent);
        c.fill_rect(frame, frame, c.w as i32 - 2 * frame, c.h as i32 - 2 * frame, t.surface);
        for (i, line) in lines.iter().enumerate() {
            let color = if i == 0 { t.fg } else { t.dim };
            self.fonts.draw(&mut c, pad, pad / 2.0 + (i as f32 + 0.5) * row, line, color);
        }
        c
    }

    // ---- cheat sheet ------------------------------------------------------

    /// The Super+/ panel, sized to its content.
    pub fn sheet(&mut self) -> Canvas {
        let t = self.theme;
        let sections = config::CHEATSHEET;
        let (pad, row, head) = (self.px(26.0), self.px(28.0), self.px(34.0));
        let col_gap = self.px(44.0);

        // Split the sections into two columns of roughly equal height.
        let rows = |s: &(&str, &[Hint])| s.1.len() + 1;
        let total: usize = sections.iter().map(rows).sum();
        let mut split = sections.len();
        let mut seen = 0;
        for (i, s) in sections.iter().enumerate() {
            if seen * 2 >= total {
                split = i;
                break;
            }
            seen += rows(s);
        }
        let columns = [&sections[..split], &sections[split..]];

        let mut keys_w = 0f32;
        let mut label_w = 0f32;
        for (_, hints) in sections {
            for h in *hints {
                keys_w = keys_w.max(self.caps_width(h.keys));
                label_w = label_w.max(self.fonts.width(h.label));
            }
        }
        let col_w = keys_w + self.px(16.0) + label_w;
        let col_h = |col: &[(&str, &[Hint])]| col.iter().map(|s| head + s.1.len() as f32 * row).sum::<f32>();
        let body_h = col_h(columns[0]).max(col_h(columns[1]));
        let title_h = self.px(40.0);
        let footer_h = self.px(34.0);
        let w = 2.0 * pad + 2.0 * col_w + col_gap;
        let h = 2.0 * pad + title_h + body_h + footer_h;

        let frame = self.px(2.0).round().max(1.0) as i32;
        let mut c = Canvas::new(w.ceil() as u32, h.ceil() as u32, t.accent);
        c.fill_rect(frame, frame, c.w as i32 - 2 * frame, c.h as i32 - 2 * frame, t.bg);

        // Title, with how to close it on the right.
        let ty = pad + title_h / 2.0 - self.px(6.0);
        self.fonts.draw(&mut c, pad, ty, "vwm keys", t.accent);
        let close = "close";
        let cw = self.fonts.width(close);
        let kw = self.caps_width("mod+/");
        self.fonts.draw(&mut c, w - pad - cw, ty, close, t.dim);
        self.caps(&mut c, w - pad - cw - self.px(7.0) - kw, ty, "mod+/", t.surface);

        for (i, col) in columns.iter().enumerate() {
            let x = pad + i as f32 * (col_w + col_gap);
            let mut y = pad + title_h;
            for (name, hints) in *col {
                self.fonts.draw(&mut c, x, y + head * 0.55, name, t.accent);
                c.fill_rect(x as i32, (y + head - self.px(4.0)) as i32, col_w as i32, 1, t.surface);
                y += head;
                for h in *hints {
                    let cy = y + row / 2.0;
                    self.caps(&mut c, x, cy, h.keys, t.surface);
                    self.fonts.draw(&mut c, x + keys_w + self.px(16.0), cy, h.label, t.fg);
                    y += row;
                }
            }
        }

        let footer = "Change anything in src/config.rs, then: make install";
        let fy = h - pad - footer_h / 2.0 + self.px(10.0);
        self.fonts.draw(&mut c, pad, fy, footer, t.dim);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{Battery, Volume};
    use crate::theme;
    use std::io::Write;

    fn sample_status() -> Status {
        Status {
            date: "Sat 19 Dec".into(),
            time: "22:17".into(),
            battery: Some(Battery { percent: 85, plugged: false }),
            net: Net::Wifi(0.6),
            disk: Some((120 << 30, 512 << 30)),
            mem: Some((3329 << 20, 15872 << 20)),
            cpu: Some(12),
            volume: Some(Volume { percent: 45, muted: false }),
        }
    }

    fn sample_tags() -> Vec<TagCell> {
        vec![
            TagCell { index: 0, glyphs: vec![Glyph::Icon(Icon::Terminal)], selected: true, occupied: true, urgent: false },
            TagCell { index: 1, glyphs: vec![Glyph::Icon(Icon::Browser)], selected: false, occupied: true, urgent: false },
            TagCell { index: 2, glyphs: vec![Glyph::Icon(Icon::Code), Glyph::Icon(Icon::Files)], selected: false, occupied: true, urgent: false },
            TagCell { index: 3, glyphs: vec![Glyph::Icon(Icon::Chat)], selected: false, occupied: true, urgent: true },
            TagCell { index: 4, glyphs: vec![], selected: false, occupied: false, urgent: false },
        ]
    }

    fn fonts(scale: f32) -> Fonts {
        let pattern = std::env::var("VWM_PREVIEW_FONT").unwrap_or_else(|_| config::FONT.to_owned());
        Fonts::load(&pattern, config::FONT_SIZE * scale)
    }

    #[test]
    fn top_bar_reports_tag_hits_in_order() {
        let mut fonts = fonts(1.0);
        let mut ui = Ui { fonts: &mut fonts, theme: theme::TOKYO_NIGHT, style: theme::PILLS, scale: 1.0 };
        let mut c = Canvas::new(1600, 30, 0);
        let status = sample_status();
        let tags = sample_tags();
        let hits = ui.top(&mut c, &Top { tags: &tags, layout: Icon::Splits, title: "hello", status: &status, keyboard: "US" });
        let tag_hits: Vec<usize> = hits.iter().filter_map(|h| if let Hit::Tag(i) = h.2 { Some(i) } else { None }).collect();
        assert_eq!(tag_hits, vec![0, 1, 2, 3, 4]);
        assert_eq!(hits.last().map(|h| h.2), Some(Hit::Layout));
        // Regions are left to right and do not overlap.
        assert!(hits.windows(2).all(|w| w[0].1 <= w[1].0 && w[0].0 < w[0].1));
        // The bar was painted: its background is the theme's, not the canvas default.
        assert_eq!(c.px[0], theme::TOKYO_NIGHT.bg);
    }

    #[test]
    fn narrow_bar_drops_status_rather_than_overlapping_tags() {
        let mut fonts = fonts(1.0);
        let mut ui = Ui { fonts: &mut fonts, theme: theme::TOKYO_NIGHT, style: theme::PILLS, scale: 1.0 };
        let mut c = Canvas::new(260, 30, 0);
        let status = sample_status();
        let tags = sample_tags();
        let hits = ui.top(&mut c, &Top { tags: &tags, layout: Icon::Splits, title: "a very long window title", status: &status, keyboard: "US" });
        assert!(hits.iter().all(|h| h.1 <= 260));
    }

    /// Writes every theme and style to $VWM_PREVIEW_DIR as PPM images:
    ///   VWM_PREVIEW_DIR=/tmp/out cargo test preview -- --ignored
    #[test]
    #[ignore]
    fn preview() {
        let Ok(dir) = std::env::var("VWM_PREVIEW_DIR") else { return };
        let scale: f32 = std::env::var("VWM_PREVIEW_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let width: u32 = std::env::var("VWM_PREVIEW_WIDTH").ok().and_then(|s| s.parse().ok()).unwrap_or(1600);
        let save = |name: &str, c: &Canvas| {
            let mut f = std::fs::File::create(format!("{dir}/{name}.ppm")).unwrap();
            write!(f, "P6\n{} {}\n255\n", c.w, c.h).unwrap();
            let bytes: Vec<u8> = c.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
            f.write_all(&bytes).unwrap();
        };
        let themes = [("tokyo-night", theme::TOKYO_NIGHT), ("gruvbox", theme::GRUVBOX), ("catppuccin", theme::CATPPUCCIN), ("nord", theme::NORD)];
        let styles = [("pills", theme::PILLS), ("flat", theme::FLAT), ("minimal", theme::MINIMAL)];
        let mut fonts = fonts(scale);
        let status = sample_status();
        let tags = sample_tags();
        let h = (config::BAR_HEIGHT as f32 * scale).round() as u32;
        for (tn, t) in themes {
            for (sn, st) in styles {
                let mut ui = Ui { fonts: &mut fonts, theme: t, style: st, scale };
                let mut c = Canvas::new(width, h, 0);
                let model = Top { tags: &tags, layout: Icon::Splits, title: "user@host: ~/code/vwm", status: &status, keyboard: "US" };
                ui.top(&mut c, &model);
                save(&format!("top-{tn}-{sn}"), &c);
                let mut c = Canvas::new(width, h, 0);
                ui.bottom(&mut c, None);
                save(&format!("bottom-{tn}-{sn}"), &c);
            }
            let mut ui = Ui { fonts: &mut fonts, theme: t, style: theme::PILLS, scale };
            save(&format!("sheet-{tn}"), &ui.sheet());
            let mut c = Canvas::new(width, h, 0);
            ui.bottom(&mut c, Some("Press [M]+Shift+Q again to quit vwm and close every window"));
            save(&format!("quit-{tn}"), &c);
        }
    }
}
