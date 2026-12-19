//! Software rendering for the bars: a pixel buffer, anti-aliased rounded
//! rectangles, text through ab_glyph, and scaled application icons.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use ab_glyph::{point, Font, FontVec, GlyphId, PxScale, ScaleFont};

/// 0xRRGGBB pixels, row by row.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

fn mix(dst: u32, src: u32, a: f32) -> u32 {
    let a = (a.clamp(0.0, 1.0) * 256.0) as u32;
    let ch = |shift: u32| {
        let (d, s) = ((dst >> shift) & 0xff, (src >> shift) & 0xff);
        ((d * (256 - a) + s * a) >> 8) << shift
    };
    ch(16) | ch(8) | ch(0)
}

impl Canvas {
    pub fn new(w: u32, h: u32, color: u32) -> Self {
        let (w, h) = (w.max(1) as usize, h.max(1) as usize);
        Canvas { w, h, px: vec![color; w * h] }
    }

    /// Paint one pixel with `color` at opacity `a`. Out-of-bounds is ignored.
    pub fn blend(&mut self, x: i32, y: i32, color: u32, a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let p = &mut self.px[y as usize * self.w + x as usize];
        *p = mix(*p, color, a);
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let (x0, y0) = (x.max(0) as usize, y.max(0) as usize);
        let (x1, y1) = (((x + w).max(0) as usize).min(self.w), ((y + h).max(0) as usize).min(self.h));
        for row in y0..y1 {
            if x0 < x1 {
                self.px[row * self.w + x0..row * self.w + x1].fill(color);
            }
        }
    }

    /// Anti-aliased filled rectangle with corner radius `r`.
    pub fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        for py in y.floor() as i32..(y + h).ceil() as i32 {
            for px in x.floor() as i32..(x + w).ceil() as i32 {
                let qx = (px as f32 + 0.5 - cx).abs() - (hw - r);
                let qy = (py as f32 + 0.5 - cy).abs() - (hh - r);
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
                self.blend(px, py, color, 0.5 - d);
            }
        }
    }

    /// Composite a square ARGB image with its top-left corner at (x, y).
    pub fn image(&mut self, x: i32, y: i32, img: &Argb) {
        for (i, p) in img.px.iter().enumerate() {
            let (ix, iy) = ((i as u32 % img.size) as i32, (i as u32 / img.size) as i32);
            self.blend(x + ix, y + iy, *p & 0xffffff, (*p >> 24) as f32 / 255.0);
        }
    }
}

/// A square application icon, 0xAARRGGBB with straight alpha.
pub struct Argb {
    pub size: u32,
    pub px: Vec<u32>,
}

impl Argb {
    /// Build a `size`x`size` icon from a `_NET_WM_ICON` property: a sequence of
    /// (width, height, width*height ARGB pixels). Picks the smallest image that
    /// is at least `size` wide (or the largest there is) and box-filters it down.
    pub fn from_net_wm_icon(data: &[u32], size: u32) -> Option<Argb> {
        let mut best: Option<(usize, usize, &[u32])> = None;
        let mut rest = data;
        while rest.len() > 2 {
            let (w, h) = (rest[0] as usize, rest[1] as usize);
            let n = w.checked_mul(h)?;
            if w == 0 || h == 0 || rest.len() < 2 + n {
                break;
            }
            let better = match best {
                None => true,
                Some((bw, ..)) => {
                    let want = size as usize;
                    if bw >= want {
                        w >= want && w < bw
                    } else {
                        w > bw
                    }
                }
            };
            if better {
                best = Some((w, h, &rest[2..2 + n]));
            }
            rest = &rest[2 + n..];
        }
        let (sw, sh, src) = best?;
        let n = size as usize;
        let mut px = Vec::with_capacity(n * n);
        for dy in 0..n {
            let (y0, y1) = (dy * sh / n, ((dy + 1) * sh / n).max(dy * sh / n + 1).min(sh));
            for dx in 0..n {
                let (x0, x1) = (dx * sw / n, ((dx + 1) * sw / n).max(dx * sw / n + 1).min(sw));
                // Average in premultiplied space so transparent pixels do not bleed colour.
                let (mut a, mut r, mut g, mut b, mut count) = (0u64, 0u64, 0u64, 0u64, 0u64);
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = src[sy * sw + sx] as u64;
                        let pa = p >> 24;
                        a += pa;
                        r += ((p >> 16) & 0xff) * pa;
                        g += ((p >> 8) & 0xff) * pa;
                        b += (p & 0xff) * pa;
                        count += 1;
                    }
                }
                px.push(if a == 0 || count == 0 {
                    0
                } else {
                    (((a / count) << 24) | ((r / a) << 16) | ((g / a) << 8) | (b / a)) as u32
                });
            }
        }
        Some(Argb { size, px })
    }
}

