//! hands.rs on Linux: reads the window in front with AT-SPI (what screen readers use). With X11 it moves the mouse and types with
//! XTest; Wayland forbids that, so there the buttons are pressed and the fields filled in through AT-SPI, and the keys go
//! through the desktop's portal, which asks the owner first. Ultron's own windows are never read or clicked.
use crate::hands::{Canvas, Click, Item, Screen, View};
use crate::linux::{file_of, is_x11, session, X};
use crate::platform::Dialog;
use crate::portal::Keyboard;
use std::time::{Duration, Instant};
use x11rb::connection::Connection as _;
use x11rb::protocol::xkb::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use zbus::blocking::{connection::Builder, Connection};
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue};

const ACC: &str = "org.a11y.atspi.Accessible";
const COMP: &str = "org.a11y.atspi.Component";
const TEXT: &str = "org.a11y.atspi.Text";
const PROPS: &str = "org.freedesktop.DBus.Properties";
/// How long reading one window may take, and how many of its parts are looked at.
const READ_TIME: Duration = Duration::from_secs(5);
const MAX_PARTS: usize = 3000;

/// AT-SPI's numbers for what something is doing.
mod state {
    pub const ACTIVE: u32 = 1;
    pub const EDITABLE: u32 = 7;
    pub const FOCUSED: u32 = 12;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
}

type Node = (String, OwnedObjectPath);
type Rect = (i32, i32, i32, i32);

struct Seen {
    node: Node,
    name: String,
    at: Rect,
}

pub struct Desk {
    a11y: Connection,
    x: Option<X>,
    keyboard: Option<Keyboard>,
    /// the window read last: its AT-SPI side, and its X11 side
    window: Option<(Node, Option<Window>)>,
    seen: Vec<Seen>,
    question: Option<Dialog>,
}

fn role(name: &str, editable: bool) -> Option<&'static str> {
    Some(match name {
        "push button" | "button" | "toggle button" | "push button menu" => "button",
        "entry" | "password text" | "editbar" | "search box" => "edit",
        "text" | "paragraph" | "section" | "heading" | "label" | "static" | "caption" | "description value" | "description term" => {
            if editable { return Some(if name == "text" { "document" } else { "edit" }) }
            "text"
        }
        "document text" | "document frame" | "document web" | "terminal" | "document spreadsheet" => "document",
        "link" => "link",
        "check box" | "switch" => "checkbox",
        "radio button" => "radio button",
        "combo box" => "combo box",
        "list item" => "list item",
        "table cell" | "table row" => "row",
        "tree item" => "tree item",
        "menu item" | "check menu item" | "radio menu item" | "menu" => "menu item",
        "page tab" => "tab",
        "slider" => "slider",
        "spin button" => "spinner",
        "image" | "icon" => "image",
        "table column header" | "column header" => "column",
        _ => return None,
    })
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Is Esc down? Only X11 tells: with Wayland, "stop" (said or typed) is what ends a task.
pub fn esc_down() -> bool {
    thread_local!(static ESC: Option<(X, u8)> = if is_x11() { X::new().and_then(|x| { let k = Keys::read(&x)?.code(0xFF1B)?.0; Some((x, k)) }) } else { None });
    ESC.with(|e| e.as_ref().is_some_and(|(x, code)| x.c.query_keymap().ok().and_then(|k| k.reply().ok()).is_some_and(|r| r.keys[*code as usize / 8] >> (code % 8) & 1 == 1)))
}

