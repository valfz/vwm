//! Pure geometry, no X: rectangles, the split tree, master/stack, and
//! "which window lies to the left of this one".

use std::fmt::Write;

/// A window id. Kept abstract here so the tree can be tested without X.
pub type Id = u32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w as i32
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h as i32
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Inset by `by` on every side, never collapsing below 1x1.
    pub fn shrink(&self, by: u32) -> Rect {
        let by = by as i32;
        Rect {
            x: self.x + by,
            y: self.y + by,
            w: (self.w as i32 - 2 * by).max(1) as u32,
            h: (self.h as i32 - 2 * by).max(1) as u32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    pub fn axis(self) -> Axis {
        match self {
            Dir::Left | Dir::Right => Axis::Cols,
            Dir::Up | Dir::Down => Axis::Rows,
        }
    }

    /// Right and Down point towards the second half of a split.
    pub fn forward(self) -> bool {
        matches!(self, Dir::Right | Dir::Down)
    }
}

/// How a split divides its area: `Cols` side by side, `Rows` one above the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Cols,
    Rows,
}

impl Axis {
    pub fn flip(self) -> Axis {
        match self {
            Axis::Cols => Axis::Rows,
            Axis::Rows => Axis::Cols,
        }
    }

    /// Split a wide area side by side and a tall one top/bottom.
    pub fn auto(r: Rect) -> Axis {
        if r.w >= r.h {
            Axis::Cols
        } else {
            Axis::Rows
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Leaf(Id),
    Split { axis: Axis, ratio: f32, a: Box<Node>, b: Box<Node> },
}

/// A binary split tree, the same model as Terminator's panes: every window is
/// a leaf, every inner node divides its area between two children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree(Option<Node>);

const MIN_RATIO: f32 = 0.1;
const MAX_RATIO: f32 = 0.9;

impl Node {
    fn contains(&self, id: Id) -> bool {
        match self {
            Node::Leaf(l) => *l == id,
            Node::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    fn last(&self) -> Id {
        match self {
            Node::Leaf(l) => *l,
            Node::Split { b, .. } => b.last(),
        }
    }

    fn leaves(&self, out: &mut Vec<Id>) {
        match self {
            Node::Leaf(l) => out.push(*l),
            Node::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    fn leaf_mut(&mut self, id: Id) -> Option<&mut Node> {
        if matches!(self, Node::Leaf(l) if *l == id) {
            return Some(self);
        }
        match self {
            Node::Split { a, b, .. } => {
                if let Some(n) = a.leaf_mut(id) {
                    return Some(n);
                }
                b.leaf_mut(id)
            }
            Node::Leaf(_) => None,
        }
    }

    fn rects(&self, area: Rect, out: &mut Vec<(Id, Rect)>) {
        match self {
            Node::Leaf(l) => out.push((*l, area)),
            Node::Split { axis, ratio, a, b } => {
                let (ra, rb) = divide(area, *axis, *ratio);
                a.rects(ra, out);
                b.rects(rb, out);
            }
        }
    }

    /// Returns the remaining subtree (None if this node was the leaf itself)
    /// and whether the leaf was found.
    fn without(self, id: Id) -> (Option<Node>, bool) {
        match self {
            Node::Leaf(l) if l == id => (None, true),
            Node::Leaf(_) => (Some(self), false),
            Node::Split { axis, ratio, a, b } => {
                let (a, hit) = a.without(id);
                let Some(a) = a else { return (Some(*b), true) };
                if hit {
                    return (Some(Node::Split { axis, ratio, a: Box::new(a), b }), true);
                }
                let (b, hit) = b.without(id);
                match b {
                    Some(b) => (Some(Node::Split { axis, ratio, a: Box::new(a), b: Box::new(b) }), hit),
                    None => (Some(a), true),
                }
            }
        }
    }

    /// Walk up from leaf `id` and let the nearest enclosing split that
    /// satisfies `f` handle it. None: `id` is not below this node.
    fn nearest_split(&mut self, id: Id, f: &mut dyn FnMut(&mut Axis, &mut f32) -> bool) -> Option<bool> {
        match self {
            Node::Leaf(l) => (*l == id).then_some(false),
            Node::Split { axis, ratio, a, b } => {
                let done = match a.nearest_split(id, f) {
                    Some(done) => done,
                    None => b.nearest_split(id, f)?,
                };
                Some(done || f(axis, ratio))
            }
        }
    }

    fn write(&self, out: &mut String) {
        match self {
            Node::Leaf(l) => {
                let _ = write!(out, "{l}");
            }
            Node::Split { axis, ratio, a, b } => {
                let _ = write!(out, "({} {ratio:.3} ", if *axis == Axis::Cols { 'c' } else { 'r' });
                a.write(out);
                out.push(' ');
                b.write(out);
                out.push(')');
            }
        }
    }

    fn parse<'a>(tok: &mut impl Iterator<Item = &'a str>) -> Option<Node> {
        match tok.next()? {
            "(" => {
                let axis = match tok.next()? {
                    "c" => Axis::Cols,
                    "r" => Axis::Rows,
                    _ => return None,
                };
                let ratio: f32 = tok.next()?.parse().ok()?;
                let a = Node::parse(tok)?;
                let b = Node::parse(tok)?;
                (tok.next()? == ")").then(|| Node::Split {
                    axis,
                    ratio: if ratio.is_finite() { ratio.clamp(MIN_RATIO, MAX_RATIO) } else { 0.5 },
                    a: Box::new(a),
                    b: Box::new(b),
                })
            }
            t => t.parse().ok().map(Node::Leaf),
        }
    }
}

fn divide(area: Rect, axis: Axis, ratio: f32) -> (Rect, Rect) {
    match axis {
        Axis::Cols => {
            let wa = ((area.w as f32 * ratio).round() as u32).clamp(1, area.w.max(2) - 1);
            let wb = area.w.saturating_sub(wa).max(1);
            (Rect::new(area.x, area.y, wa, area.h), Rect::new(area.x + wa as i32, area.y, wb, area.h))
        }
        Axis::Rows => {
            let ha = ((area.h as f32 * ratio).round() as u32).clamp(1, area.h.max(2) - 1);
            let hb = area.h.saturating_sub(ha).max(1);
            (Rect::new(area.x, area.y, area.w, ha), Rect::new(area.x, area.y + ha as i32, area.w, hb))
        }
    }
}

impl Tree {
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub fn contains(&self, id: Id) -> bool {
        self.0.as_ref().is_some_and(|n| n.contains(id))
    }

    /// Leaves in layout order (left to right, top to bottom).
    pub fn leaves(&self) -> Vec<Id> {
        let mut out = Vec::new();
        if let Some(n) = &self.0 {
            n.leaves(&mut out);
        }
        out
    }

    /// One rect per leaf, tiling `area` exactly.
    pub fn rects(&self, area: Rect) -> Vec<(Id, Rect)> {
        let mut out = Vec::new();
        if let Some(n) = &self.0 {
            n.rects(area, &mut out);
        }
        out
    }

    /// Add `new` by splitting the leaf `at` along `axis`; `new` takes the first
    /// half when `before`. With no usable `at`, the last leaf is split.
    pub fn insert(&mut self, new: Id, at: Option<Id>, axis: Axis, before: bool) {
        if self.contains(new) {
            return;
        }
        let Some(root) = &mut self.0 else {
            self.0 = Some(Node::Leaf(new));
            return;
        };
        let target = at.filter(|t| root.contains(*t)).unwrap_or_else(|| root.last());
        if let Some(leaf) = root.leaf_mut(target) {
            let (a, b) = if before { (new, target) } else { (target, new) };
            *leaf = Node::Split { axis, ratio: 0.5, a: Box::new(Node::Leaf(a)), b: Box::new(Node::Leaf(b)) };
        }
    }

    /// Remove a leaf; its sibling takes over the freed space.
    pub fn remove(&mut self, id: Id) -> bool {
        match self.0.take() {
            Some(root) => {
                let (rest, hit) = root.without(id);
                self.0 = rest;
                hit
            }
            None => false,
        }
    }

    /// Drop every leaf for which `keep` is false.
    pub fn retain(&mut self, keep: impl Fn(Id) -> bool) {
        for id in self.leaves() {
            if !keep(id) {
                self.remove(id);
            }
        }
    }

    /// Exchange the places of two windows.
    pub fn swap(&mut self, x: Id, y: Id) -> bool {
        let Some(root) = &mut self.0 else { return false };
        if x == y || !root.contains(x) || !root.contains(y) {
            return false;
        }
        // Two steps through a placeholder that cannot be a real window id.
        const HOLE: Id = Id::MAX;
        for (from, to) in [(x, HOLE), (y, x), (HOLE, y)] {
            if let Some(leaf) = root.leaf_mut(from) {
                *leaf = Node::Leaf(to);
            }
        }
        true
    }

    /// Move the divider nearest to `id` that runs across `dir`, in that
    /// direction, by `step` (a fraction of the split).
    pub fn resize(&mut self, id: Id, dir: Dir, step: f32) -> bool {
        let delta = if dir.forward() { step } else { -step };
        let Some(root) = &mut self.0 else { return false };
        root.nearest_split(id, &mut |axis, ratio| {
            if *axis != dir.axis() {
                return false;
            }
            *ratio = (*ratio + delta).clamp(MIN_RATIO, MAX_RATIO);
            true
        }) == Some(true)
    }

    /// Turn the split that holds `id` from side-by-side into stacked or back.
    pub fn rotate(&mut self, id: Id) -> bool {
        let Some(root) = &mut self.0 else { return false };
        root.nearest_split(id, &mut |axis, _| {
            *axis = axis.flip();
            true
        }) == Some(true)
    }

    /// Pull `id` out of its place and give it the whole `dir` edge of the area.
    /// False if it is already there or is the only window.
    pub fn to_edge(&mut self, id: Id, dir: Dir) -> bool {
        match &self.0 {
            Some(Node::Split { axis, a, b, .. }) => {
                let edge = if dir.forward() { b } else { a };
                if *axis == dir.axis() && **edge == Node::Leaf(id) {
                    return false;
                }
            }
            _ => return false,
        }
        if !self.remove(id) {
            return false;
        }
        let leaf = Node::Leaf(id);
        self.0 = Some(match self.0.take() {
            Some(rest) => {
                let (a, b) = if dir.forward() { (rest, leaf) } else { (leaf, rest) };
                Node::Split { axis: dir.axis(), ratio: 0.5, a: Box::new(a), b: Box::new(b) }
            }
            None => leaf,
        });
        true
    }

    /// Compact text form, e.g. `(c 0.500 12 (r 0.500 34 56))`, or `-` when empty.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        match &self.0 {
            Some(n) => n.write(&mut out),
            None => out.push('-'),
        }
        out
    }

    /// Inverse of `serialize`. Anything malformed gives an empty tree.
    pub fn parse(s: &str) -> Tree {
        let spaced = s.replace('(', " ( ").replace(')', " ) ");
        let mut tok = spaced.split_whitespace();
        let node = Node::parse(&mut tok);
        Tree(if tok.next().is_none() { node } else { None })
    }
}

/// dwm's tile: `nmaster` windows share a master column `mfact` wide on the
/// left, the rest share the column on the right. One rect per window, in order.
pub fn stack(area: Rect, n: usize, mfact: f32, nmaster: usize) -> Vec<Rect> {
    let nm = nmaster.min(n);
    let mw = if n > nm && nm > 0 {
        ((area.w as f32 * mfact) as u32).clamp(1, area.w.max(2) - 1)
    } else if nm == 0 {
        0
    } else {
        area.w
    };
    let mut out = Vec::with_capacity(n);
    column(&mut out, Rect::new(area.x, area.y, mw, area.h), nm);
    column(&mut out, Rect::new(area.x + mw as i32, area.y, area.w - mw, area.h), n - nm);
    out
}

fn column(out: &mut Vec<Rect>, col: Rect, n: usize) {
    let mut y = col.y;
    for i in 0..n {
        let h = ((col.bottom() - y).max(1) as u32 / (n - i) as u32).max(1);
        out.push(Rect::new(col.x, y, col.w, h));
        y += h as i32;
    }
}

/// The window that faces `from` in direction `dir`: it must lie that way and
/// share part of the edge, so a window that is only diagonally across never
/// counts. Pass `others` ordered most-recently-focused first: that order
/// breaks ties, so going right and then left brings you back where you started.
pub fn neighbor(from: Rect, others: &[(Id, Rect)], dir: Dir) -> Option<Id> {
    let overlap = |a0: i32, a1: i32, b0: i32, b1: i32| a1.min(b1) - a0.max(b0);
    // Twice the centre, to stay in integers.
    let centre = |r: Rect| (2 * r.x + r.w as i32, 2 * r.y + r.h as i32);
    let (fcx, fcy) = centre(from);
    let mut best: Option<(i32, Id)> = None;
    for &(id, r) in others {
        let (rcx, rcy) = centre(r);
        let (ahead, dist, shared) = match dir {
            Dir::Left => (rcx < fcx, from.x - r.right(), overlap(from.y, from.bottom(), r.y, r.bottom())),
            Dir::Right => (rcx > fcx, r.x - from.right(), overlap(from.y, from.bottom(), r.y, r.bottom())),
            Dir::Up => (rcy < fcy, from.y - r.bottom(), overlap(from.x, from.right(), r.x, r.right())),
            Dir::Down => (rcy > fcy, r.y - from.bottom(), overlap(from.x, from.right(), r.x, r.right())),
        };
        // Overlapping floating windows count as touching (distance 0).
        let dist = dist.max(0);
        if ahead && shared > 0 && best.map_or(true, |(b, _)| dist < b) {
            best = Some((dist, id));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 1000, 600);

    fn area_sum(rects: &[(Id, Rect)]) -> u64 {
        rects.iter().map(|(_, r)| r.w as u64 * r.h as u64).sum()
    }

    /// [1 | 2 / 3]: 1 on the left, 2 above 3 on the right.
    fn three() -> Tree {
        let mut t = Tree::default();
        t.insert(1, None, Axis::Cols, false);
        t.insert(2, Some(1), Axis::Cols, false);
        t.insert(3, Some(2), Axis::Rows, false);
        t
    }

    #[test]
    fn insert_splits_the_target() {
        let t = three();
        assert_eq!(t.leaves(), vec![1, 2, 3]);
        let r = t.rects(AREA);
        assert_eq!(r[0], (1, Rect::new(0, 0, 500, 600)));
        assert_eq!(r[1], (2, Rect::new(500, 0, 500, 300)));
        assert_eq!(r[2], (3, Rect::new(500, 300, 500, 300)));
        assert_eq!(area_sum(&r), 600_000);
    }

    #[test]
    fn insert_before_and_fallback_target() {
        let mut t = Tree::default();
        t.insert(1, Some(99), Axis::Cols, false);
        t.insert(2, Some(99), Axis::Rows, true); // unknown target: split the last leaf
        assert_eq!(t.leaves(), vec![2, 1]);
        t.insert(2, None, Axis::Cols, false); // already there: no-op
        assert_eq!(t.leaves(), vec![2, 1]);
    }

    #[test]
    fn remove_gives_space_to_sibling() {
        let mut t = three();
        assert!(t.remove(2));
        assert_eq!(t.rects(AREA), vec![(1, Rect::new(0, 0, 500, 600)), (3, Rect::new(500, 0, 500, 600))]);
        assert!(t.remove(1));
        assert_eq!(t.rects(AREA), vec![(3, AREA)]);
        assert!(!t.remove(1));
        assert!(t.remove(3));
        assert!(t.is_empty());
    }

    #[test]
    fn swap_exchanges_places() {
        let mut t = three();
        assert!(t.swap(1, 3));
        assert_eq!(t.leaves(), vec![3, 2, 1]);
        assert!(!t.swap(1, 42));
        assert_eq!(t.leaves(), vec![3, 2, 1]);
    }

    #[test]
    fn resize_moves_nearest_matching_divider() {
        let mut t = three();
        // 3 sits in the right column: Up moves the divider between 2 and 3.
        assert!(t.resize(3, Dir::Up, 0.1));
        let r = t.rects(AREA);
        assert_eq!(r[1].1.h, 240);
        assert_eq!(r[2].1.h, 360);
        // Left/Right has no row-level divider near 3, so the column divider moves.
        assert!(t.resize(3, Dir::Left, 0.1));
        assert_eq!(t.rects(AREA)[0].1.w, 400);
        // 1 has no horizontal divider above it at all.
        assert!(!t.resize(1, Dir::Up, 0.1));
        for _ in 0..50 {
            t.resize(1, Dir::Right, 0.1);
        }
        assert_eq!(t.rects(AREA)[0].1.w, 900);
    }

    #[test]
    fn rotate_flips_parent() {
        let mut t = three();
        assert!(t.rotate(3));
        let r = t.rects(AREA);
        assert_eq!(r[1], (2, Rect::new(500, 0, 250, 600)));
        assert_eq!(r[2], (3, Rect::new(750, 0, 250, 600)));
    }

    #[test]
    fn to_edge_takes_a_full_side() {
        let mut t = three();
        assert!(t.to_edge(3, Dir::Down));
        let r = t.rects(AREA);
        assert_eq!(r[2], (3, Rect::new(0, 300, 1000, 300)));
        assert_eq!(area_sum(&r), 600_000);
        assert!(!t.to_edge(3, Dir::Down)); // already the bottom edge
        assert!(t.to_edge(3, Dir::Left));
        assert_eq!(t.rects(AREA)[0], (3, Rect::new(0, 0, 500, 600)));
        let mut one = Tree::default();
        one.insert(7, None, Axis::Cols, false);
        assert!(!one.to_edge(7, Dir::Left));
    }

    #[test]
    fn serialize_roundtrip() {
        let mut t = three();
        t.resize(3, Dir::Up, 0.125);
        let s = t.serialize();
        assert_eq!(s, "(c 0.500 1 (r 0.375 2 3))");
        assert_eq!(Tree::parse(&s), t);
        assert_eq!(Tree::parse("-"), Tree::default());
        assert_eq!(Tree::parse("(c 0.5 1"), Tree::default());
        assert_eq!(Tree::parse("1 2"), Tree::default());
        assert_eq!(Tree::default().serialize(), "-");
    }

    #[test]
    fn retain_prunes() {
        let mut t = three();
        t.retain(|id| id != 2);
        assert_eq!(t.leaves(), vec![1, 3]);
    }

    #[test]
    fn stack_layout() {
        assert!(stack(AREA, 0, 0.55, 1).is_empty());
        assert_eq!(stack(AREA, 1, 0.55, 1), vec![AREA]);
        let r = stack(AREA, 4, 0.6, 1);
        assert_eq!(r[0], Rect::new(0, 0, 600, 600));
        assert_eq!(r[1], Rect::new(600, 0, 400, 200));
        assert_eq!(r[3], Rect::new(600, 400, 400, 200));
        let two = stack(AREA, 3, 0.5, 2);
        assert_eq!(two[1], Rect::new(0, 300, 500, 300));
        assert_eq!(two[2], Rect::new(500, 0, 500, 600));
        // Heights always add up, even when they do not divide evenly.
        let odd = stack(Rect::new(0, 0, 1000, 601), 4, 0.5, 1);
        assert_eq!(odd[1].h + odd[2].h + odd[3].h, 601);
    }

    #[test]
    fn neighbor_follows_geometry_and_recency() {
        let r = three().rects(AREA);
        let (a, b, c) = (r[0].1, r[1].1, r[2].1);
        assert_eq!(neighbor(b, &[(1, a), (3, c)], Dir::Left), Some(1));
        assert_eq!(neighbor(b, &[(1, a), (3, c)], Dir::Down), Some(3));
        assert_eq!(neighbor(b, &[(1, a), (3, c)], Dir::Up), None);
        assert_eq!(neighbor(c, &[(1, a), (2, b)], Dir::Right), None);
        // Both 2 and 3 touch 1 on the right: the first listed (most recent) wins.
        assert_eq!(neighbor(a, &[(3, c), (2, b)], Dir::Right), Some(3));
        assert_eq!(neighbor(a, &[(2, b), (3, c)], Dir::Right), Some(2));
        // Only a window that faces this one counts, however near a diagonal one is.
        let from = Rect::new(0, 0, 100, 100);
        let diagonal = Rect::new(110, 200, 100, 100);
        let facing = Rect::new(400, 50, 100, 100);
        assert_eq!(neighbor(from, &[(1, diagonal), (2, facing)], Dir::Right), Some(2));
        assert_eq!(neighbor(from, &[(1, diagonal)], Dir::Right), None);
        assert_eq!(neighbor(from, &[(1, diagonal)], Dir::Down), None);
        // Of two facing windows, the nearer one.
        let near = Rect::new(150, 0, 100, 100);
        assert_eq!(neighbor(from, &[(2, facing), (3, near)], Dir::Right), Some(3));
        // The full-height left column has nothing below it, even with a window down and to the right.
        assert_eq!(neighbor(a, &[(2, b), (3, c)], Dir::Down), None);
    }

    #[test]
    fn shrink_never_collapses() {
        assert_eq!(Rect::new(0, 0, 10, 10).shrink(3), Rect::new(3, 3, 4, 4));
        assert_eq!(Rect::new(0, 0, 4, 4).shrink(3), Rect::new(3, 3, 1, 1));
    }
}