struct Face {
    font: FontVec,
    scale: PxScale,
}

/// The bar font plus lazily loaded fallbacks for glyphs it lacks.
pub struct Fonts {
    faces: Vec<Face>,
    /// Fallback files not opened yet, in reverse order of preference.
    pending: Vec<(PathBuf, u32)>,
    cache: HashMap<char, (usize, GlyphId)>,
    px: f32,
    cap: f32,
}

const MAX_FALLBACKS: usize = 16;
const FONT_EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];

impl Fonts {
    /// `pattern` is a fontconfig pattern ("monospace", "JetBrains Mono:bold")
    /// or an absolute path to a font file. `px` is the em size in pixels.
    pub fn load(pattern: &str, px: f32) -> Fonts {
        let mut files = Vec::new();
        if pattern.starts_with('/') {
            files.push((PathBuf::from(pattern), 0));
            files.extend(fc_match("monospace"));
        } else {
            files.extend(fc_match(pattern));
        }
        if files.is_empty() {
            files = scan_font_dirs();
        }
        let mut fonts = Fonts { faces: Vec::new(), pending: Vec::new(), cache: HashMap::new(), px, cap: px * 0.7 };
        let mut files = files.into_iter();
        for (path, index) in files.by_ref() {
            if fonts.open(&path, index) {
                break;
            }
        }
        fonts.pending = files.take(MAX_FALLBACKS).collect();
        fonts.pending.reverse();
        match fonts.faces.first() {
            Some(face) => {
                let h = face.font.glyph_id('H').with_scale_and_position(face.scale, point(0.0, 0.0));
                if let Some(outline) = face.font.outline_glyph(h) {
                    fonts.cap = outline.px_bounds().height();
                }
            }
            None => eprintln!("vwm: no usable font for '{pattern}': the bars will have no text"),
        }
        fonts
    }

    fn open(&mut self, path: &Path, index: u32) -> bool {
        let Ok(data) = std::fs::read(path) else { return false };
        let Ok(font) = FontVec::try_from_vec_and_index(data, index) else { return false };
        // ab_glyph scales by line height; convert so `px` means the em size.
        let em = font.units_per_em().filter(|u| *u > 0.0).unwrap_or(1000.0);
        let scale = PxScale::from(self.px * font.height_unscaled() / em);
        self.faces.push(Face { font, scale });
        true
    }

    /// Which face has a glyph for `c`, opening fallbacks until one does.
    fn lookup(&mut self, c: char) -> (usize, GlyphId) {
        if let Some(hit) = self.cache.get(&c) {
            return *hit;
        }
        let mut tried = 0;
        let hit = loop {
            let found = self.faces[tried..].iter().position(|f| f.font.glyph_id(c).0 != 0);
            if let Some(i) = found {
                break (tried + i, self.faces[tried + i].font.glyph_id(c));
            }
            tried = self.faces.len();
            match self.pending.pop() {
                Some((path, index)) => {
                    self.open(&path, index);
                }
                None => break (0, GlyphId(0)),
            }
        };
        self.cache.insert(c, hit);
        hit
    }

    /// Glyphs with their x offsets, and the total advance.
    fn layout(&mut self, s: &str) -> (Vec<(usize, GlyphId, f32)>, f32) {
        let mut out = Vec::new();
        if self.faces.is_empty() {
            return (out, 0.0);
        }
        let mut x = 0.0;
        let mut prev: Option<(usize, GlyphId)> = None;
        for c in s.chars() {
            let (fi, id) = self.lookup(if c.is_control() { ' ' } else { c });
            let face = &self.faces[fi];
            let scaled = face.font.as_scaled(face.scale);
            if let Some((pf, pid)) = prev {
                if pf == fi {
                    x += scaled.kern(pid, id);
                }
            }
            out.push((fi, id, x));
            x += scaled.h_advance(id);
            prev = Some((fi, id));
        }
        (out, x)
    }

    pub fn width(&mut self, s: &str) -> f32 {
        self.layout(s).1
    }