/// For show.rs, with X11 only (Wayland tells no program about the mouse and keys of another). Letters are only looked at with
/// ctrl, alt or win held; without them, only that something is being typed.
pub fn eyes() -> Option<crate::show::Eyes> {
    if !is_x11() { return None }
    let x = X::new()?;
    let map = Keys::read(&x)?;
    let codes: Vec<(u8, u8)> = (0x08..=0x7Bu8).filter_map(|vk| Some((vk, map.code(sym_of_vk(vk)?)?.0))).collect();
    // a tap can be over before the next look: X11 tells about each press
    use x11rb::protocol::xinput::{self, ConnectionExt as _};
    x.c.xinput_xi_query_version(2, 2).ok()?.reply().ok()?;
    let mask = xinput::XIEventMask::RAW_BUTTON_PRESS | xinput::XIEventMask::RAW_KEY_PRESS;
    x.c.xinput_xi_select_events(x.root, &[xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![mask] }]).ok()?.check().ok()?;
    Some(Box::new(move || {
        let mut i = crate::show::Input::default();
        let mut key = false;
        while let Ok(Some(e)) = x.c.poll_for_event() {
            match e {
                x11rb::protocol::Event::XinputRawButtonPress(b) => (i.left, i.right) = (i.left || b.detail == 1, i.right || b.detail == 3),
                x11rb::protocol::Event::XinputRawKeyPress(_) => key = true, // (which one isn't looked at)
                _ => {}
            }
        }
        if let Some(k) = x.c.query_keymap().ok().and_then(|k| k.reply().ok()) {
            (i.keys, i.typing) = crate::show::keys_down(|vk| codes.iter().any(|c| c.0 == vk && k.keys[c.1 as usize / 8] >> (c.1 % 8) & 1 == 1));
        }
        i.typing |= key && i.keys.is_empty();
        if let Some(p) = x.c.query_pointer(x.root).ok().and_then(|p| p.reply().ok()) {
            let m = u16::from(p.mask);
            (i.x, i.y, i.left, i.right) = (p.root_x as i32, p.root_y as i32, i.left || m & 0x100 != 0, i.right || m & 0x400 != 0);
        }
        if i.left || i.right {
            // (panels and the desktop too)
            if let Some(w) = x.top_at((i.x, i.y), |w| !x.minimized(w)) {
                i.window = w as u64;
                i.pid = x.pid(w).unwrap_or(0);
                i.own = i.pid == std::process::id();
            }
        }
        i
    }))
}

// ------------------------------------------------------------------------------------------------- the keys of X11

/// Which key gives which sign on the owner's keyboard.
struct Keys {
    first: u8,
    per: usize,
    syms: Vec<u32>,
    /// the layout in use, for owners with several (French and Arabic...)
    group: usize,
    caps: bool,
}

impl Keys {
    fn read(x: &X) -> Option<Self> {
        let s = x.c.setup();
        let r = x.c.get_keyboard_mapping(s.min_keycode, s.max_keycode - s.min_keycode + 1).ok()?.reply().ok()?;
        let on = x.c.xkb_use_extension(1, 0).ok().and_then(|c| c.reply().ok()).and_then(|_| x.c.xkb_get_state(x11rb::protocol::xkb::ID::USE_CORE_KBD.into()).ok()?.reply().ok());
        Some(Self { first: s.min_keycode, per: r.keysyms_per_keycode as usize, syms: r.keysyms, group: on.as_ref().map_or(0, |s| u8::from(s.group) as usize),
                    caps: on.is_some_and(|s| u16::from(s.locked_mods) & 2 != 0) })
    }
    /// (its key, with Shift?)
    fn code(&self, sym: u32) -> Option<(u8, bool)> {
        // two layouts fit in the first four columns, each plain and with Shift
        let from = if self.group < 2 && self.per >= 4 { self.group * 2 } else { 0 };
        let find = |col: usize| self.syms.chunks(self.per).position(|k| k.get(col) == Some(&sym)).map(|i| self.first + i as u8);
        let letter = char::from_u32(sym).is_some_and(|c| c.is_alphabetic());
        // a key with one sign only gives it with every layout (Enter, F5...)
        find(from).map(|k| (k, false)).or_else(|| find(from + 1).map(|k| (k, true))).or_else(|| if sym > 0xFF00 { find(0).map(|k| (k, false)) } else { None })
            .map(|(k, shift)| (k, shift ^ (self.caps && letter)))
    }
    fn spare(&self) -> Option<u8> {
        self.syms.chunks(self.per).rposition(|k| k.iter().all(|s| *s == 0)).map(|i| self.first + i as u8)
    }
}

