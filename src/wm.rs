//! X11 plumbing: connection, grabs, the event loop, clients, tags, focus, and
//! the windows the bars are drawn into.

use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::fmt::Write as _;
use std::os::unix::process::CommandExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyError;
use x11rb::properties::{WmClass, WmHints, WmSizeHints};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{atom_manager, COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

use crate::bar::{self, Glyph, Hit, TagCell, Top, Ui};
use crate::config::{self, Cmd, CAPSLOCK, NUMLOCK};
use crate::draw::{Argb, Canvas, Fonts};
use crate::icons::Icon;
use crate::layout::{self, Axis, Dir, Rect, Tree};
use crate::status::{self, Status};

pub type Res<T> = Result<T, Box<dyn Error>>;

atom_manager! {
    pub Atoms: AtomsCookie {
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_TAKE_FOCUS,
        WM_STATE,
        UTF8_STRING,
        _NET_SUPPORTED,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_NAME,
        _NET_ACTIVE_WINDOW,
        _NET_CLIENT_LIST,
        _NET_NUMBER_OF_DESKTOPS,
        _NET_CURRENT_DESKTOP,
        _NET_WM_DESKTOP,
        _NET_WM_STATE,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_SPLASH,
        _NET_WM_WINDOW_TYPE_TOOLBAR,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_ICON,
        _XKB_RULES_NAMES,
        _XROOTPMAP_ID,
        _VWM_STATE,
        _VWM_TICK,
    }
}

/// What a key can do. Bound in `config::keys()`.
#[derive(Clone, Copy)]
pub enum Action {
    /// Run a program.
    Spawn(Cmd),
    /// Run a program whose window opens on that side of the focused one.
    SpawnSplit(Dir, Cmd),
    /// Run a program, then refresh the status bar (volume keys).
    SpawnStatus(Cmd),
    /// Close the focused window.
    Close,
    /// Focus the window in that direction.
    Focus(Dir),
    /// Focus the next (1) or previous (-1) window.
    FocusCycle(i32),
    /// Move the focused window: swap with its neighbour, or take that screen edge.
    Move(Dir),
    /// Move the nearest divider (or a floating window's corner) that way.
    Resize(Dir),
    /// Go to a tag, launching its pinned program if it is empty.
    View(usize),
    /// Go to the next (1) or previous (-1) tag that has windows.
    ViewCycle(i32),
    /// Send the focused window to a tag.
    SendTo(usize),
    /// Go to the first free tag and run a program there.
    NewTag(Cmd),
    /// Let the focused window fill the work area; the others hide behind it.
    Zoom,
    Fullscreen,
    /// Float or re-tile the focused window.
    Float,
    /// Switch the tag between manual splits and master/stack.
    NextLayout,
    /// Turn the focused window's split from side-by-side to stacked, or back.
    Rotate,
    /// Show or hide the drop-down terminal.
    Scratchpad,
    /// Show or hide the cheat sheet.
    Help,
    ToggleBars,
    /// Re-execute vwm in place, keeping every window.
    Restart,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Splits,
    Stack,
}

struct Client {
    win: Window,
    tag: usize,
    /// Outer geometry as last applied. Hidden windows are parked off-screen.
    rect: Rect,
    /// What was last sent to the server, to skip no-op configures.
    placed: Option<(Rect, u32)>,
    /// Floating, with this outer geometry.
    float: Option<Rect>,
    fullscreen: bool,
    /// The drop-down terminal: floats over whichever tag is in view.
    scratch: bool,
    urgent: bool,
    /// WM_HINTS says it never takes keyboard input.
    no_input: bool,
    take_focus: bool,
    delete: bool,
    title: String,
    /// Lowercased WM_CLASS (instance, class).
    class: (String, String),
    glyph: Glyph,
}

struct Tag {
    /// Every tiled window of the tag, as Terminator-style splits.
    tree: Tree,
    /// The same windows in master/stack order (first = master).
    order: Vec<Window>,
    layout: Layout,
    zoom: bool,
    mfact: f32,
    /// When the pinned program was last launched, so a slow start is not doubled.
    launched: Option<Instant>,
}

impl Tag {
    fn new() -> Tag {
        Tag { tree: Tree::default(), order: Vec::new(), layout: Layout::Splits, zoom: false, mfact: config::MFACT, launched: None }
    }
}

/// A window of our own that a canvas is pushed into.
struct Panel {
    win: Window,
    w: u16,
    h: u16,
    /// The last frame in the server's pixel format, kept for Expose.
    image: Vec<u8>,
    stride: usize,
}

struct Drag {
    win: Window,
    resize: bool,
    /// Pointer position and window geometry when the button went down.
    from: (i32, i32),
    orig: Rect,
}

/// How the server wants pixels of the root visual laid out.
struct PixFmt {
    depth: u8,
    bytes: usize,
    pad: usize,
    msb_first: bool,
    /// (shift, bits) per channel.
    r: (u32, u32),
    g: (u32, u32),
    b: (u32, u32),
}

impl PixFmt {
    fn new(setup: &Setup, screen: &Screen) -> PixFmt {
        let visual = screen.allowed_depths.iter().flat_map(|d| &d.visuals).find(|v| v.visual_id == screen.root_visual);
        let (rm, gm, bm) = visual.map_or((0xff0000, 0x00ff00, 0x0000ff), |v| (v.red_mask, v.green_mask, v.blue_mask));
        let format = setup.pixmap_formats.iter().find(|f| f.depth == screen.root_depth);
        let (bpp, pad) = format.map_or((32, 32), |f| (f.bits_per_pixel, f.scanline_pad));
        let channel = |mask: u32| (mask.trailing_zeros().min(31), mask.count_ones());
        PixFmt {
            depth: screen.root_depth,
            bytes: (bpp as usize / 8).clamp(1, 4),
            pad: (pad as usize / 8).max(1),
            msb_first: setup.image_byte_order == ImageOrder::MSB_FIRST,
            r: channel(rm),
            g: channel(gm),
            b: channel(bm),
        }
    }

    /// 0xRRGGBB to a pixel value of the root visual.
    fn pack(&self, rgb: u32) -> u32 {
        let channel = |v: u32, (shift, bits): (u32, u32)| {
            let v = if bits >= 8 { v << (bits - 8) } else { v >> (8 - bits) };
            v << shift
        };
        channel((rgb >> 16) & 0xff, self.r) | channel((rgb >> 8) & 0xff, self.g) | channel(rgb & 0xff, self.b)
    }

    /// A canvas as ZPixmap data, and the length of one padded row.
    fn encode(&self, c: &Canvas) -> (Vec<u8>, usize) {
        let stride = (c.w * self.bytes).div_ceil(self.pad) * self.pad;
        let mut out = vec![0u8; stride * c.h];
        for y in 0..c.h {
            for x in 0..c.w {
                let px = self.pack(c.px[y * c.w + x]).to_le_bytes();
                let at = y * stride + x * self.bytes;
                for i in 0..self.bytes {
                    out[at + i] = if self.msb_first { px[self.bytes - 1 - i] } else { px[i] };
                }
            }
        }
        (out, stride)
    }
}

/// Layout and window state carried across a restart.
#[derive(Default, Debug, PartialEq)]
struct Saved {
    view: usize,
    scratch_shown: bool,
    bars_hidden: bool,
    focus: Option<Window>,
    tags: Vec<SavedTag>,
    clients: HashMap<Window, SavedClient>,
}

#[derive(Debug, PartialEq)]
struct SavedTag {
    index: usize,
    layout: Layout,
    zoom: bool,
    mfact: f32,
    order: Vec<Window>,
    tree: Tree,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SavedClient {
    tag: usize,
    float: Option<Rect>,
    fullscreen: bool,
    scratch: bool,
}

impl Saved {
    fn parse(text: &str) -> Saved {
        let mut saved = Saved::default();
        for line in text.lines() {
            let mut f = line.split(' ');
            let mut num = || f.next().and_then(|v| v.parse::<i64>().ok());
            match line.split(' ').next() {
                Some("view") => {
                    num();
                    saved.view = num().unwrap_or(0) as usize;
                    saved.scratch_shown = num() == Some(1);
                    saved.bars_hidden = num() == Some(1);
                    saved.focus = num().filter(|w| *w > 0).map(|w| w as Window);
                }
                Some("win") => {
                    num();
                    let (Some(win), Some(tag)) = (num(), num()) else { continue };
                    let flags = num().unwrap_or(0);
                    let r: Vec<i64> = (0..4).filter_map(|_| num()).collect();
                    let float = (flags & 1 != 0 && r.len() == 4)
                        .then(|| Rect::new(r[0] as i32, r[1] as i32, r[2].max(1) as u32, r[3].max(1) as u32));
                    saved.clients.insert(
                        win as Window,
                        SavedClient { tag: tag as usize, float, fullscreen: flags & 2 != 0, scratch: flags & 4 != 0 },
                    );
                }
                Some("tag") => {
                    // tag <index> <layout> <zoom> <mfact> <order,...|-> <tree>
                    let parts: Vec<&str> = line.splitn(7, ' ').collect();
                    if parts.len() < 7 {
                        continue;
                    }
                    let Ok(index) = parts[1].parse() else { continue };
                    saved.tags.push(SavedTag {
                        index,
                        layout: if parts[2] == "m" { Layout::Stack } else { Layout::Splits },
                        zoom: parts[3] == "1",
                        mfact: parts[4].parse().ok().filter(|m: &f32| m.is_finite()).unwrap_or(config::MFACT).clamp(0.1, 0.9),
                        order: parts[5].split(',').filter_map(|w| w.parse().ok()).collect(),
                        tree: Tree::parse(parts[6]),
                    });
                }
                _ => {}
            }
        }
        saved
    }
}

/// X errors about a window that has just gone away are part of life; only a
/// broken connection is a real failure.
fn ok<T>(reply: Result<T, ReplyError>) -> Res<Option<T>> {
    match reply {
        Ok(v) => Ok(Some(v)),
        Err(ReplyError::X11Error(_)) => Ok(None),
        Err(ReplyError::ConnectionError(e)) => Err(e.into()),
    }
}

/// Does a WM_CLASS (already lowercased) match one of the patterns? A trailing
/// `*` in a pattern matches any ending.
fn class_matches(patterns: &[&str], class: &(String, String)) -> bool {
    patterns.iter().any(|p| {
        let p = p.to_ascii_lowercase();
        [&class.0, &class.1].into_iter().any(|c| match p.strip_suffix('*') {
            Some(prefix) => c.starts_with(prefix),
            None => *c == p,
        })
    })
}

/// The shell line for a `Cmd`: run the first candidate whose program exists.
fn spawn_script(cmd: Cmd) -> String {
    let mut script = String::new();
    for candidate in cmd {
        let program = candidate.split_whitespace().next().unwrap_or_default();
        let _ = writeln!(script, "command -v \"{program}\" >/dev/null 2>&1 && exec {candidate}");
    }
    script
}

/// `sh -c "(...) &"`: sh backgrounds the command and exits at once, so the
/// program is reparented to init. No zombies to reap, and it outlives a restart.
fn spawn(cmd: Cmd) {
    let _ = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("({}) &", spawn_script(cmd)))
        .stdin(Stdio::null())
        .process_group(0)
        .status();
}

/// Our own pointer: a black arrow with a white rim, drawn here so it looks the
/// same whatever cursor themes are installed.
fn arrow_cursor(conn: &RustConnection, root: Window, size: u16) -> Res<Cursor> {
    let (body, outline) = crate::icons::pointer(size.into());
    let mut bitmaps = [0u32; 2];
    for (slot, bits) in bitmaps.iter_mut().zip([&body, &outline]) {
        let pixmap = conn.generate_id()?;
        conn.create_pixmap(1, pixmap, root, size, size)?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, pixmap, &CreateGCAux::new().foreground(0))?;
        conn.poly_fill_rectangle(pixmap, gc, &[Rectangle { x: 0, y: 0, width: size, height: size }])?;
        conn.change_gc(gc, &ChangeGCAux::new().foreground(1))?;
        let set: Vec<Rectangle> = bits
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .map(|(i, _)| Rectangle { x: (i % size as usize) as i16, y: (i / size as usize) as i16, width: 1, height: 1 })
            .collect();
        for chunk in set.chunks(1024) {
            conn.poly_fill_rectangle(pixmap, gc, chunk)?;
        }
        conn.free_gc(gc)?;
        *slot = pixmap;
    }
    let cursor = conn.generate_id()?;
    let hot = (size / 16).max(1);
    // Black where the body bitmap is set, white elsewhere inside the outline.
    conn.create_cursor(cursor, bitmaps[0], bitmaps[1], 0, 0, 0, 0xffff, 0xffff, 0xffff, hot, hot)?;
    conn.free_pixmap(bitmaps[0])?;
    conn.free_pixmap(bitmaps[1])?;
    Ok(cursor)
}

