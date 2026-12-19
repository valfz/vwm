//! Built-in line icons, drawn from distance functions on a 24x24 grid so they
//! stay crisp at any bar size and need no icon font.

use crate::draw::Canvas;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    // Applications.
    Terminal,
    Browser,
    Code,
    Files,
    Chat,
    Media,
    Mail,
    Image,
    Doc,
    Window,
    // Status.
    Battery,
    Charging,
    Wifi,
    Wired,
    Offline,
    Disk,
    Memory,
    Cpu,
    Volume,
    Muted,
    Keyboard,
    Calendar,
    Clock,
    // Key caps.
    Super,
    ArrowLeft,
    ArrowDown,
    ArrowUp,
    ArrowRight,
    // Layouts.
    Splits,
    Stack,
    Zoom,
}

type Pt = (f32, f32);

#[derive(Clone, Copy)]
enum G {
    Line(f32, f32, f32, f32),
    /// x, y, width, height, corner radius.
    Rect(f32, f32, f32, f32, f32),
    Circle(f32, f32, f32),
    /// Centre, radius, from/to angle in degrees (0 = right, 90 = down).
    Arc(f32, f32, f32, f32, f32),
    /// Open polyline.
    Path(&'static [Pt]),
    /// Closed polygon.
    Poly(&'static [Pt]),
}

#[derive(Clone, Copy)]
enum Op {
    /// Outline, one stroke wide.
    Stroke,
    /// Outline at reduced opacity (an unlit signal bar).
    Faint,
    /// Solid interior.
    Fill,
    /// Erase everything drawn so far within this distance of the shape.
    Cut(f32),
}

const STROKE: f32 = 2.0;

fn segment(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let (ex, ey, wx, wy) = (x1 - x0, y1 - y0, px - x0, py - y0);
    let len2 = ex * ex + ey * ey;
    let t = if len2 > 0.0 { ((wx * ex + wy * ey) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (wx - ex * t).hypot(wy - ey * t)
}

impl G {
    /// Distance from (px, py) to the shape: signed (negative inside) for the
    /// closed shapes, distance to the curve for the open ones.
    fn dist(&self, px: f32, py: f32) -> f32 {
        match *self {
            G::Line(x0, y0, x1, y1) => segment(px, py, x0, y0, x1, y1),
            G::Rect(x, y, w, h, r) => {
                let r = r.min(w / 2.0).min(h / 2.0);
                let qx = (px - (x + w / 2.0)).abs() - (w / 2.0 - r);
                let qy = (py - (y + h / 2.0)).abs() - (h / 2.0 - r);
                qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
            }
            G::Circle(cx, cy, r) => (px - cx).hypot(py - cy) - r,
            G::Arc(cx, cy, r, from, to) => {
                let (dx, dy) = (px - cx, py - cy);
                if (dy.atan2(dx).to_degrees() - from).rem_euclid(360.0) <= to - from {
                    (dx.hypot(dy) - r).abs()
                } else {
                    let end = |deg: f32| {
                        let t = deg.to_radians();
                        (px - (cx + r * t.cos())).hypot(py - (cy + r * t.sin()))
                    };
                    end(from).min(end(to))
                }
            }
            G::Path(pts) => pts
                .windows(2)
                .map(|w| segment(px, py, w[0].0, w[0].1, w[1].0, w[1].1))
                .fold(f32::MAX, f32::min),
            G::Poly(pts) => {
                // Distance to the nearest edge; sign from an even-odd crossing test.
                let mut d = f32::MAX;
                let mut inside = false;
                let mut j = pts.len() - 1;
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[j]);
                    d = d.min(segment(px, py, a.0, a.1, b.0, b.1));
                    if (a.1 > py) != (b.1 > py) && px < (b.0 - a.0) * (py - a.1) / (b.1 - a.1) + a.0 {
                        inside = !inside;
                    }
                    j = i;
                }
                if inside {
                    -d
                } else {
                    d
                }
            }
        }
    }
}

const CHEVRON: [Pt; 3] = [(6.5, 9.0), (10.0, 12.0), (6.5, 15.0)];
const CODE_L: [Pt; 3] = [(8.5, 7.5), (4.0, 12.0), (8.5, 16.5)];
const CODE_R: [Pt; 3] = [(15.5, 7.5), (20.0, 12.0), (15.5, 16.5)];
const FOLDER: [Pt; 6] = [(3.0, 6.5), (9.5, 6.5), (11.5, 9.0), (21.0, 9.0), (21.0, 18.5), (3.0, 18.5)];
const TAIL: [Pt; 3] = [(8.0, 17.0), (8.0, 20.5), (12.5, 17.0)];
const PLAY: [Pt; 3] = [(10.0, 8.0), (16.2, 12.0), (10.0, 16.0)];
const FLAP: [Pt; 3] = [(3.8, 7.5), (12.0, 13.2), (20.2, 7.5)];
const HILLS: [Pt; 5] = [(3.8, 17.0), (9.0, 12.0), (13.0, 15.8), (15.5, 13.5), (20.2, 17.5)];
const PAGE: [Pt; 5] = [(6.0, 3.0), (14.0, 3.0), (18.5, 7.5), (18.5, 21.0), (6.0, 21.0)];
const BOLT: [Pt; 6] = [(12.75, 2.5), (6.05, 13.0), (10.25, 13.0), (8.75, 21.5), (15.45, 11.0), (11.25, 11.0)];
const SPEAKER: [Pt; 6] = [(2.5, 9.5), (6.5, 9.5), (11.5, 5.0), (11.5, 19.0), (6.5, 14.5), (2.5, 14.5)];
const HANDS: [Pt; 3] = [(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)];
const HEAD_LEFT: [Pt; 3] = [(10.5, 5.5), (4.0, 12.0), (10.5, 18.5)];
const HEAD_RIGHT: [Pt; 3] = [(13.5, 5.5), (20.0, 12.0), (13.5, 18.5)];
const HEAD_UP: [Pt; 3] = [(5.5, 10.5), (12.0, 4.0), (18.5, 10.5)];
const HEAD_DOWN: [Pt; 3] = [(5.5, 13.5), (12.0, 20.0), (18.5, 13.5)];

/// The shapes of an icon, in drawing order. `level` (0..=1) fills the battery,
/// lights Wi-Fi bars and adds volume waves.
fn shapes(icon: Icon, level: f32) -> Vec<(G, Op)> {
    use Op::*;
    let level = level.clamp(0.0, 1.0);
    let lit = |on: bool| if on { Stroke } else { Faint };
    let frame = (G::Rect(3.0, 4.5, 18.0, 15.0, 2.5), Stroke);
    match icon {
        Icon::Terminal => vec![
            (G::Rect(2.5, 4.5, 19.0, 15.0, 3.0), Stroke),
            (G::Path(&CHEVRON), Stroke),
            (G::Line(12.5, 15.0, 17.0, 15.0), Stroke),
        ],
        Icon::Browser => vec![
            (G::Circle(12.0, 12.0, 9.0), Stroke),
            (G::Line(3.0, 12.0, 21.0, 12.0), Stroke),
            // The two meridians are arcs of larger circles through both poles.
            (G::Arc(20.125, 12.0, 12.125, 132.1, 227.9), Stroke),
            (G::Arc(3.875, 12.0, 12.125, -47.9, 47.9), Stroke),
        ],
        Icon::Code => vec![
            (G::Path(&CODE_L), Stroke),
            (G::Path(&CODE_R), Stroke),
            (G::Line(13.6, 5.5, 10.4, 18.5), Stroke),
        ],
        Icon::Files => vec![(G::Poly(&FOLDER), Stroke)],
        Icon::Chat => vec![(G::Rect(3.0, 4.5, 18.0, 12.5, 3.5), Stroke), (G::Path(&TAIL), Stroke)],
        Icon::Media => vec![(G::Circle(12.0, 12.0, 9.0), Stroke), (G::Poly(&PLAY), Fill)],
        Icon::Mail => vec![(G::Rect(3.0, 5.5, 18.0, 13.0, 2.5), Stroke), (G::Path(&FLAP), Stroke)],
        Icon::Image => vec![frame, (G::Circle(8.5, 9.5, 1.5), Fill), (G::Path(&HILLS), Stroke)],
        Icon::Doc => vec![
            (G::Poly(&PAGE), Stroke),
            (G::Line(9.2, 12.0, 15.3, 12.0), Stroke),
            (G::Line(9.2, 16.0, 15.3, 16.0), Stroke),
        ],
        Icon::Window => vec![frame, (G::Line(3.0, 9.0, 21.0, 9.0), Stroke)],
        Icon::Battery | Icon::Charging => {
            let mut v = vec![
                (G::Rect(1.5, 6.5, 18.5, 11.0, 2.8), Stroke),
                (G::Rect(21.0, 9.8, 1.8, 4.4, 0.9), Fill),
                (G::Rect(4.2, 9.2, 13.1 * level.max(0.1), 5.6, 1.0), Fill),
            ];
            if icon == Icon::Charging {
                v.push((G::Poly(&BOLT), Cut(1.4)));
                v.push((G::Poly(&BOLT), Fill));
            }
            v
        }
        Icon::Wifi | Icon::Offline => {
            let off = icon == Icon::Offline;
            let mut v = vec![
                (G::Circle(12.0, 19.0, 1.6), Fill),
                (G::Arc(12.0, 19.0, 5.2, 225.0, 315.0), lit(!off)),
                (G::Arc(12.0, 19.0, 9.6, 225.0, 315.0), lit(!off && level > 0.33)),
                (G::Arc(12.0, 19.0, 14.0, 225.0, 315.0), lit(!off && level > 0.66)),
            ];
            if off {
                v.push((G::Line(4.5, 4.5, 19.5, 20.5), Cut(2.4)));
                v.push((G::Line(4.5, 4.5, 19.5, 20.5), Stroke));
            }
            v
        }
        Icon::Wired => vec![
            (G::Rect(9.0, 3.0, 6.0, 5.0, 1.2), Stroke),
            (G::Rect(2.5, 16.0, 6.0, 5.0, 1.2), Stroke),
            (G::Rect(15.5, 16.0, 6.0, 5.0, 1.2), Stroke),
            (G::Line(12.0, 8.0, 12.0, 12.0), Stroke),
            (G::Line(5.5, 12.0, 18.5, 12.0), Stroke),
            (G::Line(5.5, 12.0, 5.5, 16.0), Stroke),
            (G::Line(18.5, 12.0, 18.5, 16.0), Stroke),
        ],
        Icon::Disk => vec![
            (G::Rect(2.5, 5.0, 19.0, 14.0, 2.8), Stroke),
            (G::Line(2.5, 13.5, 21.5, 13.5), Stroke),
            (G::Circle(7.0, 16.3, 1.0), Fill),
            (G::Circle(10.5, 16.3, 1.0), Fill),
        ],
        Icon::Memory => vec![
            (G::Rect(2.5, 7.0, 19.0, 8.5, 1.6), Stroke),
            (G::Line(7.5, 10.0, 7.5, 12.5), Stroke),
            (G::Line(12.0, 10.0, 12.0, 12.5), Stroke),
            (G::Line(16.5, 10.0, 16.5, 12.5), Stroke),
            (G::Line(5.5, 15.5, 5.5, 18.5), Stroke),
            (G::Line(9.8, 15.5, 9.8, 18.5), Stroke),
            (G::Line(14.2, 15.5, 14.2, 18.5), Stroke),
            (G::Line(18.5, 15.5, 18.5, 18.5), Stroke),
        ],
        Icon::Cpu => vec![
            (G::Rect(6.0, 6.0, 12.0, 12.0, 2.2), Stroke),
            (G::Rect(9.6, 9.6, 4.8, 4.8, 0.8), Fill),
            (G::Line(9.5, 2.5, 9.5, 6.0), Stroke),
            (G::Line(14.5, 2.5, 14.5, 6.0), Stroke),
            (G::Line(9.5, 18.0, 9.5, 21.5), Stroke),
            (G::Line(14.5, 18.0, 14.5, 21.5), Stroke),
            (G::Line(2.5, 9.5, 6.0, 9.5), Stroke),
            (G::Line(2.5, 14.5, 6.0, 14.5), Stroke),
            (G::Line(18.0, 9.5, 21.5, 9.5), Stroke),
            (G::Line(18.0, 14.5, 21.5, 14.5), Stroke),
        ],
        Icon::Volume => vec![
            (G::Poly(&SPEAKER), Fill),
            (G::Arc(11.5, 12.0, 4.5, -48.0, 48.0), lit(level > 0.0)),
            (G::Arc(11.5, 12.0, 8.5, -48.0, 48.0), lit(level > 0.5)),
        ],
        Icon::Muted => vec![
            (G::Poly(&SPEAKER), Fill),
            (G::Line(15.5, 9.5, 20.5, 14.5), Stroke),
            (G::Line(20.5, 9.5, 15.5, 14.5), Stroke),
        ],
        Icon::Keyboard => vec![
            (G::Rect(2.0, 6.0, 20.0, 12.0, 2.8), Stroke),
            (G::Circle(6.2, 10.2, 0.95), Fill),
            (G::Circle(9.9, 10.2, 0.95), Fill),
            (G::Circle(14.1, 10.2, 0.95), Fill),
            (G::Circle(17.8, 10.2, 0.95), Fill),
            (G::Line(8.2, 14.2, 15.8, 14.2), Stroke),
        ],
        Icon::Calendar => vec![
            (G::Rect(3.5, 5.0, 17.0, 15.5, 2.8), Stroke),
            (G::Line(3.5, 10.0, 20.5, 10.0), Stroke),
            (G::Line(8.0, 3.0, 8.0, 6.5), Stroke),
            (G::Line(16.0, 3.0, 16.0, 6.5), Stroke),
        ],
        Icon::Clock => vec![(G::Circle(12.0, 12.0, 9.0), Stroke), (G::Path(&HANDS), Stroke)],
        Icon::Super => vec![
            (G::Rect(4.0, 4.0, 7.2, 7.2, 1.3), Fill),
            (G::Rect(12.8, 4.0, 7.2, 7.2, 1.3), Fill),
            (G::Rect(4.0, 12.8, 7.2, 7.2, 1.3), Fill),
            (G::Rect(12.8, 12.8, 7.2, 7.2, 1.3), Fill),
        ],
        Icon::ArrowLeft => vec![(G::Line(20.0, 12.0, 4.0, 12.0), Stroke), (G::Path(&HEAD_LEFT), Stroke)],
        Icon::ArrowRight => vec![(G::Line(4.0, 12.0, 20.0, 12.0), Stroke), (G::Path(&HEAD_RIGHT), Stroke)],
        Icon::ArrowUp => vec![(G::Line(12.0, 20.0, 12.0, 4.0), Stroke), (G::Path(&HEAD_UP), Stroke)],
        Icon::ArrowDown => vec![(G::Line(12.0, 4.0, 12.0, 20.0), Stroke), (G::Path(&HEAD_DOWN), Stroke)],
        Icon::Splits => vec![frame, (G::Line(12.0, 4.5, 12.0, 19.5), Stroke), (G::Line(12.0, 12.0, 21.0, 12.0), Stroke)],
        Icon::Stack => vec![
            frame,
            (G::Line(13.0, 4.5, 13.0, 19.5), Stroke),
            (G::Line(13.0, 9.5, 21.0, 9.5), Stroke),
            (G::Line(13.0, 14.5, 21.0, 14.5), Stroke),
        ],
        Icon::Zoom => vec![frame, (G::Rect(6.8, 8.3, 10.4, 7.4, 1.0), Fill)],
    }
}

/// The classic arrow pointer, tip at the top-left corner of a 24-unit grid.
const POINTER: [Pt; 7] = [(1.5, 1.5), (1.5, 18.5), (5.8, 14.6), (8.9, 21.2), (11.9, 19.8), (8.9, 13.4), (14.6, 13.4)];

/// A `size`x`size` arrow pointer as two bitmaps, row by row: the pixels of the
/// arrow itself, and those of the arrow plus the outline around it.
pub fn pointer(size: u32) -> (Vec<bool>, Vec<bool>) {
    let scale = size as f32 / 24.0;
    let shape = G::Poly(&POINTER);
    let mut body = Vec::with_capacity((size * size) as usize);
    let mut outline = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let d = shape.dist((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale);
            body.push(d <= 0.0);
            // The rim is one screen pixel wide, or a little more when scaled up.
            outline.push(d <= (1.0 / scale).max(1.0));
        }
    }
    (body, outline)
}

/// Draw `icon` into the `size`x`size` square whose top-left corner is (x, y).
pub fn draw(c: &mut Canvas, icon: Icon, level: f32, x: i32, y: i32, size: u32, color: u32) {
    let shapes = shapes(icon, level);
    let scale = size as f32 / 24.0;
    // Keep strokes at least 1.5 px wide so small icons stay legible.
    let half = (STROKE / 2.0).max(0.75 / scale);
    let aa = |v: f32| (v * scale + 0.5).clamp(0.0, 1.0);
    for py in 0..size as i32 {
        for px in 0..size as i32 {
            let (gx, gy) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let mut cov = 0.0f32;
            for (g, op) in &shapes {
                let d = g.dist(gx, gy);
                match op {
                    Op::Stroke => cov = cov.max(aa(half - d.abs())),
                    Op::Faint => cov = cov.max(aa(half - d.abs()) * 0.3),
                    Op::Fill => cov = cov.max(aa(-d)),
                    Op::Cut(grow) => cov *= 1.0 - aa(grow - d),
                }
            }
            c.blend(x + px, y + py, color, cov);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances() {
        assert_eq!(G::Line(0.0, 0.0, 10.0, 0.0).dist(5.0, 3.0), 3.0);
        assert_eq!(G::Circle(0.0, 0.0, 5.0).dist(0.0, 0.0), -5.0);
        assert!(G::Rect(0.0, 0.0, 10.0, 10.0, 0.0).dist(5.0, 5.0) < 0.0);
        assert!(G::Rect(0.0, 0.0, 10.0, 10.0, 0.0).dist(12.0, 5.0) > 1.9);
        assert!(G::Poly(&PLAY).dist(12.0, 12.0) < 0.0);
        assert!(G::Poly(&PLAY).dist(3.0, 3.0) > 0.0);
        // On the arc itself, and past its end.
        let arc = G::Arc(0.0, 0.0, 10.0, 225.0, 315.0);
        assert!(arc.dist(0.0, -10.0).abs() < 1e-3);
        assert!((arc.dist(10.0, 0.0) - 7.65).abs() < 0.05);
    }

    #[test]
    fn every_icon_draws_inside_its_box() {
        let all = [
            Icon::Terminal, Icon::Browser, Icon::Code, Icon::Files, Icon::Chat, Icon::Media, Icon::Mail,
            Icon::Image, Icon::Doc, Icon::Window, Icon::Battery, Icon::Charging, Icon::Wifi, Icon::Wired,
            Icon::Offline, Icon::Disk, Icon::Memory, Icon::Cpu, Icon::Volume, Icon::Muted, Icon::Keyboard,
            Icon::Calendar, Icon::Clock, Icon::Super, Icon::ArrowLeft, Icon::ArrowDown, Icon::ArrowUp,
            Icon::ArrowRight, Icon::Splits, Icon::Stack, Icon::Zoom,
        ];
        for icon in all {
            let mut c = Canvas::new(20, 20, 0);
            draw(&mut c, icon, 0.7, 2, 2, 16, 0xffffff);
            let lit = c.px.iter().filter(|p| **p != 0).count();
            assert!(lit > 10, "{icon:?} drew almost nothing");
            // The one-pixel frame around the icon box stays untouched.
            for i in 0..20 {
                for (x, y) in [(i, 0), (i, 19), (0, i), (19, i)] {
                    assert_eq!(c.px[y * 20 + x], 0, "{icon:?} spilled at {x},{y}");
                }
            }
        }
    }
}