fn sym_of(c: char) -> u32 {
    match c { '\t' => 0xFF09, ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32, _ => 0x0100_0000 | c as u32 }
}
/// Windows' key numbers (hands.rs) as X11's.
fn sym_of_vk(vk: u8) -> Option<u32> {
    Some(match vk {
        0x11 => 0xFFE3, 0x10 => 0xFFE1, 0x12 => 0xFFE9, 0x5B => 0xFFEB, 0x0D => 0xFF0D, 0x1B => 0xFF1B, 0x09 => 0xFF09, 0x20 => 0x20, 0x08 => 0xFF08, 0x2E => 0xFFFF,
        0x26 => 0xFF52, 0x28 => 0xFF54, 0x25 => 0xFF51, 0x27 => 0xFF53, 0x24 => 0xFF50, 0x23 => 0xFF57, 0x21 => 0xFF55, 0x22 => 0xFF56,
        b'0'..=b'9' => vk as u32,
        b'A'..=b'Z' => vk.to_ascii_lowercase() as u32,
        0x70..=0x7B => 0xFFBE + (vk - 0x70) as u32,
        _ => return None,
    })
}

const KEY_DOWN: u8 = 2;
const KEY_UP: u8 = 3;
const BUTTON_DOWN: u8 = 4;
const BUTTON_UP: u8 = 5;

impl X {
    fn fake(&self, kind: u8, detail: u8) -> Result<(), String> {
        self.c.xtest_fake_input(kind, detail, 0, self.root, 0, 0, 0).map_err(|e| e.to_string())?.check().map_err(|e| e.to_string())
    }
    fn write(&self, text: &str, before: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        let keys = Keys::read(self).ok_or("I can't read the keyboard")?;
        let shift = keys.code(0xFFE1).map(|k| k.0).ok_or("this keyboard has no Shift")?;
        let spare = keys.spare();
        let mut on_spare = 0;
        let mut out = Ok(());
        for (i, c) in text.chars().enumerate() {
            if i % 20 == 0 {
                if let Err(e) = before() { out = Err(e); break }
            }
            let sym = sym_of(c);
            let (code, up) = match keys.code(sym) {
                Some(k) => k,
                None => {
                    // a sign this keyboard doesn't have: lent to a key nobody uses
                    let Some(k) = spare else { out = Err(format!("this keyboard can't write \"{c}\"")); break };
                    if on_spare != sym {
                        let _ = self.c.change_keyboard_mapping(1, k, keys.per as u8, &vec![sym; keys.per]).map(|c| c.check());
                        on_spare = sym;
                        sleep(60); // programs read the new keyboard first
                    }
                    (k, false)
                }
            };
            let press = || -> Result<(), String> {
                if up { self.fake(KEY_DOWN, shift)? }
                self.fake(KEY_DOWN, code)?;
                self.fake(KEY_UP, code)?;
                if up { self.fake(KEY_UP, shift)? }
                Ok(())
            };
            if let Err(e) = press() { out = Err(e); break }
            sleep(4);
        }
        if let (Some(k), true) = (spare, on_spare != 0) {
            sleep(100);
            let _ = self.c.change_keyboard_mapping(1, k, keys.per as u8, &vec![0; keys.per]).map(|c| c.check());
        }
        out
    }
    fn press(&self, vks: &[u8]) -> Result<(), String> {
        let keys = Keys::read(self).ok_or("I can't read the keyboard")?;
        let codes: Vec<u8> = vks.iter().map(|k| sym_of_vk(*k).and_then(|s| keys.code(s).or_else(|| Keys { group: 0, syms: keys.syms.clone(), ..keys }.code(s))).map(|k| k.0))
            .collect::<Option<_>>().ok_or("this keyboard doesn't have that key")?;
        for c in &codes { self.fake(KEY_DOWN, *c)? }
        for c in codes.iter().rev() { self.fake(KEY_UP, *c)? }
        Ok(())
    }
    /// The window (as the window manager knows it) at a place of the screen.
    fn window_at(&self, p: (i32, i32)) -> Option<Window> {
        self.top_at(p, |w| !self.hidden(w))
    }
    fn top_at(&self, (px, py): (i32, i32), counts: impl Fn(Window) -> bool) -> Option<Window> {
        let inside = |w: Window| {
            let g = self.c.get_geometry(w).ok()?.reply().ok()?;
            let at = self.c.translate_coordinates(w, self.root, 0, 0).ok()?.reply().ok()?;
            let (x, y) = (at.dst_x as i32, at.dst_y as i32);
            Some(px >= x && py >= y && px < x + g.width as i32 && py < y + g.height as i32)
        };
        self.windows().into_iter().rev().find(|w| counts(*w) && inside(*w) == Some(true))
    }
}