fn create_panel(conn: &RustConnection, root: Window, r: Rect, background: u32) -> Res<Panel> {
    let win = conn.generate_id()?;
    let aux = CreateWindowAux::new()
        .override_redirect(1)
        .background_pixel(background)
        .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW);
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        win,
        root,
        r.x as i16,
        r.y as i16,
        r.w.max(1) as u16,
        r.h.max(1) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        COPY_FROM_PARENT,
        &aux,
    )?;
    Ok(Panel { win, w: r.w.max(1) as u16, h: r.h.max(1) as u16, image: Vec::new(), stride: 0 })
}

/// Send a panel's stored frame to its window, in as many requests as needed.
fn blit(conn: &RustConnection, depth: u8, gc: Gcontext, p: &Panel) -> Res<()> {
    if p.stride == 0 || p.image.is_empty() {
        return Ok(());
    }
    let rows = (conn.maximum_request_bytes().saturating_sub(64) / p.stride).max(1);
    for (i, chunk) in p.image.chunks(rows * p.stride).enumerate() {
        let height = (chunk.len() / p.stride) as u16;
        conn.put_image(ImageFormat::Z_PIXMAP, p.win, gc, p.w, height, 0, (i * rows) as i16, 0, depth, chunk)?;
    }
    Ok(())
}

pub struct Wm {
    conn: RustConnection,
    root: Window,
    screen: Rect,
    fmt: PixFmt,
    atoms: Atoms,
    gc: Gcontext,
    /// The EWMH "supporting WM check" window; also where the status thread pokes us.
    check: Window,
    scale: f32,
    fonts: Fonts,

    keys: Vec<(Keycode, u16, Action)>,
    clients: Vec<Client>,
    tags: Vec<Tag>,
    view: usize,
    focused: Option<Window>,
    /// Every client, most recently focused first.
    history: Vec<Window>,
    scratch_shown: bool,
    bars: bool,

    top: Panel,
    bottom: Panel,
    help: Option<Panel>,
    /// The pop-up for the status item under the pointer.
    tip: Option<(Panel, config::Item)>,
    hits: Vec<(i32, i32, Hit)>,
    /// Stacking order as last applied, bottom to top.
    stacking: Vec<Window>,
    dirty: bool,

    status: Arc<Mutex<Status>>,
    shown_status: Status,
    refresh: Sender<()>,
    kbd_layouts: Vec<String>,
    kbd_group: usize,

    /// Events read while waiting for a reply, to be handled in order.
    pending: VecDeque<Event>,
    pending_split: Option<(Dir, Instant)>,
    pending_scratch: Option<Instant>,
    quit_armed: Option<Instant>,
    notice: Option<(String, Instant)>,
    drag: Option<Drag>,
    /// True while adopting existing windows at startup.
    starting: bool,
    time: Timestamp,
    exit: Option<bool>,
}