    /// Draw `s` starting at `x`, vertically centred on `cy` by cap height.
    /// Returns the advance.
    pub fn draw(&mut self, c: &mut Canvas, x: f32, cy: f32, s: &str, color: u32) -> f32 {
        let (glyphs, width) = self.layout(s);
        let baseline = (cy + self.cap / 2.0).round();
        for (fi, id, gx) in glyphs {
            let face = &self.faces[fi];
            let glyph = id.with_scale_and_position(face.scale, point(x + gx, baseline));
            if let Some(outline) = face.font.outline_glyph(glyph) {
                let b = outline.px_bounds();
                let (ox, oy) = (b.min.x as i32, b.min.y as i32);
                // Light text on a dark bar looks thin with linear coverage; lift it a little.
                outline.draw(|px, py, cov| c.blend(ox + px as i32, oy + py as i32, color, cov.powf(0.8)));
            }
        }
        width
    }

    /// `s`, shortened with an ellipsis until it is at most `max` pixels wide.
    pub fn fit<'a>(&mut self, s: &'a str, max: f32) -> Cow<'a, str> {
        if self.width(s) <= max {
            return Cow::Borrowed(s);
        }
        let mut chars: Vec<char> = s.chars().collect();
        while !chars.is_empty() {
            chars.pop();
            let cut: String = chars.iter().collect::<String>().trim_end().to_owned() + "…";
            if self.width(&cut) <= max {
                return Cow::Owned(cut);
            }
        }
        Cow::Borrowed("")
    }
}

/// Ask fontconfig for the best match and its fallbacks, best first.
fn fc_match(pattern: &str) -> Vec<(PathBuf, u32)> {
    let Ok(out) = Command::new("fc-match").args(["-s", "-f", "%{file}\t%{index}\n", pattern]).output() else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, u32)> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut parts = line.split('\t');
        let path = PathBuf::from(parts.next().unwrap_or_default());
        let index = parts.next().and_then(|i| i.parse().ok()).unwrap_or(0);
        if is_font_file(&path) && !files.contains(&(path.clone(), index)) {
            files.push((path, index));
        }
    }
    files
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| FONT_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Without fontconfig: walk the usual font directories, well-known monospace
/// families first.
fn scan_font_dirs() -> Vec<(PathBuf, u32)> {
    const PREFERRED: [&str; 8] = [
        "DejaVuSansMono.",
        "JetBrainsMono-Regular",
        "Hack-Regular",
        "LiberationMono-Regular",
        "NotoSansMono-Regular",
        "DejaVuSans.",
        "NotoSans-Regular",
        "LiberationSans-Regular",
    ];
    let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join(".local/share/fonts"));
        dirs.push(Path::new(&home).join(".fonts"));
    }
    let mut found = Vec::new();
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if is_font_file(&path) {
                found.push(path);
            }
        }
    }
    let rank = |p: &PathBuf| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        PREFERRED.iter().position(|pref| name.starts_with(pref)).unwrap_or(PREFERRED.len())
    };
    found.sort_by_key(|p| (rank(p), p.clone()));
    found.into_iter().map(|p| (p, 0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_endpoints() {
        assert_eq!(mix(0x102030, 0xffffff, 0.0), 0x102030);
        assert_eq!(mix(0x102030, 0xffffff, 1.0), 0xffffff);
        assert_eq!(mix(0x000000, 0xffffff, 0.5), 0x7f7f7f);
    }

    #[test]
    fn round_rect_covers_centre_not_corners() {
        let mut c = Canvas::new(20, 20, 0);
        c.round_rect(0.0, 0.0, 20.0, 20.0, 10.0, 0xffffff);
        assert_eq!(c.px[10 * 20 + 10], 0xffffff);
        assert_eq!(c.px[0], 0); // corner is outside the circle
        c.fill_rect(-5, -5, 8, 8, 0xff0000); // clipped, must not panic
        assert_eq!(c.px[0], 0xff0000);
    }

    #[test]
    fn net_wm_icon_picks_and_scales() {
        // A 1x1 red image followed by a 4x4 opaque green one.
        let mut data = vec![1, 1, 0xffff0000];
        data.extend([4, 4]);
        data.extend([0xff00ff00u32; 16]);
        let icon = Argb::from_net_wm_icon(&data, 2).unwrap();
        assert_eq!(icon.px, vec![0xff00ff00; 4]);
        // Truncated data falls back to what is complete.
        let icon = Argb::from_net_wm_icon(&[1, 1, 0xffff0000, 8, 8, 0], 2).unwrap();
        assert_eq!(icon.px, vec![0xffff0000; 4]);
        assert!(Argb::from_net_wm_icon(&[], 16).is_none());
        assert!(Argb::from_net_wm_icon(&[0, 0], 16).is_none());
    }
}