// ------------------------------------------------------------------------------------------------- a program without names

pub struct Sheet {
    x: X,
    window: Window,
}
impl Sheet {
    pub fn new() -> Result<Self, String> {
        let x = if is_x11() { X::new() } else { None };
        Ok(Self { x: x.ok_or("this desktop doesn't let me use the mouse")?, window: 0 })
    }
    fn check(&self) -> Result<(), String> {
        if self.x.active() == Some(self.window) { Ok(()) } else { Err("another window came in front".into()) }
    }
}
impl Canvas for Sheet {
    fn front(&mut self, pid: u32) -> Result<[i32; 4], String> {
        let x = &self.x;
        let size = |w: Window| x.c.get_geometry(w).ok()?.reply().ok().map(|g| (g.width as i32, g.height as i32));
        let (w, (wide, high)) = x.windows().into_iter().filter(|w| x.pid(*w) == Some(pid)).filter_map(|w| Some((w, size(w)?))).max_by_key(|w| w.1.0 * w.1.1).ok_or("its window isn't there")?;
        for _ in 0..8 {
            if x.active() == Some(w) { break }
            x.ask(w, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
            sleep(250);
        }
        self.window = w;
        self.check()?;
        let at = x.c.translate_coordinates(w, x.root, 0, 0).ok().and_then(|c| c.reply().ok()).ok_or("its window isn't there")?;
        Ok([at.dst_x as i32, at.dst_y as i32, wide, high])
    }
    fn mouse(&self) -> (i32, i32) {
        self.x.c.query_pointer(self.x.root).ok().and_then(|c| c.reply().ok()).map_or((0, 0), |p| (p.root_x as i32, p.root_y as i32))
    }
    fn point(&mut self, p: (i32, i32)) -> Result<(), String> {
        self.check()?;
        self.x.c.warp_pointer(x11rb::NONE, self.x.root, 0, 0, 0, 0, p.0 as i16, p.1 as i16).map_err(|e| e.to_string())?.check().map_err(|e| e.to_string())
    }
    fn click(&mut self) -> Result<(), String> {
        self.check()?;
        self.x.fake(BUTTON_DOWN, 1)?;
        sleep(40);
        self.x.fake(BUTTON_UP, 1)
    }
    fn press(&mut self, keys: &[u8]) -> Result<(), String> {
        self.check()?;
        self.x.press(keys)
    }
    fn write(&mut self, text: &str) -> Result<(), String> {
        for c in text.chars() {
            self.check()?;
            self.x.write(c.encode_utf8(&mut [0; 4]), &mut || Ok(()))?;
            sleep(22);
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------- the screen

impl Desk {
    pub fn new() -> Result<Self, String> {
        let bus = session().ok_or("there is no session bus")?;
        // programs only describe themselves once somebody asks
        let _ = bus.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some(PROPS), "Set", &("org.a11y.Status", "IsEnabled", zbus::zvariant::Value::from(true)));
        let address: String = bus.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &())
            .and_then(|m| m.body().deserialize()).map_err(|_| "this desktop has no accessibility service (install at-spi2-core)")?;
        let a11y = Builder::address(address.as_str()).and_then(|b| b.method_timeout(Duration::from_millis(1500)).build()).map_err(|e| e.to_string())?;
        Ok(Self { a11y, x: if is_x11() { X::new() } else { None }, keyboard: None, window: None, seen: vec![], question: None })
    }

    fn get<T: serde::de::DeserializeOwned + DynamicType + zbus::zvariant::Type>(&self, n: &Node, iface: &str, method: &str, body: &(impl serde::Serialize + DynamicType)) -> Option<T> {
        self.a11y.call_method(Some(n.0.as_str()), n.1.as_str(), Some(iface), method, body).ok()?.body().deserialize().ok()
    }
    fn property(&self, n: &Node, iface: &str, name: &str) -> Option<OwnedValue> {
        self.get(n, PROPS, "Get", &(iface, name))
    }
    fn name(&self, n: &Node) -> Option<String> {
        self.property(n, ACC, "Name").and_then(|v| String::try_from(v).ok())
    }
    fn states(&self, n: &Node) -> u64 {
        let v: Vec<u32> = self.get(n, ACC, "GetState", &()).unwrap_or_default();
        v.first().copied().unwrap_or(0) as u64 | (v.get(1).copied().unwrap_or(0) as u64) << 32
    }
    fn children(&self, n: &Node) -> Vec<Node> {
        self.get(n, ACC, "GetChildren", &()).unwrap_or_default()
    }
    fn place_of(&self, n: &Node) -> Rect {
        self.get(n, COMP, "GetExtents", &(0u32,)).unwrap_or_default()
    }
    fn text(&self, n: &Node, most: i32) -> String {
        self.get(n, TEXT, "GetText", &(0i32, most)).unwrap_or_default()
    }
    fn pid(&self, n: &Node) -> u32 {
        let bus: Node = ("org.freedesktop.DBus".into(), OwnedObjectPath::try_from("/org/freedesktop/DBus").expect("a path"));
        self.get(&bus, "org.freedesktop.DBus", "GetConnectionUnixProcessID", &(n.0.as_str(),)).unwrap_or(0)
    }

    /// The window the owner sees in front, Ultron's own left out: (AT-SPI, X11, its program, its title).
    fn front(&self) -> Option<(Node, Option<Window>, u32, String)> {
        let me = std::process::id();
        let root: Node = ("org.a11y.atspi.Registry".into(), OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").ok()?);
        let mut windows: Vec<(Node, u32, u64, String)> = vec![];
        for app in self.children(&root) {
            let pid = self.pid(&app);
            if pid == me { continue }
            for w in self.children(&app) {
                let s = self.states(&w);
                if s >> state::SHOWING & 1 == 1 { windows.push((w.clone(), pid, s, self.name(&w).unwrap_or_default())) }
            }
        }
        if let Some(x) = &self.x {
            let usable = |w: &Window| !x.hidden(*w) && x.pid(*w).is_some_and(|p| p != me);
            let w = x.active().filter(usable).or_else(|| x.windows().into_iter().rev().find(usable))?;
            let (pid, title) = (x.pid(w)?, x.title(w));
            let same = |t: &&(Node, u32, u64, String)| t.1 == pid;
            let n = windows.iter().filter(same).find(|t| t.3 == title).or_else(|| windows.iter().filter(same).max_by_key(|t| t.2 >> state::ACTIVE & 1))?;
            return Some((n.0.clone(), Some(w), pid, title));
        }
        let i = windows.iter().position(|t| t.2 >> state::ACTIVE & 1 == 1).or_else(|| windows.iter().rposition(|t| Some(&t.0) == self.window.as_ref().map(|w| &w.0)))
            .or(windows.len().checked_sub(1))?;
        let (n, pid, _, title) = windows.swap_remove(i);
        Some((n, None, pid, title))
    }

    /// Everything readable in the window.
    fn read(&mut self, w: &Node) -> Vec<Item> {
        let (start, mut looked) = (Instant::now(), 0);
        let (mut items, mut seen): (Vec<Item>, Vec<Seen>) = (vec![], vec![]);
        let mut todo = self.children(w);
        todo.reverse();
        while let Some(n) = todo.pop() {
            looked += 1;
            if looked > MAX_PARTS || start.elapsed() > READ_TIME || items.len() >= 200 { break }
            let s = self.states(&n);
            let has = |b: u32| s >> b & 1 == 1;
            if !has(state::SHOWING) { continue }
            let kind: String = self.get(&n, ACC, "GetRoleName", &()).unwrap_or_default();
            let password = kind == "password text";
            // what a closed menu or list holds isn't on the screen; a text box has nothing else inside
            if !password && kind != "terminal" {
                let mut inside = self.children(&n);
                inside.reverse();
                todo.extend(inside);
            }
            let Some(role) = role(&kind, has(state::EDITABLE)) else { continue };
            let mut name = self.name(&n).unwrap_or_default();
            let mut value = String::new();
            if !password && ["edit", "document", "combo box", "spinner"].contains(&role) {
                value = self.text(&n, 2000);
            } else if name.trim().is_empty() && role == "text" {
                name = self.text(&n, 300);
            }
            // (the sign that stands for a picture or a link inside a text)
            let (name, value) = (name.replace('\u{fffc}', "").trim().to_string(), value.replace('\u{fffc}', ""));
            let at = self.place_of(&n);
            if at.2 <= 0 || at.3 <= 0 || name.is_empty() && ["text", "image", "row", "list item"].contains(&role) { continue }
            // a button's own label comes again as a text inside it
            if role == "text" && items.last().is_some_and(|l| l.name == name) { continue }
            items.push(Item { role: role.into(), name: name.clone(), value, password, focused: has(state::FOCUSED), enabled: has(state::SENSITIVE) || role == "text" });
            seen.push(Seen { node: n, name, at });
        }
        self.seen = seen;
        items
    }

    /// The window read last must still be in front (a pop-up may have come, or the owner clicked elsewhere).
    fn ready(&self) -> Result<(), String> {
        let (n, w) = self.window.as_ref().ok_or("look first")?;
        let now = self.front().ok_or("no window is open")?;
        if now.0 != *n { return Err("another window came in front; look again".into()) }
        let (Some(x), Some(w)) = (&self.x, *w) else { return Ok(()) };
        if x.active() != Some(w) {
            x.ask(w, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
            sleep(250);
            if x.active() != Some(w) { return Err("the window couldn't be brought in front".into()) }
        }
        Ok(())
    }

    /// The middle of item `n`, if it's still the same thing at the same place.
    fn place(&self, n: usize) -> Result<((i32, i32), &Seen), String> {
        let s = self.seen.get(n).ok_or("that item is gone")?;
        let (name, at) = (self.name(&s.node).ok_or("that item is gone")?, self.place_of(&s.node));
        // (an item without a name of its own was called by its text)
        if !name.trim().is_empty() && name.replace('\u{fffc}', "").trim() != s.name || (at.0 - s.at.0).abs() > 6 || (at.1 - s.at.1).abs() > 6 {
            return Err("the screen changed; look again".into());
        }
        Ok(((at.0 + at.2 / 2, at.1 + at.3 / 2), s))
    }

    /// Moves the mouse there. false: something else covers that place (Ultron's bar, for example), or there is no mouse to move.
    fn point(&self, p: (i32, i32)) -> Result<bool, String> {
        let (Some(x), Some((_, Some(w)))) = (&self.x, &self.window) else { return Ok(false) };
        let there = x.window_at(p);
        // a menu or a list that opened isn't a window of its own for the window manager: its program's window is under it, or nothing
        if there.is_some_and(|t| t != *w && x.pid(t) != x.pid(*w)) { return Ok(false) }
        x.c.warp_pointer(x11rb::NONE, x.root, 0, 0, 0, 0, p.0 as i16, p.1 as i16).map_err(|e| e.to_string())?.check().map_err(|e| e.to_string())?;
        sleep(60);
        Ok(true)
    }
    fn button(&self, b: u8, times: usize) -> Result<(), String> {
        let x = self.x.as_ref().ok_or("this desktop doesn't let me use the mouse")?;
        for _ in 0..times {
            x.fake(BUTTON_DOWN, b)?;
            x.fake(BUTTON_UP, b)?;
            sleep(50);
        }
        Ok(())
    }
    /// What the item does when it is pressed.
    fn act(&self, n: &Node) -> bool {
        self.get(n, "org.a11y.atspi.Action", "DoAction", &(0i32,)).unwrap_or(false)
    }
    /// The field with the cursor, now.
    fn focused(&self) -> Option<Node> {
        let mut todo = vec![self.window.as_ref()?.0.clone()];
        let (start, mut looked) = (Instant::now(), 0);
        while let Some(n) = todo.pop() {
            looked += 1;
            if looked > MAX_PARTS || start.elapsed() > READ_TIME { break }
            let s = self.states(&n);
            if s >> state::SHOWING & 1 == 0 { continue }
            if s >> state::FOCUSED & 1 == 1 { return Some(n) }
            todo.extend(self.children(&n).into_iter().rev());
        }
        None
    }
    fn keyboard(&mut self) -> Result<&Keyboard, String> {
        if self.keyboard.is_none() {
            self.keyboard = Some(Keyboard::open().map_err(|e| format!("this desktop didn't let me type: {e}"))?);
        }
        Ok(self.keyboard.as_ref().expect("made just now"))
    }
    fn portal_keys(&mut self, syms: &[u32]) -> Result<(), String> {
        let k = self.keyboard()?;
        for s in syms { k.key(*s, true)? }
        for s in syms.iter().rev() { k.key(*s, false)? }
        Ok(())
    }
}

impl Screen for Desk {
    fn look(&mut self) -> Result<View, String> {
        let (n, w, pid, title) = self.front().ok_or("no window is open, or it doesn't say what is in it")?;
        self.window = Some((n.clone(), w));
        let mut items = self.read(&n);
        if items.len() < 8 {
            sleep(900); // browsers only describe their pages once somebody asks
            items = self.read(&n);
        }
        let app = file_of(pid).map(|f| f.0).unwrap_or_else(|| "?".into()).to_lowercase();
        // a script's window: the script says more than "python3"
        let app = if app.starts_with("python") || app == "gjs" { std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|c| c.trim().to_lowercase()).unwrap_or(app) } else { app };
        Ok(View { app, title, items })
    }

    fn click(&mut self, n: usize, how: Click) -> Result<(), String> {
        self.ready()?;
        let (p, s) = self.place(n)?;
        if self.point(p)? {
            return self.button(if how == Click::Right { 3 } else { 1 }, if how == Click::Double { 2 } else { 1 });
        }
        if how == Click::Right {
            return Err(if self.x.is_some() { "something covers it" } else { "this desktop doesn't let me use the mouse" }.into());
        }
        if self.act(&s.node) || self.get(&s.node, COMP, "GrabFocus", &()).unwrap_or(false) { return Ok(()) }
        Err("something covers it, or it can't be pressed without the mouse".into())
    }

    fn type_text(&mut self, n: Option<usize>, text: &str, replace: bool) -> Result<(), String> {
        self.ready()?;
        if let Some(n) = n {
            let (p, s) = self.place(n)?;
            if !self.get(&s.node, COMP, "GrabFocus", &()).unwrap_or(false) && self.point(p)? { self.button(1, 1)? }
            sleep(150);
        }
        // the field that really has the cursor is what counts, whatever the list said
        let field = self.focused();
        if field.as_ref().is_some_and(|f| self.get::<String>(f, ACC, "GetRoleName", &()).as_deref() == Some("password text")) {
            return Err("not allowed: this is a password field".into());
        }
        if self.x.is_none() {
            // Wayland: straight into the field if it takes it
            let Some(f) = field.or_else(|| n.and_then(|n| self.seen.get(n)).map(|s| s.node.clone())) else { return Err("no field has the cursor".into()) };
            const EDIT: &str = "org.a11y.atspi.EditableText";
            let there = |me: &Self| { let t = me.text(&f, i32::MAX); t.contains(text.trim_end_matches('\n')) };
            let before = there(self);
            let took = if replace { self.get(&f, EDIT, "SetTextContents", &(text,)) } else {
                let at = self.property(&f, TEXT, "CaretOffset").and_then(|v| i32::try_from(v).ok()).unwrap_or(0);
                self.get(&f, EDIT, "InsertText", &(at, text, text.len() as i32))
            }.unwrap_or(false);
            sleep(100);
            if took && (before || there(self)) { return Ok(()) }
            if replace { self.portal_keys(&[0xFFE3, 'a' as u32])? }
            for c in text.chars() {
                self.portal_keys(&[if c == '\n' { 0xFF0D } else { sym_of(c) }])?;
                sleep(8);
            }
            return Ok(());
        }
        if replace { self.keys(&[0x11, b'A'])? }
        let (Some(x), Some((_, Some(w)))) = (&self.x, &self.window) else { return Err("look first".into()) };
        // the owner clicked somewhere else: don't type there
        let mut still = || if x.active() == Some(*w) { Ok(()) } else { Err("another window came in front while typing; look again".to_string()) };
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                still()?;
                x.press(&[0x0D])?;
            }
            x.write(line, &mut still)?;
        }
        Ok(())
    }

    fn keys(&mut self, keys: &[u8]) -> Result<(), String> {
        self.ready()?;
        match &self.x {
            Some(x) => x.press(keys)?,
            None => {
                let syms: Vec<u32> = keys.iter().map(|k| sym_of_vk(*k)).collect::<Option<_>>().ok_or("I don't know that key")?;
                self.portal_keys(&syms)?;
            }
        }
        sleep(80);
        Ok(())
    }

    fn scroll(&mut self, n: Option<usize>, down: bool) -> Result<(), String> {
        self.ready()?;
        if self.x.is_none() { return self.keys(&[if down { 0x22 } else { 0x21 }]) }
        let p = match n {
            Some(n) => self.place(n)?.0,
            None => { let r = self.place_of(&self.window.as_ref().ok_or("look first")?.0); (r.0 + r.2 / 2, r.1 + r.3 / 2) }
        };
        if !self.point(p)? { return Err("something covers it".into()) }
        self.button(if down { 5 } else { 4 }, 5)
    }

    fn places(&self) -> Vec<[i32; 4]> {
        self.seen.iter().map(|s| [s.at.0, s.at.1, s.at.2, s.at.3]).collect()
    }
    fn window(&self) -> (u64, u32) {
        let Some((n, w)) = &self.window else { return (0, 0) };
        (w.unwrap_or(0) as u64, self.pid(n))
    }

    fn show_question(&mut self, title: &str, text: &str) {
        self.question = Dialog::open(title, text, true);
    }
    fn answered(&mut self) -> Option<bool> {
        self.question.as_mut()?.answer()
    }
    fn hide_question(&mut self) {
        if self.question.take().is_some() { sleep(200) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_layouts_on_one_keyboard() {
        // keys 10..13: a/A and ش, 1/!, Enter, one that nobody uses
        let mut k = Keys { first: 10, per: 4, syms: vec![0x61, 0x41, 0x5D4, 0, 0x31, 0x21, 0x31, 0x21, 0xFF0D, 0, 0, 0, 0, 0, 0, 0], group: 0, caps: false };
        assert_eq!((k.code('a' as u32), k.code('A' as u32), k.code('!' as u32), k.spare()), (Some((10, false)), Some((10, true)), Some((11, true)), Some(13)));
        k.caps = true;
        assert_eq!((k.code('a' as u32), k.code('1' as u32)), (Some((10, true)), Some((11, false))));
        (k.caps, k.group) = (false, 1);
        assert_eq!((k.code('a' as u32), k.code('1' as u32), k.code(0xFF0D)), (None, Some((11, false)), Some((12, false))));
        assert_eq!((sym_of('é'), sym_of('ش'), sym_of('😀')), (0xE9, 0x0100_0634, 0x0101_F600));
    }
}