impl Wm {
    pub fn new() -> Res<Self> {
        let (conn, screen_num) = x11rb::connect(None)?;
        let setup = conn.setup();
        let s = &setup.roots[screen_num];
        let root = s.root;
        let screen = Rect::new(0, 0, s.width_in_pixels.into(), s.height_in_pixels.into());
        let fmt = PixFmt::new(setup, s);

        // Only one client may select SubstructureRedirect on root: that is what makes us the WM.
        let mask = EventMask::SUBSTRUCTURE_REDIRECT
            | EventMask::SUBSTRUCTURE_NOTIFY
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE;
        conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask))?
            .check()
            .map_err(|_| "another window manager is already running")?;

        let atoms = Atoms::new(&conn)?.reply()?;
        let db = x11rb::resource_manager::new_from_default(&conn)?;
        let dpi = db.get_string("Xft.dpi", "").and_then(|v| v.trim().parse::<f32>().ok()).filter(|d| *d > 0.0);
        let scale = config::SCALE.unwrap_or(dpi.unwrap_or(96.0) / 96.0).clamp(0.5, 4.0);

        // Without this the pointer over the root and the bars is the X server's bare cross.
        let cursor = arrow_cursor(&conn, root, (24.0 * scale).round() as u16)?;
        conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().cursor(cursor))?;

        let gc = conn.generate_id()?;
        conn.create_gc(gc, root, &CreateGCAux::new().graphics_exposures(0))?;
        let check = conn.generate_id()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            check,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1),
        )?;

        let bar_h = (config::BAR_HEIGHT as f32 * scale).round() as u32;
        let bg = fmt.pack(config::THEME.bg);
        let top = create_panel(&conn, root, Rect::new(0, 0, screen.w, bar_h), bg)?;
        let bottom = create_panel(&conn, root, Rect::new(0, screen.h as i32 - bar_h as i32, screen.w, bar_h), bg)?;

        let (refresh, _) = mpsc::channel();
        let mut wm = Wm {
            conn,
            root,
            screen,
            fmt,
            atoms,
            gc,
            check,
            scale,
            fonts: Fonts::load(config::FONT, config::FONT_SIZE * scale),
            keys: Vec::new(),
            clients: Vec::new(),
            tags: (0..config::NTAGS.max(1)).map(|_| Tag::new()).collect(),
            view: 0,
            focused: None,
            history: Vec::new(),
            scratch_shown: false,
            bars: true,
            top,
            bottom,
            help: None,
            tip: None,
            hits: Vec::new(),
            stacking: Vec::new(),
            dirty: true,
            status: Arc::new(Mutex::new(Status::default())),
            shown_status: Status::default(),
            refresh,
            kbd_layouts: Vec::new(),
            kbd_group: 0,
            pending: VecDeque::new(),
            pending_split: None,
            pending_scratch: None,
            quit_armed: None,
            notice: None,
            drag: None,
            starting: true,
            time: CURRENT_TIME,
            exit: None,
        };
        wm.announce()?;
        wm.paint_root()?;
        wm.grab_keys()?;
        wm.grab_buttons()?;
        wm.watch_keyboard_layout()?;
        wm.start_status();
        wm.adopt()?;
        Ok(wm)
    }

    /// Returns Ok(true) if the caller should re-exec.
    pub fn run(&mut self) -> Res<bool> {
        loop {
            if let Some(restart) = self.exit {
                if restart {
                    self.save_state()?;
                }
                // Wait for the server to act on everything we sent. A plain flush is
                // not enough: a server that sees our last request and the hang-up
                // together drops the client without reading the request.
                self.conn.sync()?;
                return Ok(restart);
            }
            let event = match self.pending.pop_front() {
                Some(event) => event,
                None => match self.conn.poll_for_event()? {
                    Some(event) => event,
                    None => {
                        // Nothing left to react to: bring the bars up to date, then sleep.
                        if self.dirty {
                            self.render()?;
                        }
                        self.conn.flush()?;
                        self.conn.wait_for_event()?
                    }
                },
            };
            // A bug in one handler should cost one event, not the whole session.
            match catch_unwind(AssertUnwindSafe(|| self.handle(event))) {
                Ok(result) => result?,
                Err(_) => eprintln!("vwm: recovered from an internal error"),
            }
        }
    }

    fn handle(&mut self, event: Event) -> Res<()> {
        match event {
            Event::MapRequest(e) => self.manage(e.window, None)?,
            Event::UnmapNotify(e) => self.unmanage(e.window, false)?,
            Event::DestroyNotify(e) => self.unmanage(e.window, true)?,
            Event::ConfigureRequest(e) => self.configure_request(e)?,
            Event::ConfigureNotify(e) if e.window == self.root => self.screen_changed(e.width.into(), e.height.into())?,
            Event::EnterNotify(e) => {
                self.time = e.time;
                let wanted = config::FOCUS_FOLLOWS_MOUSE
                    && e.mode == NotifyMode::NORMAL
                    && e.detail != NotifyDetail::INFERIOR
                    && self.drag.is_none()
                    && self.focused != Some(e.event)
                    && self.index(e.event).is_some();
                if wanted {
                    self.focus(Some(e.event))?;
                    self.restack()?;
                }
            }
            Event::FocusIn(e) => {
                // A client that grabs the focus for itself does not get to keep it.
                if let Some(f) = self.focused {
                    if e.event != f && e.mode == NotifyMode::NORMAL && self.index(e.event).is_some() {
                        self.give_input(f)?;
                    }
                }
            }
            Event::KeyPress(e) => self.key_press(e)?,
            Event::ButtonPress(e) => self.button_press(e)?,
            Event::ButtonRelease(e) => self.button_release(e)?,
            Event::MotionNotify(e) if e.event == self.top.win => self.hover(e.event_x.into())?,
            Event::MotionNotify(e) => self.motion(e)?,
            Event::LeaveNotify(e) if e.event == self.top.win => self.close_tip()?,
            Event::MappingNotify(_) => self.grab_keys()?,
            Event::PropertyNotify(e) => self.property(e)?,
            Event::ClientMessage(e) => self.client_message(e)?,
            Event::Expose(e) if e.count == 0 => {
                let panels = [Some(&self.top), Some(&self.bottom), self.help.as_ref(), self.tip.as_ref().map(|t| &t.0)];
                if let Some(p) = panels.into_iter().flatten().find(|p| p.win == e.window) {
                    blit(&self.conn, self.fmt.depth, self.gc, p)?;
                }
            }
            Event::XkbStateNotify(e) => {
                self.kbd_group = u8::from(e.group) as usize;
                self.dirty = true;
            }
            // Errors here are races with windows that died under us (BadWindow etc).
            _ => {}
        }
        Ok(())
    }

    // ---- setup -------------------------------------------------------------

    /// Tell clients which window manager this is and what it supports (EWMH).
    fn announce(&self) -> Res<()> {
        let a = &self.atoms;
        let replace = PropMode::REPLACE;
        self.conn.change_property32(replace, self.check, a._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW, &[self.check])?;
        self.conn.change_property8(replace, self.check, a._NET_WM_NAME, a.UTF8_STRING, b"vwm")?;
        self.conn.change_property32(replace, self.root, a._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW, &[self.check])?;
        let supported = [
            a._NET_SUPPORTED,
            a._NET_SUPPORTING_WM_CHECK,
            a._NET_WM_NAME,
            a._NET_ACTIVE_WINDOW,
            a._NET_CLIENT_LIST,
            a._NET_NUMBER_OF_DESKTOPS,
            a._NET_CURRENT_DESKTOP,
            a._NET_WM_DESKTOP,
            a._NET_WM_STATE,
            a._NET_WM_STATE_FULLSCREEN,
            a._NET_WM_WINDOW_TYPE,
            a._NET_WM_WINDOW_TYPE_DIALOG,
            a._NET_WM_ICON,
        ];
        self.conn.change_property32(replace, self.root, a._NET_SUPPORTED, AtomEnum::ATOM, &supported)?;
        self.conn.change_property32(replace, self.root, a._NET_NUMBER_OF_DESKTOPS, AtomEnum::CARDINAL, &[self.tags.len() as u32])?;
        self.conn.change_property32(replace, self.root, a._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL, &[self.view as u32])?;
        Ok(())
    }

    /// Give the root window the theme background, unless a wallpaper is set.
    fn paint_root(&self) -> Res<()> {
        if !config::PAINT_ROOT {
            return Ok(());
        }
        let wallpaper = ok(self.conn.get_property(false, self.root, self.atoms._XROOTPMAP_ID, AtomEnum::ANY, 0, 1)?.reply())?;
        if wallpaper.is_some_and(|p| p.value_len > 0) {
            return Ok(());
        }
        let aux = ChangeWindowAttributesAux::new().background_pixel(self.fmt.pack(config::THEME.bg));
        self.conn.change_window_attributes(self.root, &aux)?;
        self.conn.clear_area(false, self.root, 0, 0, 0, 0)?;
        Ok(())
    }

    fn grab_keys(&mut self) -> Res<()> {
        let (min, max) = (self.conn.setup().min_keycode, self.conn.setup().max_keycode);
        let map = self.conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        let per = (map.keysyms_per_keycode as usize).max(1);
        // Which keys produce `sym` at the base level of layout 1 (column 0) or 2 (column 2).
        let codes = |sym: u32, column: usize| -> Vec<Keycode> {
            map.keysyms
                .chunks(per)
                .enumerate()
                .filter(|(_, syms)| syms.get(column) == Some(&sym))
                .map(|(i, _)| min + i as u8)
                .collect()
        };

        self.conn.ungrab_key(Grab::ANY, self.root, ModMask::ANY)?;
        self.keys.clear();
        for k in config::keys() {
            // With a non-Latin first layout the letters live in the second one.
            let mut found = codes(k.sym, 0);
            if found.is_empty() {
                found = codes(k.sym, 2);
            }
            for code in found {
                // Grab every Caps/NumLock combination so bindings work with locks on.
                for locks in [0, CAPSLOCK, NUMLOCK, CAPSLOCK | NUMLOCK] {
                    let mods = ModMask::from(k.mods | locks);
                    self.conn.grab_key(true, self.root, mods, code, GrabMode::ASYNC, GrabMode::ASYNC)?;
                }
                self.keys.push((code, k.mods, k.action));
            }
        }
        Ok(())
    }

    /// Mod + left/right button anywhere: move and resize windows with the mouse.
    fn grab_buttons(&self) -> Res<()> {
        let events = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON_MOTION;
        for button in [ButtonIndex::M1, ButtonIndex::M3] {
            for locks in [0, CAPSLOCK, NUMLOCK, CAPSLOCK | NUMLOCK] {
                let mods = ModMask::from(config::MOD | locks);
                self.conn.grab_button(false, self.root, events, GrabMode::ASYNC, GrabMode::ASYNC, NONE, NONE, button, mods)?;
            }
        }
        Ok(())
    }

    /// Ask XKB to tell us when the active keyboard layout changes.
    fn watch_keyboard_layout(&mut self) -> Res<()> {
        self.load_keyboard_layouts()?;
        let Ok(cookie) = self.conn.xkb_use_extension(1, 0) else { return Ok(()) };
        if !ok(cookie.reply())?.is_some_and(|r| r.supported) {
            return Ok(());
        }
        let core = u16::from(xkb::ID::USE_CORE_KBD);
        let group_only = xkb::SelectEventsAuxStateNotify {
            affect_state: xkb::StatePart::GROUP_STATE,
            state_details: xkb::StatePart::GROUP_STATE,
        };
        self.conn.xkb_select_events(
            core,
            xkb::EventType::from(0u16),
            xkb::EventType::from(0u16),
            xkb::MapPart::from(0u16),
            xkb::MapPart::from(0u16),
            &xkb::SelectEventsAux::new().state_notify(group_only),
        )?;
        if let Some(state) = ok(self.conn.xkb_get_state(core)?.reply())? {
            self.kbd_group = u8::from(state.group) as usize;
        }
        Ok(())
    }

    /// Layout names ("us,de") live in a root property that setxkbmap maintains.
    fn load_keyboard_layouts(&mut self) -> Res<()> {
        let prop = self.conn.get_property(false, self.root, self.atoms._XKB_RULES_NAMES, AtomEnum::STRING, 0, 1024)?;
        self.kbd_layouts = ok(prop.reply())?
            .and_then(|p| {
                let text = String::from_utf8_lossy(&p.value).into_owned();
                // rules, model, layouts, variants, options
                text.split('\0').nth(2).map(|l| l.split(',').map(|n| n.trim().to_uppercase()).collect())
            })
            .unwrap_or_default();
        self.kbd_layouts.retain(|n| !n.is_empty());
        self.dirty = true;
        Ok(())
    }

    /// The status thread has its own X connection, used only to send us a
    /// client message when there is something new to show.
    fn start_status(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.refresh = tx;
        let shared = Arc::clone(&self.status);
        let (target, tick) = (self.check, self.atoms._VWM_TICK);
        std::thread::spawn(move || {
            let Ok((conn, _)) = x11rb::connect(None) else { return };
            status::run(shared, rx, || {
                let event = ClientMessageEvent::new(32, target, tick, [0u32; 5]);
                let _ = conn.send_event(false, target, EventMask::NO_EVENT, event);
                let _ = conn.flush();
            });
        });
    }

    /// Adopt windows that already exist: at startup under a running X, or
    /// after a restart, in which case the saved layout is put back.
    fn adopt(&mut self) -> Res<()> {
        let prop = self.conn.get_property(true, self.root, self.atoms._VWM_STATE, AtomEnum::STRING, 0, 1 << 16)?;
        let saved = ok(prop.reply())?.map(|p| Saved::parse(&String::from_utf8_lossy(&p.value))).unwrap_or_default();

        self.view = saved.view.min(self.tags.len() - 1);
        self.scratch_shown = saved.scratch_shown;
        self.bars = !saved.bars_hidden;
        for t in saved.tags {
            if let Some(tag) = self.tags.get_mut(t.index) {
                *tag = Tag { tree: t.tree, order: t.order, layout: t.layout, zoom: t.zoom, mfact: t.mfact, launched: None };
            }
        }

        let existing = self.conn.query_tree(self.root)?.reply()?.children;
        for win in existing {
            let attrs = ok(self.conn.get_window_attributes(win)?.reply())?;
            if attrs.is_some_and(|a| a.map_state == MapState::VIEWABLE && !a.override_redirect) {
                self.manage(win, saved.clients.get(&win).copied())?;
            }
        }

        // The saved layout may name windows that closed while we were away.
        for i in 0..self.tags.len() {
            let live: Vec<Window> = self.clients.iter().filter(|c| c.tag == i && c.float.is_none()).map(|c| c.win).collect();
            self.tags[i].tree.retain(|w| live.contains(&w));
            self.tags[i].order.retain(|w| live.contains(w));
        }

        self.starting = false;
        self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL, &[self.view as u32])?;
        if self.bars {
            self.conn.map_window(self.top.win)?;
            if config::BOTTOM_BAR {
                self.conn.map_window(self.bottom.win)?;
            }
        }
        self.arrange()?;
        match saved.focus.filter(|w| self.index(*w).is_some_and(|i| self.shown(&self.clients[i]))) {
            Some(w) => {
                self.focus(Some(w))?;
                self.restack()?;
            }
            None => self.focus_top()?,
        }
        if self.clients.is_empty() {
            self.launch_pinned(self.view);
        }
        Ok(())
    }

    // ---- small helpers -----------------------------------------------------

    fn px(&self, v: u32) -> u32 {
        (v as f32 * self.scale).round() as u32
    }

    fn bar_height(&self) -> u32 {
        self.px(config::BAR_HEIGHT)
    }

    fn index(&self, win: Window) -> Option<usize> {
        self.clients.iter().position(|c| c.win == win)
    }

    fn client(&self, win: Window) -> Option<&Client> {
        self.clients.iter().find(|c| c.win == win)
    }

    /// Belongs on screen right now (though zoom may still hide it).
    fn shown(&self, c: &Client) -> bool {
        if c.scratch {
            self.scratch_shown
        } else {
            c.tag == self.view
        }
    }

    /// Actually visible: shown, and not parked off-screen.
    fn on_screen(&self, c: &Client) -> bool {
        self.shown(c) && c.rect.right() > 0
    }

    /// The screen minus the bars.
    fn work_area(&self) -> Rect {
        let mut r = self.screen;
        if self.bars {
            let h = self.bar_height();
            let taken = if config::BOTTOM_BAR { 2 * h } else { h };
            r.y += h as i32;
            r.h = r.h.saturating_sub(taken).max(1);
        }
        r
    }

    fn scratch_rect(&self) -> Rect {
        let a = self.work_area();
        let w = ((a.w as f32 * config::SCRATCHPAD_SIZE.0) as u32).clamp(1, a.w);
        let h = ((a.h as f32 * config::SCRATCHPAD_SIZE.1) as u32).clamp(1, a.h);
        Rect::new(a.x + (a.w - w) as i32 / 2, a.y + self.px(config::GAP) as i32, w, h)
    }

    /// A sane place for a floating window: its own position if that is on
    /// screen, otherwise centred over its parent or the work area.
    fn float_rect(&self, want: Rect, parent: Option<Rect>, keep_position: bool) -> Rect {
        let area = self.work_area();
        let (w, h) = (want.w.min(area.w), want.h.min(area.h));
        let (x, y) = if keep_position && area.contains(want.x, want.y) {
            (want.x, want.y)
        } else {
            let host = parent.filter(|p| p.right() > 0).unwrap_or(area);
            (host.x + (host.w as i32 - w as i32) / 2, host.y + (host.h as i32 - h as i32) / 2)
        };
        let x = x.clamp(area.x, (area.right() - w as i32).max(area.x));
        let y = y.clamp(area.y, (area.bottom() - h as i32).max(area.y));
        Rect::new(x, y, w, h)
    }

    fn pin_for(tag: usize) -> Option<&'static config::Pin> {
        config::PINS.iter().find(|p| p.tag == tag)
    }

    fn occupied(&self, tag: usize) -> bool {
        self.clients.iter().any(|c| c.tag == tag && !c.scratch)
    }

    fn launch_pinned(&mut self, tag: usize) {
        if !config::LAUNCH_PINNED || self.occupied(tag) {
            return;
        }
        let Some(pin) = Self::pin_for(tag) else { return };
        // A browser can take seconds to show up: do not start a second one meanwhile.
        if self.tags[tag].launched.is_some_and(|t| t.elapsed() < Duration::from_secs(8)) {
            return;
        }
        self.tags[tag].launched = Some(Instant::now());
        spawn(pin.cmd);
    }

    fn say(&mut self, text: &str) {
        self.notice = Some((text.to_owned(), Instant::now()));
        self.dirty = true;
    }

    // ---- clients -----------------------------------------------------------

    /// Add a tiled window to a tag's layout: split `at` (or the last window),
    /// along `how` or, by default, along the longer side.
    fn attach(&mut self, win: Window, tag: usize, at: Option<Window>, how: Option<(Axis, bool)>) {
        let area = self.work_area();
        let t = &mut self.tags[tag];
        let (axis, before) = how.unwrap_or_else(|| {
            let leaves = t.tree.leaves();
            let target = at.filter(|a| leaves.contains(a)).or(leaves.last().copied());
            let rect = t.tree.rects(area).into_iter().find(|(w, _)| Some(*w) == target).map_or(area, |(_, r)| r);
            (Axis::auto(rect), false)
        });
        t.tree.insert(win, at, axis, before);
        if !t.order.contains(&win) {
            t.order.insert(0, win); // master/stack: the newest window is the master
        }
    }

    fn detach(&mut self, win: Window, tag: usize) {
        self.tags[tag].tree.remove(win);
        self.tags[tag].order.retain(|w| *w != win);
    }

    /// The tiled window on `tag` that was focused most recently.
    fn recent_tiled(&self, tag: usize) -> Option<Window> {
        let leaves = self.tags[tag].tree.leaves();
        self.history.iter().copied().find(|w| leaves.contains(w))
    }

    fn manage(&mut self, win: Window, saved: Option<SavedClient>) -> Res<()> {
        if self.index(win).is_some() {
            return Ok(());
        }
        match ok(self.conn.get_window_attributes(win)?.reply())? {
            Some(a) if !a.override_redirect => {}
            _ => return Ok(()), // popup/menu, or already gone
        }

        // Ask everything at once, then read the answers.
        let a = &self.atoms;
        let geometry = self.conn.get_geometry(win)?;
        let class = WmClass::get(&self.conn, win)?;
        let hints = WmHints::get(&self.conn, win)?;
        let size = WmSizeHints::get_normal_hints(&self.conn, win)?;
        let transient = self.conn.get_property(false, win, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, 0, 1)?;
        let kinds = self.conn.get_property(false, win, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, 0, 32)?;
        let states = self.conn.get_property(false, win, a._NET_WM_STATE, AtomEnum::ATOM, 0, 32)?;
        let protocols = self.conn.get_property(false, win, a.WM_PROTOCOLS, AtomEnum::ATOM, 0, 32)?;

        let Some(geometry) = ok(geometry.reply())? else { return Ok(()) };
        let class = ok(class.reply())?.flatten().map_or_else(Default::default, |c| {
            let lower = |b: &[u8]| String::from_utf8_lossy(b).to_lowercase();
            (lower(c.instance()), lower(c.class()))
        });
        let hints = ok(hints.reply())?.flatten();
        let size = ok(size.reply())?.flatten();
        let atoms_of = |p: Option<GetPropertyReply>| -> Vec<Atom> {
            p.and_then(|p| p.value32().map(|v| v.collect())).unwrap_or_default()
        };
        let parent = atoms_of(ok(transient.reply())?).first().copied().filter(|w| *w != NONE && *w != win);
        let kinds = atoms_of(ok(kinds.reply())?);
        let states = atoms_of(ok(states.reply())?);
        let protocols = atoms_of(ok(protocols.reply())?);

        // Panels and desktop windows look after themselves.
        if kinds.contains(&a._NET_WM_WINDOW_TYPE_DOCK) || kinds.contains(&a._NET_WM_WINDOW_TYPE_DESKTOP) {
            self.conn.map_window(win)?;
            return Ok(());
        }

        let dialog = [a._NET_WM_WINDOW_TYPE_DIALOG, a._NET_WM_WINDOW_TYPE_UTILITY, a._NET_WM_WINDOW_TYPE_SPLASH, a._NET_WM_WINDOW_TYPE_TOOLBAR]
            .iter()
            .any(|k| kinds.contains(k));
        let fixed = size.as_ref().is_some_and(|s| s.min_size.is_some() && s.min_size == s.max_size);
        let floats = dialog || fixed || parent.is_some() || class_matches(config::FLOATING, &class);
        let parent = parent.and_then(|p| self.client(p)).map(|p| (p.tag, p.rect));

        let border = self.px(config::BORDER);
        let wanted = Rect::new(
            geometry.x.into(),
            geometry.y.into(),
            u32::from(geometry.width) + 2 * border,
            u32::from(geometry.height) + 2 * border,
        );
        let positioned = size.as_ref().is_some_and(|s| s.position.is_some());

        let pin = config::PINS.iter().find(|p| p.send && class_matches(p.classes, &class));
        let scratch_pending = self.pending_scratch.is_some_and(|t| t.elapsed() < Duration::from_secs(10));
        let (tag, float, fullscreen, scratch) = match saved {
            Some(s) => (s.tag.min(self.tags.len() - 1), s.float, s.fullscreen, s.scratch),
            None if scratch_pending && !floats && !self.starting => {
                self.pending_scratch = None;
                (self.view, Some(self.scratch_rect()), false, true)
            }
            None => {
                let tag = match (parent, pin) {
                    (Some((tag, _)), _) => tag,
                    (None, Some(pin)) if !floats => pin.tag.min(self.tags.len() - 1),
                    _ => self.view,
                };
                let float = floats.then(|| self.float_rect(wanted, parent.map(|p| p.1), positioned));
                (tag, float, states.contains(&a._NET_WM_STATE_FULLSCREEN), false)
            }
        };

        let events = EventMask::ENTER_WINDOW | EventMask::FOCUS_CHANGE | EventMask::PROPERTY_CHANGE;
        self.conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().event_mask(events))?;
        // ICCCM: 1 = NormalState, no icon window.
        self.conn.change_property32(PropMode::REPLACE, win, a.WM_STATE, a.WM_STATE, &[1, NONE])?;
        self.conn.change_property32(PropMode::REPLACE, win, a._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[tag as u32])?;

        let (take_focus, delete) = (protocols.contains(&a.WM_TAKE_FOCUS), protocols.contains(&a.WM_DELETE_WINDOW));
        let title = self.read_title(win)?;
        let glyph = self.read_glyph(win, &class)?;
        self.clients.push(Client {
            win,
            tag,
            // Until the layout says otherwise, the size it already has.
            rect: float.unwrap_or(wanted),
            placed: None,
            float,
            fullscreen,
            scratch,
            urgent: false,
            no_input: hints.as_ref().is_some_and(|h| h.input == Some(false)),
            take_focus,
            delete,
            title,
            class,
            glyph,
        });
        self.history.push(win);

        if float.is_none() {
            // An explicit "open to the right / below" applies to the next tiled window.
            let how = self
                .pending_split
                .take()
                .filter(|(_, t)| t.elapsed() < Duration::from_secs(5))
                .map(|(dir, _)| (dir.axis(), !dir.forward()));
            let at = self.focused.filter(|f| self.tags[tag].tree.contains(*f)).or_else(|| self.recent_tiled(tag));
            self.attach(win, tag, at, how);
            // A new tiled window should be seen: nothing on its tag stays fullscreen.
            if !self.starting {
                let covering: Vec<Window> = self.clients.iter().filter(|c| c.tag == tag && c.fullscreen && c.win != win).map(|c| c.win).collect();
                for w in covering {
                    self.set_fullscreen(w, false)?;
                }
            }
        }
        self.conn.map_window(win)?;
        self.publish_clients()?;

        if self.starting {
            return Ok(());
        }
        // The view follows a window that was sent to its pinned tag.
        if !scratch && tag != self.view && pin.is_some() && parent.is_none() && float.is_none() {
            self.set_view(tag)?;
        }
        self.arrange()?;
        if self.index(win).is_some_and(|i| self.shown(&self.clients[i])) {
            self.focus(Some(win))?;
            if self.tags[self.view].zoom {
                self.arrange()?;
            }
            self.restack()?;
            self.warp(win)?;
        }
        Ok(())
    }

    fn unmanage(&mut self, win: Window, destroyed: bool) -> Res<()> {
        let Some(i) = self.index(win) else { return Ok(()) };
        let c = self.clients.remove(i);
        self.detach(win, c.tag);
        self.history.retain(|w| *w != win);
        if self.drag.as_ref().is_some_and(|d| d.win == win) {
            self.drag = None;
        }
        if !destroyed {
            // Withdrawn: 0 = WithdrawnState. The window may be gone already; that is fine.
            self.conn.change_property32(PropMode::REPLACE, win, self.atoms.WM_STATE, self.atoms.WM_STATE, &[0, NONE])?;
        }
        self.publish_clients()?;
        if self.focused == Some(win) {
            self.focused = None;
            self.focus_top()?;
        }
        self.arrange()
    }

    fn publish_clients(&self) -> Res<()> {
        let wins: Vec<Window> = self.clients.iter().map(|c| c.win).collect();
        self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms._NET_CLIENT_LIST, AtomEnum::WINDOW, &wins)?;
        Ok(())
    }

    fn read_title(&self, win: Window) -> Res<String> {
        let a = &self.atoms;
        let modern = ok(self.conn.get_property(false, win, a._NET_WM_NAME, a.UTF8_STRING, 0, 1024)?.reply())?;
        if let Some(p) = modern.filter(|p| !p.value.is_empty()) {
            return Ok(String::from_utf8_lossy(&p.value).into_owned());
        }
        let old = ok(self.conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1024)?.reply())?;
        Ok(old.map_or_else(String::new, |p| {
            if p.type_ == Atom::from(AtomEnum::STRING) {
                p.value.iter().map(|b| *b as char).collect() // Latin-1
            } else {
                String::from_utf8_lossy(&p.value).into_owned()
            }
        }))
    }

    /// What represents this window on its tag: a built-in icon by class, the
    /// application's own icon, or a generic window.
    fn read_glyph(&self, win: Window, class: &(String, String)) -> Res<Glyph> {
        if let Some((_, icon)) = config::ICONS.iter().find(|(patterns, _)| class_matches(patterns, class)) {
            return Ok(Glyph::Icon(*icon));
        }
        let prop = self.conn.get_property(false, win, self.atoms._NET_WM_ICON, AtomEnum::CARDINAL, 0, 1 << 21)?;
        let image = ok(prop.reply())?
            .and_then(|p| p.value32().map(|v| v.collect::<Vec<u32>>()))
            .and_then(|data| Argb::from_net_wm_icon(&data, bar::icon_size(self.scale)));
        Ok(image.map_or(Glyph::Icon(Icon::Window), |i| Glyph::App(Rc::new(i))))
    }

    // ---- geometry ----------------------------------------------------------

    fn place(&mut self, i: usize, rect: Rect, border: u32) -> Res<()> {
        let c = &mut self.clients[i];
        c.rect = rect;
        if c.placed == Some((rect, border)) {
            return Ok(());
        }
        c.placed = Some((rect, border));
        let aux = ConfigureWindowAux::new()
            .x(rect.x)
            .y(rect.y)
            .width(rect.w.saturating_sub(2 * border).max(1))
            .height(rect.h.saturating_sub(2 * border).max(1))
            .border_width(border);
        self.conn.configure_window(c.win, &aux)?;
        Ok(())
    }

    /// Apply the layout to the windows in view and park the rest off-screen.
    /// (Parking instead of unmapping: an UnmapNotify then always means "the
    /// client withdrew its window".)
    pub fn arrange(&mut self) -> Res<()> {
        let area = self.work_area();
        let half = self.px(config::GAP) / 2;
        let border = self.px(config::BORDER);
        let inner = area.shrink(half);

        let tag = &self.tags[self.view];
        let mut slots: HashMap<Window, Rect> = HashMap::new();
        if tag.zoom {
            if let Some(front) = self.recent_tiled(self.view).or(tag.tree.leaves().first().copied()) {
                slots.insert(front, inner.shrink(half));
            }
        } else if tag.layout == Layout::Stack {
            let rects = layout::stack(inner, tag.order.len(), tag.mfact, config::NMASTER);
            slots.extend(tag.order.iter().copied().zip(rects.into_iter().map(|r| r.shrink(half))));
        } else {
            slots.extend(tag.tree.rects(inner).into_iter().map(|(w, r)| (w, r.shrink(half))));
        }

        let parked = -2 * self.screen.w as i32;
        for i in 0..self.clients.len() {
            let c = &self.clients[i];
            let hidden = (Rect { x: parked, ..c.rect }, border);
            let (rect, b) = if !self.shown(c) {
                hidden
            } else if c.fullscreen {
                (self.screen, 0)
            } else if let Some(r) = c.float {
                (r, border)
            } else {
                slots.get(&c.win).map_or(hidden, |r| (*r, border))
            };
            self.place(i, rect, b)?;
        }
        self.restack()?;
        self.dirty = true;
        self.drop_enters()
    }

    /// Windows moving under a resting pointer generate EnterNotify. Those are
    /// our own doing and must not steal the focus.
    fn drop_enters(&mut self) -> Res<()> {
        self.conn.sync()?;
        while let Some(event) = self.conn.poll_for_event()? {
            if !matches!(event, Event::EnterNotify(_)) {
                self.pending.push_back(event);
            }
        }
        Ok(())
    }

    /// Bottom to top: tiled windows, the bars, fullscreen, floating (most
    /// recently focused last), the cheat sheet. Anything we do not manage
    /// (menus, tooltips, a launcher) stays above all of it.
    fn restack(&mut self) -> Res<()> {
        let shown: Vec<&Client> = self.clients.iter().filter(|c| self.shown(c)).collect();
        let mut order: Vec<Window> = shown.iter().filter(|c| c.float.is_none() && !c.fullscreen).map(|c| c.win).collect();
        if self.bars {
            order.push(self.top.win);
            if config::BOTTOM_BAR {
                order.push(self.bottom.win);
            }
        }
        order.extend(shown.iter().filter(|c| c.fullscreen).map(|c| c.win));
        for w in self.history.iter().rev() {
            if shown.iter().any(|c| c.win == *w && c.float.is_some() && !c.fullscreen) {
                order.push(*w);
            }
        }
        order.extend(self.help.as_ref().map(|h| h.win));
        if order == self.stacking {
            return Ok(());
        }
        let mut below: Option<Window> = None;
        for w in &order {
            let aux = match below {
                None => ConfigureWindowAux::new().stack_mode(StackMode::BELOW),
                Some(b) => ConfigureWindowAux::new().sibling(b).stack_mode(StackMode::ABOVE),
            };
            self.conn.configure_window(*w, &aux)?;
            below = Some(*w);
        }
        self.stacking = order;
        Ok(())
    }

    fn screen_changed(&mut self, w: u32, h: u32) -> Res<()> {
        if (w, h) == (self.screen.w, self.screen.h) {
            return Ok(());
        }
        self.screen = Rect::new(0, 0, w, h);
        let bar_h = self.bar_height();
        for (panel, y) in [(&mut self.top, 0), (&mut self.bottom, h as i32 - bar_h as i32)] {
            (panel.w, panel.h) = (w.max(1) as u16, bar_h.max(1) as u16);
            panel.image.clear();
            let aux = ConfigureWindowAux::new().x(0).y(y).width(w).height(bar_h);
            self.conn.configure_window(panel.win, &aux)?;
        }
        self.close_help()?;
        let scratch = self.scratch_rect();
        for c in self.clients.iter_mut().filter(|c| c.scratch) {
            c.float = Some(scratch);
        }
        self.arrange()
    }

    // ---- focus -------------------------------------------------------------

    fn paint_border(&self, win: Window, focused: bool) -> Res<()> {
        let color = if focused { config::THEME.accent } else { config::THEME.border };
        // The top byte keeps the border opaque on windows with an alpha channel.
        let pixel = self.fmt.pack(color) | 0xff00_0000;
        self.conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().border_pixel(pixel))?;
        Ok(())
    }

    /// Hand the keyboard to a client, the way it asked to receive it.
    fn give_input(&self, win: Window) -> Res<()> {
        let Some(c) = self.client(win) else { return Ok(()) };
        if !c.no_input {
            self.conn.set_input_focus(InputFocus::POINTER_ROOT, win, CURRENT_TIME)?;
        }
        if c.take_focus {
            let data = [self.atoms.WM_TAKE_FOCUS, self.time, 0, 0, 0];
            let event = ClientMessageEvent::new(32, win, self.atoms.WM_PROTOCOLS, data);
            self.conn.send_event(false, win, EventMask::NO_EVENT, event)?;
        }
        Ok(())
    }

    fn focus(&mut self, win: Option<Window>) -> Res<()> {
        let win = win.filter(|w| self.index(*w).is_some());
        if let Some(old) = self.focused.filter(|o| Some(*o) != win) {
            self.paint_border(old, false)?;
        }
        match win {
            Some(w) => {
                self.paint_border(w, true)?;
                self.give_input(w)?;
                self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, &[w])?;
                self.history.retain(|h| *h != w);
                self.history.insert(0, w);
                if let Some(i) = self.index(w) {
                    self.clients[i].urgent = false;
                }
            }
            None => {
                self.conn.set_input_focus(InputFocus::POINTER_ROOT, self.root, CURRENT_TIME)?;
                self.conn.delete_property(self.root, self.atoms._NET_ACTIVE_WINDOW)?;
            }
        }
        self.focused = win;
        self.dirty = true;
        Ok(())
    }

    /// Focus whatever was focused last among the windows in view.
    fn focus_top(&mut self) -> Res<()> {
        let next = self.history.iter().copied().find(|w| self.client(*w).is_some_and(|c| self.shown(c)));
        self.focus(next)?;
        self.restack()
    }

    fn warp(&self, win: Window) -> Res<()> {
        if !config::MOUSE_FOLLOWS_FOCUS {
            return Ok(());
        }
        if let Some(c) = self.client(win).filter(|c| self.on_screen(c)) {
            let (x, y) = (c.rect.x + c.rect.w as i32 / 2, c.rect.y + c.rect.h as i32 / 2);
            self.conn.warp_pointer(NONE, self.root, 0, 0, 0, 0, x as i16, y as i16)?;
        }
        Ok(())
    }

    fn focus_and_show(&mut self, win: Window) -> Res<()> {
        self.focus(Some(win))?;
        if self.tags[self.view].zoom {
            self.arrange()?; // the zoomed window is whichever has the focus
        }
        self.restack()?;
        self.warp(win)
    }

    fn focus_dir(&mut self, dir: Dir) -> Res<()> {
        let Some(cur) = self.focused.and_then(|w| self.client(w)) else { return self.focus_cycle(1) };
        if cur.fullscreen {
            return Ok(());
        }
        // Zoomed: there are no neighbours to see, so step through the windows instead.
        if self.tags[self.view].zoom && cur.float.is_none() {
            return self.focus_cycle(if dir.forward() { 1 } else { -1 });
        }
        let others: Vec<(Window, Rect)> = self
            .history
            .iter()
            .filter_map(|w| self.client(*w))
            .filter(|c| c.win != cur.win && self.on_screen(c))
            .map(|c| (c.win, c.rect))
            .collect();
        match layout::neighbor(cur.rect, &others, dir) {
            Some(next) => self.focus_and_show(next),
            None => Ok(()),
        }
    }

    fn focus_cycle(&mut self, step: i32) -> Res<()> {
        let tag = &self.tags[self.view];
        let mut ring: Vec<Window> = if tag.layout == Layout::Stack { tag.order.clone() } else { tag.tree.leaves() };
        ring.extend(self.clients.iter().filter(|c| self.shown(c) && c.float.is_some()).map(|c| c.win));
        if ring.is_empty() {
            return Ok(());
        }
        if self.focused.and_then(|w| self.client(w)).is_some_and(|c| c.fullscreen) {
            return Ok(());
        }
        let next = match self.focused.and_then(|f| ring.iter().position(|w| *w == f)) {
            Some(i) => (i as i32 + step).rem_euclid(ring.len() as i32) as usize,
            None => 0,
        };
        self.focus_and_show(ring[next])
    }

    fn close(&mut self) -> Res<()> {
        let Some(c) = self.focused.and_then(|w| self.client(w)) else { return Ok(()) };
        // Ask politely if the client speaks WM_DELETE_WINDOW, otherwise drop its connection.
        if c.delete {
            let data = [self.atoms.WM_DELETE_WINDOW, self.time, 0, 0, 0];
            let event = ClientMessageEvent::new(32, c.win, self.atoms.WM_PROTOCOLS, data);
            self.conn.send_event(false, c.win, EventMask::NO_EVENT, event)?;
        } else {
            self.conn.kill_client(c.win)?;
        }
        Ok(())
    }

    // ---- moving and resizing -----------------------------------------------

    fn move_dir(&mut self, dir: Dir) -> Res<()> {
        let Some(c) = self.focused.and_then(|w| self.client(w)) else { return Ok(()) };
        let (win, tag, rect) = (c.win, c.tag, c.rect);
        if c.fullscreen || c.scratch {
            return Ok(());
        }
        if let Some(mut r) = c.float {
            let step = self.px(config::FLOAT_STEP as u32) as i32;
            match dir {
                Dir::Left => r.x -= step,
                Dir::Right => r.x += step,
                Dir::Up => r.y -= step,
                Dir::Down => r.y += step,
            }
            // Never let it leave the screen entirely.
            r.x = r.x.clamp(40 - r.w as i32, self.screen.w as i32 - 40);
            r.y = r.y.clamp(0, self.screen.h as i32 - 40);
            if let Some(i) = self.index(win) {
                self.clients[i].float = Some(r);
            }
            return self.arrange();
        }
        let others: Vec<(Window, Rect)> = self
            .history
            .iter()
            .filter_map(|w| self.client(*w))
            .filter(|c| c.win != win && c.float.is_none() && !c.fullscreen && self.on_screen(c))
            .map(|c| (c.win, c.rect))
            .collect();
        let t = &mut self.tags[tag];
        match layout::neighbor(rect, &others, dir) {
            Some(other) => {
                t.tree.swap(win, other);
                let at = |w: Window| t.order.iter().position(|o| *o == w);
                if let (Some(i), Some(j)) = (at(win), at(other)) {
                    t.order.swap(i, j);
                }
            }
            // Nothing that way: claim the whole edge, turning columns into rows and back.
            None if t.layout == Layout::Splits && !t.zoom => {
                t.tree.to_edge(win, dir);
            }
            None => {}
        }
        self.arrange()
    }

    fn resize_dir(&mut self, dir: Dir) -> Res<()> {
        let Some(c) = self.focused.and_then(|w| self.client(w)) else { return Ok(()) };
        let (win, tag) = (c.win, c.tag);
        if c.fullscreen || c.scratch {
            return Ok(());
        }
        if let Some(mut r) = c.float {
            let step = self.px(config::FLOAT_STEP as u32) as i32;
            let min = self.px(80) as i32;
            match dir {
                Dir::Left => r.w = (r.w as i32 - step).max(min) as u32,
                Dir::Right => r.w = (r.w as i32 + step).min(self.screen.w as i32) as u32,
                Dir::Up => r.h = (r.h as i32 - step).max(min) as u32,
                Dir::Down => r.h = (r.h as i32 + step).min(self.screen.h as i32) as u32,
            }
            if let Some(i) = self.index(win) {
                self.clients[i].float = Some(r);
            }
            return self.arrange();
        }
        let t = &mut self.tags[tag];
        match t.layout {
            Layout::Splits => {
                t.tree.resize(win, dir, config::RESIZE_STEP);
            }
            Layout::Stack => match dir {
                Dir::Left => t.mfact = (t.mfact - config::RESIZE_STEP).max(0.1),
                Dir::Right => t.mfact = (t.mfact + config::RESIZE_STEP).min(0.9),
                _ => {}
            },
        }
        self.arrange()
    }

    // ---- tags --------------------------------------------------------------

    fn set_view(&mut self, tag: usize) -> Res<()> {
        self.view = tag;
        self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL, &[tag as u32])?;
        Ok(())
    }

    fn view_tag(&mut self, tag: usize, launch: bool) -> Res<()> {
        if tag >= self.tags.len() {
            return Ok(());
        }
        if tag != self.view {
            self.set_view(tag)?;
            self.arrange()?;
            self.focus_top()?;
        }
        if launch {
            self.launch_pinned(tag);
        }
        Ok(())
    }

    /// Step through the tags that hold windows, skipping the empty ones.
    fn view_cycle(&mut self, step: i32) -> Res<()> {
        let n = self.tags.len() as i32;
        let mut tag = self.view as i32;
        for _ in 0..n {
            tag = (tag + step).rem_euclid(n);
            if self.occupied(tag as usize) {
                return self.view_tag(tag as usize, false);
            }
        }
        Ok(())
    }

    fn send_to(&mut self, tag: usize) -> Res<()> {
        let Some(c) = self.focused.and_then(|w| self.client(w)) else { return Ok(()) };
        let (win, from, tiled) = (c.win, c.tag, c.float.is_none());
        if tag >= self.tags.len() || tag == from || c.scratch {
            return Ok(());
        }
        if tiled {
            self.detach(win, from);
            let at = self.recent_tiled(tag);
            self.attach(win, tag, at, None);
        }
        if let Some(i) = self.index(win) {
            self.clients[i].tag = tag;
        }
        self.conn.change_property32(PropMode::REPLACE, win, self.atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[tag as u32])?;
        self.arrange()?;
        self.focus_top()?;
        if self.tags[self.view].zoom {
            self.arrange()?;
        }
        Ok(())
    }

    fn new_tag(&mut self, cmd: Cmd) -> Res<()> {
        let free = (0..self.tags.len()).find(|t| Self::pin_for(*t).is_none() && !self.occupied(*t));
        match free {
            Some(tag) => {
                self.view_tag(tag, false)?;
                spawn(cmd);
            }
            None => self.say("Every tag is in use"),
        }
        Ok(())
    }

    // ---- window states -----------------------------------------------------

    fn set_fullscreen(&mut self, win: Window, on: bool) -> Res<()> {
        let Some(i) = self.index(win) else { return Ok(()) };
        if self.clients[i].fullscreen == on || self.clients[i].scratch {
            return Ok(());
        }
        self.clients[i].fullscreen = on;
        let fullscreen = [self.atoms._NET_WM_STATE_FULLSCREEN];
        let state: &[Atom] = if on { &fullscreen } else { &[] };
        self.conn.change_property32(PropMode::REPLACE, win, self.atoms._NET_WM_STATE, AtomEnum::ATOM, state)?;
        self.arrange()
    }

    fn toggle_float(&mut self) -> Res<()> {
        let Some(c) = self.focused.and_then(|w| self.client(w)) else { return Ok(()) };
        let (win, tag, rect) = (c.win, c.tag, c.rect);
        if c.fullscreen || c.scratch {
            return Ok(());
        }
        let float = if c.float.is_some() {
            let at = self.recent_tiled(tag);
            self.attach(win, tag, at, None);
            None
        } else {
            self.detach(win, tag);
            // Lift it out a little smaller, centred where it was.
            let area = self.work_area();
            let (w, h) = ((rect.w * 4 / 5).min(area.w * 4 / 5), (rect.h * 4 / 5).min(area.h * 4 / 5));
            Some(self.float_rect(Rect::new(0, 0, w.max(1), h.max(1)), Some(rect), false))
        };
        if let Some(i) = self.index(win) {
            self.clients[i].float = float;
        }
        self.arrange()
    }

    fn scratchpad(&mut self) -> Res<()> {
        match self.clients.iter().find(|c| c.scratch).map(|c| c.win) {
            None => {
                // The next ordinary window to appear becomes the drop-down terminal.
                self.pending_scratch = Some(Instant::now());
                self.scratch_shown = true;
                spawn(config::TERMINAL);
            }
            Some(win) if self.scratch_shown && self.focused == Some(win) => {
                self.scratch_shown = false;
                self.arrange()?;
                self.focus_top()?;
            }
            Some(win) => {
                self.scratch_shown = true;
                self.arrange()?;
                self.focus(Some(win))?;
                self.restack()?;
            }
        }
        Ok(())
    }

    fn toggle_help(&mut self) -> Res<()> {
        if self.help.is_some() {
            return self.close_help();
        }
        let mut ui = Ui { fonts: &mut self.fonts, theme: config::THEME, style: config::STYLE, scale: self.scale };
        let canvas = ui.sheet();
        let (w, h) = (canvas.w as u32, canvas.h as u32);
        let at = Rect::new((self.screen.w as i32 - w as i32) / 2, (self.screen.h as i32 - h as i32) / 2, w, h);
        let mut panel = create_panel(&self.conn, self.root, at, self.fmt.pack(config::THEME.bg))?;
        (panel.image, panel.stride) = self.fmt.encode(&canvas);
        self.conn.map_window(panel.win)?;
        self.help = Some(panel);
        self.restack()
    }

    /// What a status item means, written out in full.
    fn tip_lines(&self, item: config::Item) -> Vec<String> {
        use config::Item;
        let s = &self.shown_status;
        let usage = |name: &str, pair: Option<(u64, u64)>| match pair {
            Some((used, total)) => vec![
                format!("{name}: {} used of {}", status::human(used), status::human(total)),
                format!("{}% used, {} free", used * 100 / total.max(1), status::human(total.saturating_sub(used))),
            ],
            None => vec![format!("{name}: unknown")],
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        match item {
            Item::Keyboard => {
                let current = self.kbd_layouts.get(self.kbd_group).or(self.kbd_layouts.first()).cloned().unwrap_or_default();
                vec![format!("Keyboard layout: {current}"), format!("Available: {}", self.kbd_layouts.join(", "))]
            }
            Item::Volume => match s.volume {
                Some(v) if v.muted => vec![format!("Volume: muted (set to {}%)", v.percent)],
                Some(v) => vec![format!("Volume: {}%", v.percent)],
                None => vec!["Volume: unknown".to_owned()],
            },
            Item::Cpu => vec![format!("Processor: {}% busy", s.cpu.unwrap_or(0))],
            Item::Memory => usage("Memory", s.mem),
            Item::Disk => usage(&format!("Disk {}", config::DISK_PATH), s.disk),
            Item::Network => vec![match s.net {
                status::Net::Wifi(q) => format!("Wi-Fi: connected, signal {}%", (q * 100.0).round()),
                status::Net::Wired => "Wired network: connected".to_owned(),
                status::Net::Offline => "Network: not connected".to_owned(),
            }],
            Item::Battery => match s.battery {
                Some(b) => vec![format!("Battery: {}%", b.percent), if b.plugged { "On mains power" } else { "Running on battery" }.to_owned()],
                None => vec!["No battery".to_owned()],
            },
            Item::Date | Item::Clock => vec![status::strftime("%A, %d %B %Y", now), status::strftime("%H:%M:%S %Z", now)],
        }
    }

    /// The pointer moved over the top bar: show the pop-up of the status item under it.
    fn hover(&mut self, x: i32) -> Res<()> {
        let item = self.hits.iter().find(|(from, to, _)| (*from..*to).contains(&x)).and_then(|h| match h.2 {
            Hit::Status(item) => Some((item, (h.0 + h.1) / 2)),
            _ => None,
        });
        let Some((item, centre)) = item else { return self.close_tip() };
        if self.tip.as_ref().is_some_and(|t| t.1 == item) {
            return Ok(());
        }
        self.close_tip()?;
        let lines = self.tip_lines(item);
        let mut ui = Ui { fonts: &mut self.fonts, theme: config::THEME, style: config::STYLE, scale: self.scale };
        let canvas = ui.tooltip(&lines);
        let (w, h) = (canvas.w as u32, canvas.h as u32);
        let x = (centre - w as i32 / 2).clamp(0, (self.screen.w as i32 - w as i32).max(0));
        let at = Rect::new(x, self.bar_height() as i32 + self.px(4) as i32, w, h);
        let mut panel = create_panel(&self.conn, self.root, at, self.fmt.pack(config::THEME.surface))?;
        (panel.image, panel.stride) = self.fmt.encode(&canvas);
        self.conn.configure_window(panel.win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        self.conn.map_window(panel.win)?;
        self.tip = Some((panel, item));
        Ok(())
    }

    fn close_tip(&mut self) -> Res<()> {
        if let Some((panel, _)) = self.tip.take() {
            self.conn.destroy_window(panel.win)?;
        }
        Ok(())
    }

    fn close_help(&mut self) -> Res<()> {
        if let Some(panel) = self.help.take() {
            self.conn.destroy_window(panel.win)?;
            self.restack()?;
        }
        Ok(())
    }

    fn toggle_bars(&mut self) -> Res<()> {
        self.bars = !self.bars;
        let wins = if config::BOTTOM_BAR { vec![self.top.win, self.bottom.win] } else { vec![self.top.win] };
        for win in wins {
            if self.bars {
                self.conn.map_window(win)?;
            } else {
                self.conn.unmap_window(win)?;
            }
        }
        let scratch = self.scratch_rect();
        for c in self.clients.iter_mut().filter(|c| c.scratch) {
            c.float = Some(scratch);
        }
        self.arrange()
    }

    // ---- input -------------------------------------------------------------

    fn key_press(&mut self, e: KeyPressEvent) -> Res<()> {
        self.time = e.time;
        let state = u16::from(e.state) & 0xff & !(CAPSLOCK | NUMLOCK);
        let Some(action) = self.keys.iter().find(|k| k.0 == e.detail && k.1 == state).map(|k| k.2) else {
            return Ok(());
        };
        // Only a second Quit in a row confirms: any other key calls it off.
        if !matches!(action, Action::Quit) && self.quit_armed.take().is_some() {
            self.dirty = true;
        }
        self.dispatch(action)
    }

    fn dispatch(&mut self, action: Action) -> Res<()> {
        match action {
            Action::Spawn(cmd) => {
                // End our key grab now, so a launcher or screen locker can grab the keyboard itself.
                self.conn.ungrab_keyboard(self.time)?;
                self.conn.flush()?;
                spawn(cmd);
            }
            Action::SpawnSplit(dir, cmd) => {
                self.pending_split = Some((dir, Instant::now()));
                spawn(cmd);
            }
            Action::SpawnStatus(cmd) => {
                spawn(cmd);
                let _ = self.refresh.send(());
            }
            Action::Close => self.close()?,
            Action::Focus(dir) => self.focus_dir(dir)?,
            Action::FocusCycle(step) => self.focus_cycle(step)?,
            Action::Move(dir) => self.move_dir(dir)?,
            Action::Resize(dir) => self.resize_dir(dir)?,
            Action::View(tag) => self.view_tag(tag, true)?,
            Action::ViewCycle(step) => self.view_cycle(step)?,
            Action::SendTo(tag) => self.send_to(tag)?,
            Action::NewTag(cmd) => self.new_tag(cmd)?,
            Action::Zoom => {
                let t = &mut self.tags[self.view];
                t.zoom = !t.zoom;
                self.arrange()?;
            }
            Action::Fullscreen => {
                let target = self.focused.and_then(|w| self.client(w)).map(|c| (c.win, !c.fullscreen));
                if let Some((win, on)) = target {
                    self.set_fullscreen(win, on)?;
                }
            }
            Action::Float => self.toggle_float()?,
            Action::NextLayout => {
                let t = &mut self.tags[self.view];
                t.layout = if t.layout == Layout::Splits { Layout::Stack } else { Layout::Splits };
                t.zoom = false;
                self.arrange()?;
            }
            Action::Rotate => {
                if let Some(w) = self.focused {
                    self.tags[self.view].tree.rotate(w);
                    self.arrange()?;
                }
            }
            Action::Scratchpad => self.scratchpad()?,
            Action::Help => self.toggle_help()?,
            Action::ToggleBars => self.toggle_bars()?,
            Action::Restart => self.exit = Some(true),
            Action::Quit => {
                let window = Duration::from_secs(config::QUIT_CONFIRM_SECS);
                if window.is_zero() || self.quit_armed.is_some_and(|t| t.elapsed() <= window) {
                    self.exit = Some(false);
                } else {
                    self.quit_armed = Some(Instant::now());
                    self.dirty = true;
                }
            }
        }
        Ok(())
    }

    fn button_press(&mut self, e: ButtonPressEvent) -> Res<()> {
        self.time = e.time;
        if e.event == self.top.win {
            let hit = self.hits.iter().find(|(from, to, _)| (*from..*to).contains(&i32::from(e.event_x))).map(|h| h.2);
            return match (e.detail, hit) {
                (4, _) => self.view_cycle(-1),
                (5, _) => self.view_cycle(1),
                (1, Some(Hit::Tag(tag))) => self.view_tag(tag, true),
                (3, Some(Hit::Tag(tag))) => self.send_to(tag),
                (1, Some(Hit::Layout)) => self.dispatch(Action::NextLayout),
                _ => Ok(()),
            };
        }
        if e.event == self.bottom.win {
            return if e.detail == 1 { self.toggle_help() } else { Ok(()) };
        }
        if self.help.as_ref().is_some_and(|h| h.win == e.event) {
            return self.close_help();
        }
        // Mod + button somewhere over a client: start a drag.
        let Some(c) = self.client(e.child) else { return Ok(()) };
        let (win, floating, orig) = (c.win, c.float.is_some(), c.rect);
        if c.fullscreen {
            return Ok(());
        }
        self.focus(Some(win))?;
        self.restack()?;
        let resize = e.detail == 3;
        if !resize || floating {
            self.drag = Some(Drag { win, resize, from: (e.root_x.into(), e.root_y.into()), orig });
        }
        Ok(())
    }

    fn motion(&mut self, e: MotionNotifyEvent) -> Res<()> {
        let Some(d) = &self.drag else { return Ok(()) };
        let Some(i) = self.index(d.win) else { return Ok(()) };
        if self.clients[i].float.is_none() {
            return Ok(()); // a tiled window is dropped on release, not dragged live
        }
        let (dx, dy) = (i32::from(e.root_x) - d.from.0, i32::from(e.root_y) - d.from.1);
        let min = self.px(80) as i32;
        let r = if d.resize {
            Rect { w: (d.orig.w as i32 + dx).max(min) as u32, h: (d.orig.h as i32 + dy).max(min) as u32, ..d.orig }
        } else {
            Rect { x: d.orig.x + dx, y: d.orig.y + dy, ..d.orig }
        };
        self.clients[i].float = Some(r);
        let border = self.px(config::BORDER);
        self.place(i, r, border)
    }

    fn button_release(&mut self, e: ButtonReleaseEvent) -> Res<()> {
        let Some(d) = self.drag.take() else { return Ok(()) };
        let Some((tag, tiled)) = self.client(d.win).map(|c| (c.tag, c.float.is_none())) else { return Ok(()) };
        if tiled && !d.resize {
            // Dropped on another tiled window: the two change places.
            let (x, y) = (e.root_x.into(), e.root_y.into());
            let target = self
                .clients
                .iter()
                .find(|o| o.win != d.win && o.float.is_none() && self.on_screen(o) && o.rect.contains(x, y))
                .map(|o| o.win);
            if let Some(other) = target {
                let t = &mut self.tags[tag];
                t.tree.swap(d.win, other);
                let at = |w: Window| t.order.iter().position(|o| *o == w);
                if let (Some(i), Some(j)) = (at(d.win), at(other)) {
                    t.order.swap(i, j);
                }
            }
        }
        self.arrange()
    }

    fn configure_request(&mut self, e: ConfigureRequestEvent) -> Res<()> {
        let Some(i) = self.index(e.window) else {
            // Not ours (yet): let it do what it wants.
            self.conn.configure_window(e.window, &ConfigureWindowAux::from_configure_request(&e))?;
            return Ok(());
        };
        let border = self.px(config::BORDER);
        let c = &self.clients[i];
        if let (Some(mut r), false, false) = (c.float, c.fullscreen, c.scratch) {
            // A floating window may size and place itself.
            let mask = e.value_mask;
            if mask.contains(ConfigWindow::X) {
                r.x = e.x.into();
            }
            if mask.contains(ConfigWindow::Y) {
                r.y = e.y.into();
            }
            if mask.contains(ConfigWindow::WIDTH) {
                r.w = u32::from(e.width) + 2 * border;
            }
            if mask.contains(ConfigWindow::HEIGHT) {
                r.h = u32::from(e.height) + 2 * border;
            }
            let r = self.float_rect(r, None, true);
            self.clients[i].float = Some(r);
            if self.shown(&self.clients[i]) && self.clients[i].placed != Some((r, border)) {
                return self.place(i, r, border);
            }
        }
        // We own the geometry. ICCCM wants a synthetic ConfigureNotify saying what it is.
        let c = &self.clients[i];
        let b = c.placed.map_or(border, |p| p.1);
        let event = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT,
            sequence: 0,
            event: c.win,
            window: c.win,
            above_sibling: NONE,
            x: c.rect.x as i16,
            y: c.rect.y as i16,
            width: c.rect.w.saturating_sub(2 * b).max(1) as u16,
            height: c.rect.h.saturating_sub(2 * b).max(1) as u16,
            border_width: b as u16,
            override_redirect: false,
        };
        self.conn.send_event(false, c.win, EventMask::STRUCTURE_NOTIFY, event)?;
        Ok(())
    }

    fn property(&mut self, e: PropertyNotifyEvent) -> Res<()> {
        self.time = e.time;
        if e.window == self.root {
            if e.atom == self.atoms._XKB_RULES_NAMES {
                self.load_keyboard_layouts()?;
            }
            return Ok(());
        }
        let Some(i) = self.index(e.window) else { return Ok(()) };
        let a = &self.atoms;
        if e.atom == a._NET_WM_NAME || e.atom == Atom::from(AtomEnum::WM_NAME) {
            self.clients[i].title = self.read_title(e.window)?;
            self.dirty = true;
        } else if e.atom == Atom::from(AtomEnum::WM_HINTS) {
            if let Some(h) = ok(WmHints::get(&self.conn, e.window)?.reply())?.flatten() {
                self.clients[i].no_input = h.input == Some(false);
                // Asking for attention only means something when you do not have it.
                self.clients[i].urgent = h.urgent && self.focused != Some(e.window);
                self.dirty = true;
            }
        } else if e.atom == a._NET_WM_ICON {
            let class = self.clients[i].class.clone();
            self.clients[i].glyph = self.read_glyph(e.window, &class)?;
            self.dirty = true;
        }
        Ok(())
    }

    fn client_message(&mut self, e: ClientMessageEvent) -> Res<()> {
        if e.type_ == self.atoms._VWM_TICK {
            return self.tick();
        }
        let Some(i) = self.index(e.window) else { return Ok(()) };
        let data = e.data.as_data32();
        if e.type_ == self.atoms._NET_WM_STATE {
            let fullscreen = self.atoms._NET_WM_STATE_FULLSCREEN;
            if data[1] == fullscreen || data[2] == fullscreen {
                // 0 = remove, 1 = add, 2 = toggle
                let on = match data[0] {
                    0 => false,
                    1 => true,
                    _ => !self.clients[i].fullscreen,
                };
                self.set_fullscreen(e.window, on)?;
            }
        } else if e.type_ == self.atoms._NET_ACTIVE_WINDOW {
            let c = &self.clients[i];
            let (tag, scratch, shown) = (c.tag, c.scratch, self.shown(c));
            // 2 = the request comes from a pager or window switcher: the user chose it.
            if data[0] == 2 && !scratch {
                self.view_tag(tag, false)?;
                self.focus_and_show(e.window)?;
            } else if shown {
                self.focus_and_show(e.window)?;
            } else if self.focused != Some(e.window) {
                self.clients[i].urgent = true;
                self.dirty = true;
            }
        }
        Ok(())
    }

    /// The status thread has news (about once a second).
    fn tick(&mut self) -> Res<()> {
        let fresh = self.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if fresh != self.shown_status {
            self.shown_status = fresh;
            self.dirty = true;
        }
        let quit_window = Duration::from_secs(config::QUIT_CONFIRM_SECS);
        if self.quit_armed.is_some_and(|t| t.elapsed() > quit_window) {
            self.quit_armed = None;
            self.dirty = true;
        }
        if self.notice.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(3)) {
            self.notice = None;
            self.dirty = true;
        }
        Ok(())
    }

    // ---- bars --------------------------------------------------------------

    fn tag_cells(&self) -> Vec<TagCell> {
        let mut cells = Vec::new();
        for index in 0..self.tags.len() {
            // Most recently focused first, so the tag shows what you used last.
            let members: Vec<&Client> = self
                .history
                .iter()
                .filter_map(|w| self.client(*w))
                .filter(|c| c.tag == index && !c.scratch)
                .collect();
            let pin = Self::pin_for(index);
            let occupied = !members.is_empty();
            if config::HIDE_EMPTY_TAGS && pin.is_none() && !occupied && index != self.view {
                continue;
            }
            let glyphs = match pin {
                Some(pin) => vec![Glyph::Icon(pin.icon)],
                None => {
                    // One icon per application, at most three.
                    let mut seen: Vec<&(String, String)> = Vec::new();
                    let mut glyphs = Vec::new();
                    for c in &members {
                        if glyphs.len() < 3 && !seen.contains(&&c.class) {
                            seen.push(&c.class);
                            glyphs.push(c.glyph.clone());
                        }
                    }
                    glyphs
                }
            };
            cells.push(TagCell {
                index,
                glyphs,
                selected: index == self.view,
                occupied,
                urgent: members.iter().any(|c| c.urgent),
            });
        }
        cells
    }

    fn render(&mut self) -> Res<()> {
        self.dirty = false;
        if !self.bars {
            return Ok(());
        }
        let cells = self.tag_cells();
        let tag = &self.tags[self.view];
        let layout = match (tag.zoom, tag.layout) {
            (true, _) => Icon::Zoom,
            (false, Layout::Stack) => Icon::Stack,
            (false, Layout::Splits) => Icon::Splits,
        };
        let title = self.focused.and_then(|w| self.client(w)).map(|c| c.title.clone()).unwrap_or_default();
        let keyboard = self.kbd_layouts.get(self.kbd_group).or(self.kbd_layouts.first()).cloned().unwrap_or_default();
        let message = if self.quit_armed.is_some() {
            Some(format!("Press {}+Shift+Q again to quit vwm and close every window", config::MOD_TEXT))
        } else {
            self.notice.as_ref().map(|(text, _)| text.clone())
        };

        let mut ui = Ui { fonts: &mut self.fonts, theme: config::THEME, style: config::STYLE, scale: self.scale };
        let mut canvas = Canvas::new(self.top.w.into(), self.top.h.into(), config::THEME.bg);
        let model = Top { tags: &cells, layout, title: &title, status: &self.shown_status, keyboard: &keyboard };
        self.hits = ui.top(&mut canvas, &model);
        (self.top.image, self.top.stride) = self.fmt.encode(&canvas);
        blit(&self.conn, self.fmt.depth, self.gc, &self.top)?;

        if config::BOTTOM_BAR {
            let mut canvas = Canvas::new(self.bottom.w.into(), self.bottom.h.into(), config::THEME.bg);
            ui.bottom(&mut canvas, message.as_deref());
            (self.bottom.image, self.bottom.stride) = self.fmt.encode(&canvas);
            blit(&self.conn, self.fmt.depth, self.gc, &self.bottom)?;
        }
        Ok(())
    }

    // ---- restart -----------------------------------------------------------

    /// Everything a re-executed vwm needs to put the windows back where they are.
    fn state_text(&self) -> String {
        let mut s = String::new();
        let flag = |b: bool| b as u8;
        let _ = writeln!(
            s,
            "view {} {} {} {}",
            self.view,
            flag(self.scratch_shown),
            flag(!self.bars),
            self.focused.unwrap_or(0)
        );
        for (i, t) in self.tags.iter().enumerate() {
            if t.tree.is_empty() && t.layout == Layout::Splits && !t.zoom {
                continue;
            }
            let order: Vec<String> = t.order.iter().map(|w| w.to_string()).collect();
            let _ = writeln!(
                s,
                "tag {i} {} {} {:.3} {} {}",
                if t.layout == Layout::Stack { 'm' } else { 's' },
                flag(t.zoom),
                t.mfact,
                if order.is_empty() { "-".to_owned() } else { order.join(",") },
                t.tree.serialize()
            );
        }
        for c in &self.clients {
            let flags = flag(c.float.is_some()) | flag(c.fullscreen) << 1 | flag(c.scratch) << 2;
            let r = c.float.unwrap_or_default();
            let _ = writeln!(s, "win {} {} {flags} {} {} {} {}", c.win, c.tag, r.x, r.y, r.w, r.h);
        }
        s
    }

    fn save_state(&self) -> Res<()> {
        let text = self.state_text();
        self.conn.change_property8(PropMode::REPLACE, self.root, self.atoms._VWM_STATE, AtomEnum::STRING, text.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_patterns() {
        let firefox = ("navigator".to_owned(), "firefox-esr".to_owned());
        assert!(class_matches(config::BROWSERS, &firefox));
        assert!(!class_matches(config::TERMINALS, &firefox));
        let st = ("st".to_owned(), "st-256color".to_owned());
        assert!(class_matches(config::TERMINALS, &st));
        // "st" must not match everything that merely starts with it.
        let steam = ("steam".to_owned(), "steam".to_owned());
        assert!(!class_matches(config::TERMINALS, &steam));
        assert!(class_matches(&["Jetbrains-*"], &("jetbrains-idea".to_owned(), String::new())));
        assert!(!class_matches(&[], &firefox));
    }

    #[test]
    fn spawn_script_tries_candidates_in_order() {
        let script = spawn_script(&["$BROWSER", "firefox --new-window"]);
        assert_eq!(
            script,
            "command -v \"$BROWSER\" >/dev/null 2>&1 && exec $BROWSER\n\
             command -v \"firefox\" >/dev/null 2>&1 && exec firefox --new-window\n"
        );
    }

    #[test]
    fn saved_state_parses() {
        let text = "view 2 1 0 4194310\n\
                    tag 0 s 0 0.550 77,88 (c 0.400 77 88)\n\
                    tag 2 m 1 0.700 - -\n\
                    win 77 0 0 0 0 0 0\n\
                    win 99 2 5 10 20 300 200\n\
                    win 55 1 2 0 0 0 0\n\
                    garbage line\n\
                    tag broken\n";
        let s = Saved::parse(text);
        assert_eq!((s.view, s.scratch_shown, s.bars_hidden, s.focus), (2, true, false, Some(4194310)));
        assert_eq!(s.tags.len(), 2);
        assert_eq!(s.tags[0].order, vec![77, 88]);
        assert_eq!(s.tags[0].tree.leaves(), vec![77, 88]);
        assert_eq!((s.tags[1].index, s.tags[1].layout, s.tags[1].zoom), (2, Layout::Stack, true));
        assert!(s.tags[1].tree.is_empty());
        assert_eq!(s.clients[&77], SavedClient { tag: 0, float: None, fullscreen: false, scratch: false });
        assert_eq!(
            s.clients[&99],
            SavedClient { tag: 2, float: Some(Rect::new(10, 20, 300, 200)), fullscreen: false, scratch: true }
        );
        assert!(s.clients[&55].fullscreen);
        assert_eq!(Saved::parse(""), Saved::default());
    }

    #[test]
    fn pixel_packing() {
        let rgb888 = PixFmt { depth: 24, bytes: 4, pad: 4, msb_first: false, r: (16, 8), g: (8, 8), b: (0, 8) };
        assert_eq!(rgb888.pack(0x7aa2f7), 0x7aa2f7);
        let rgb565 = PixFmt { depth: 16, bytes: 2, pad: 4, msb_first: false, r: (11, 5), g: (5, 6), b: (0, 5) };
        assert_eq!(rgb565.pack(0xffffff), 0xffff);
        assert_eq!(rgb565.pack(0xff0000), 0xf800);
        let deep = PixFmt { depth: 30, bytes: 4, pad: 4, msb_first: false, r: (20, 10), g: (10, 10), b: (0, 10) };
        assert_eq!(deep.pack(0xff0000), 0xff << 22);

        // Rows are padded to the scanline unit: 3 pixels of 2 bytes become 8 bytes.
        let canvas = Canvas { w: 3, h: 2, px: vec![0xffffff; 6] };
        let (data, stride) = rgb565.encode(&canvas);
        assert_eq!((stride, data.len()), (8, 16));
        assert_eq!(&data[..8], &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0]);
        let (data, stride) = rgb888.encode(&Canvas { w: 1, h: 1, px: vec![0x112233] });
        assert_eq!((data, stride), (vec![0x33, 0x22, 0x11, 0x00], 4));
    }
}
