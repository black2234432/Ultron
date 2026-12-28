//! hands.rs on a Mac: reads the window in front with the Accessibility interface (what VoiceOver uses), moves the mouse and types
//! with CGEvent. macOS asks the owner first (System Settings > Privacy & Security > Accessibility).
//! Ultron's own windows are never read or clicked.
use crate::hands::{Canvas, Click, Item, Screen, View};
use crate::mac::{called, trusted};
use crate::platform::Dialog;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRange, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    kCGNullWindowID, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID, CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType,
    CGMouseButton, CGRectMakeWithDictionaryRepresentation, CGScrollEventUnit, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

type Ax = CFRetained<AXUIElement>;
/// How long reading one window may take, and how many of its parts are looked at.
const READ_TIME: Duration = Duration::from_secs(5);
const MAX_PARTS: usize = 3000;

struct Seen {
    node: Ax,
    name: String,
    at: CGRect,
}

pub struct Desk {
    window: Option<(i32, Ax)>,
    seen: Vec<Seen>,
    question: Option<Dialog>,
}
// SAFETY: these elements are only names for things of other programs; macOS lets any thread use them (one at a time, as here)
unsafe impl Send for Desk {}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

pub fn esc_down() -> bool {
    CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, 53)
}

/// For show.rs. Letters are only looked at with ctrl, alt or cmd held; without them, only that something is being typed.
pub fn eyes() -> Option<crate::show::Eyes> {
    let letters = letter_keys().ok()?;
    let from = CGEventSourceStateID::CombinedSessionState;
    let clicks = move || (CGEventSource::counter_for_event_type(from, CGEventType::LeftMouseDown), CGEventSource::counter_for_event_type(from, CGEventType::RightMouseDown));
    let strokes = move || CGEventSource::counter_for_event_type(from, CGEventType::KeyDown);
    let (mut was, mut typed) = (clicks(), strokes());
    Some(Box::new(move || {
        let (keys, typing) = crate::show::keys_down(|k| named_key(k).or_else(|| letters.iter().find(|l| l.0 == k).map(|l| l.1)).is_some_and(|c| CGEventSource::key_state(from, c)));
        // a quick key can fall between two looks: the Mac counts them (without telling which)
        let n = strokes();
        let typing = typing || (keys.is_empty() && n != typed);
        typed = n;
        let p = CGEvent::new(None).map(|e| CGEvent::location(Some(&e))).unwrap_or(CGPoint::ZERO);
        let now = clicks();
        let mut i = crate::show::Input { x: p.x as i32, y: p.y as i32, left: now.0 != was.0, right: now.1 != was.1, keys, typing, ..Default::default() };
        was = now;
        if i.left || i.right {
            i.pid = windows().iter().find(|w| w.1 >= 0 && w.1 < 20 && inside(p, &w.2)).map_or(0, |w| w.0 as u32);
            i.window = i.pid as u64;
            i.own = i.pid == std::process::id();
        }
        i
    }))
}

// ------------------------------------------------------------------------------------------------- reading

fn get(e: &AXUIElement, what: &str) -> Option<CFRetained<CFType>> {
    let mut v: *const CFType = std::ptr::null();
    // SAFETY: `v` outlives the call; what it gives is ours to release
    unsafe {
        if e.copy_attribute_value(&CFString::from_str(what), NonNull::from(&mut v)) != AXError::Success { return None }
        NonNull::new(v.cast_mut()).map(|p| CFRetained::from_raw(p))
    }
}
fn text(e: &AXUIElement, what: &str) -> Option<String> {
    let v = get(e, what)?;
    v.downcast_ref::<CFString>().map(|s| s.to_string()).or_else(|| v.downcast_ref::<CFNumber>().and_then(|n| n.as_f64()).map(|n| n.to_string()))
}
fn on(e: &AXUIElement, what: &str) -> Option<bool> {
    get(e, what)?.downcast_ref::<CFBoolean>().map(|b| b.as_bool())
}
fn one(e: &AXUIElement, what: &str) -> Option<Ax> {
    get(e, what)?.downcast::<AXUIElement>().ok()
}
fn list(e: &AXUIElement, what: &str) -> Vec<Ax> {
    let Some(a) = get(e, what).and_then(|v| v.downcast::<CFArray>().ok()) else { return vec![] };
    // SAFETY: the array holds Core Foundation objects; each is kept before the array goes
    (0..a.count()).filter_map(|i| unsafe { NonNull::new(a.value_at_index(i).cast_mut().cast::<CFType>()).map(|p| CFRetained::retain(p)) }).filter_map(|v| v.downcast::<AXUIElement>().ok()).collect()
}
fn place_of(e: &AXUIElement) -> CGRect {
    let (mut at, mut size) = (CGPoint::ZERO, CGSize::ZERO);
    // SAFETY: each value is read into the type it says it is
    unsafe {
        if let Some(v) = get(e, "AXPosition").and_then(|v| v.downcast::<AXValue>().ok()) { v.value(AXValueType::CGPoint, NonNull::from(&mut at).cast()); }
        if let Some(v) = get(e, "AXSize").and_then(|v| v.downcast::<AXValue>().ok()) { v.value(AXValueType::CGSize, NonNull::from(&mut size).cast()); }
    }
    CGRect { origin: at, size }
}
fn middle(r: &CGRect) -> CGPoint {
    CGPoint { x: r.origin.x + r.size.width / 2.0, y: r.origin.y + r.size.height / 2.0 }
}
fn inside(p: CGPoint, r: &CGRect) -> bool {
    p.x >= r.origin.x && p.y >= r.origin.y && p.x < r.origin.x + r.size.width && p.y < r.origin.y + r.size.height
}
fn pid_of(e: &AXUIElement) -> i32 {
    let mut p = 0;
    unsafe { e.pid(NonNull::from(&mut p)) };
    p
}
fn act(e: &AXUIElement, what: &str) -> bool {
    unsafe { e.perform_action(&CFString::from_str(what)) == AXError::Success }
}
fn set(e: &AXUIElement, what: &str, v: bool) -> bool {
    unsafe { e.set_attribute_value(&CFString::from_str(what), CFBoolean::new(v)) == AXError::Success }
}
/// The marked part of a field's text, or where its cursor is (start, length), in UTF-16 units.
fn marked(e: &AXUIElement) -> Option<(usize, usize)> {
    let mut r = CFRange { location: 0, length: 0 };
    let v = get(e, "AXSelectedTextRange")?.downcast::<AXValue>().ok()?;
    // SAFETY: read into the type it says it is
    let ok = unsafe { v.value(AXValueType::CFRange, NonNull::from(&mut r).cast()) };
    ok.then_some((usize::try_from(r.location).ok()?, usize::try_from(r.length).ok()?))
}
/// What the field has between two places, if that isn't `words` but looks like them changed: macOS corrects what is typed
/// ("Ultron" becomes "Ultra"), and so do some programs. Anything of another length isn't ours to touch.
fn changed(all: &str, from: usize, to: usize, words: &str) -> Option<String> {
    let units: Vec<u16> = all.encode_utf16().collect();
    let got = String::from_utf16_lossy(units.get(from..to)?);
    let long = words.encode_utf16().count();
    (!got.is_empty() && got != words && (to - from).abs_diff(long) <= 8.max(long / 4)).then_some(got)
}
/// Puts back the words that were just typed from `from` up to the cursor, if they were changed on the way.
fn put_back(field: &AXUIElement, from: usize, words: &str) {
    let mut left = 2;
    for _ in 0..12 {
        sleep(100); // the correction comes a moment later, on a slow Mac more than half a second
        let Some((to, 0)) = marked(field) else { continue };
        if text(field, "AXValue").and_then(|all| changed(&all, from, to, words)).is_none() { continue }
        let mut r = CFRange { location: from as _, length: (to - from) as _ };
        // SAFETY: each value is of the type it says it is, and outlives the call
        let ok = unsafe {
            AXValue::new(AXValueType::CFRange, NonNull::from(&mut r).cast())
                .is_some_and(|v| field.set_attribute_value(&CFString::from_str("AXSelectedTextRange"), &v) == AXError::Success)
                && marked(field) == Some((from, to - from))
                && field.set_attribute_value(&CFString::from_str("AXSelectedText"), &CFString::from_str(words)) == AXError::Success
        };
        eprintln!("[hands] the Mac had changed what I wrote: {}", if ok { "put back" } else { "it doesn't let me put it back" });
        left -= 1;
        if !ok || left == 0 { return }
    }
}
/// What an item is called: by its title, else its description, else (texts) what it says.
fn name_of(e: &AXUIElement, role: &str) -> String {
    let some = |w: &str| text(e, w).filter(|t| !t.trim().is_empty());
    let name = if role == "text" { some("AXValue").or_else(|| some("AXTitle")) } else { some("AXTitle").or_else(|| some("AXDescription")).or_else(|| some("AXPlaceholderValue")).or_else(|| some("AXHelp")) };
    name.unwrap_or_default().trim().chars().take(300).collect()
}
fn role(role: &str, sub: &str) -> Option<&'static str> {
    Some(match (role, sub) {
        (_, "AXTabButton") => "tab",
        ("AXButton" | "AXMenuButton" | "AXDisclosureTriangle", _) => "button",
        ("AXTextField", _) => "edit",
        ("AXTextArea", _) => "document",
        ("AXStaticText", _) => "text",
        ("AXLink", _) => "link",
        ("AXCheckBox", _) => "checkbox",
        ("AXRadioButton", _) => "radio button",
        ("AXPopUpButton" | "AXComboBox", _) => "combo box",
        ("AXMenuItem" | "AXMenuBarItem", _) => "menu item",
        ("AXSlider", _) => "slider",
        ("AXIncrementor", _) => "spinner",
        ("AXImage", _) => "image",
        ("AXRow", _) => "row",
        ("AXColumn", _) => "column",
        _ => return None,
    })
}

/// The windows on the screen, the front one first: (its program, its layer, its place).
fn windows() -> Vec<(i32, i64, CGRect)> {
    let Some(all) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements, kCGNullWindowID) else { return vec![] };
    // SAFETY: Apple's list holds one dictionary per window, with these keys and types (each is checked again below)
    unsafe {
        (0..all.count()).filter_map(|i| {
            let d = &*NonNull::new(all.value_at_index(i).cast_mut().cast::<CFDictionary>())?.as_ptr();
            let v = |k: &CFString| NonNull::new(d.value((k as *const CFString).cast()).cast_mut().cast::<CFType>()).map(|p| p.as_ref());
            let n = |k: &CFString| v(k)?.downcast_ref::<CFNumber>()?.as_i64();
            let mut r = CGRect::ZERO;
            CGRectMakeWithDictionaryRepresentation(v(kCGWindowBounds)?.downcast_ref::<CFDictionary>(), &mut r);
            Some((n(kCGWindowOwnerPID)? as i32, n(kCGWindowLayer)?, r))
        }).collect()
    }
}

// ------------------------------------------------------------------------------------------------- the keys

/// The Mac's numbers for the keys without a sign.
fn named_key(vk: u8) -> Option<u16> {
    Some(match vk {
        0x11 => 59, 0x10 => 56, 0x12 => 58, 0x5B => 55, 0x0D => 36, 0x1B => 53, 0x09 => 48, 0x20 => 49, 0x08 => 51, 0x2E => 117,
        0x26 => 126, 0x28 => 125, 0x25 => 123, 0x27 => 124, 0x24 => 115, 0x23 => 119, 0x21 => 116, 0x22 => 121,
        0x70..=0x7B => [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111][vk as usize - 0x70],
        _ => return None,
    })
}
/// Where the letters and digits are on an English keyboard.
const ENGLISH: &[u8; 51] = b"ASDFGHZXCV\0BQWERYT123465\097\080\0OU\0IP\0LJ\0K\0\0\0\0NM\0\0\0 ";

/// The key that gives a letter on the owner's keyboard: Cmd + A on a French one is not the same key as on an English one
/// (that one would be Cmd + Q).
fn letter_keys() -> Result<Vec<(u8, u16)>, String> {
    fn read() -> Vec<(u8, u16)> {
        let all: Vec<(u8, u16)> = (0..51u16).filter_map(|code| {
            let e = CGEvent::new_keyboard_event(None, code, true)?;
            CGEvent::set_flags(Some(&e), CGEventFlags(0));
            let (mut n, mut buf) = (0, [0u16; 4]);
            unsafe { CGEvent::keyboard_get_unicode_string(Some(&e), 4, &mut n, buf.as_mut_ptr()) };
            let c = (n == 1).then(|| char::from_u32(buf[0] as u32)).flatten().filter(|c| c.is_ascii_alphanumeric())?;
            Some((c.to_ascii_uppercase() as u8, code))
        }).collect();
        // a keyboard without our letters (Arabic, Russian...): macOS uses the English places for shortcuts
        if all.iter().filter(|k| k.0.is_ascii_alphabetic()).count() < 26 { ENGLISH.iter().enumerate().filter(|(_, c)| **c > 32).map(|(i, c)| (*c, i as u16)).collect() } else { all }
    }
    // macOS only answers about the keyboard on the main thread; when that one is busy, the keyboard is the one of the last time
    static LAST: parking_lot::Mutex<Vec<(u8, u16)>> = parking_lot::Mutex::new(vec![]);
    if MainThreadMarker::new().is_some() {
        let now = read();
        *LAST.lock() = now.clone();
        return Ok(now);
    }
    let last = LAST.lock().clone();
    let (tx, rx) = std::sync::mpsc::channel();
    dispatch2::DispatchQueue::main().exec_async(move || { let _ = tx.send(read()); });
    match rx.recv_timeout(Duration::from_millis(if last.is_empty() { 3000 } else { 300 })) {
        Ok(now) => { *LAST.lock() = now.clone(); Ok(now) }
        Err(_) if !last.is_empty() => Ok(last),
        Err(_) => Err("I can't read the keyboard".into()),
    }
}

fn key(code: u16, down: bool, flags: u64) -> Result<(), String> {
    let e = CGEvent::new_keyboard_event(None, code, down).ok_or("the Mac refused a key")?;
    CGEvent::set_flags(Some(&e), CGEventFlags(flags));
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
    sleep(8);
    Ok(())
}
fn mouse(kind: CGEventType, at: CGPoint, button: CGMouseButton, click: i64) -> Result<(), String> {
    let e = CGEvent::new_mouse_event(None, kind, at, button).ok_or("the Mac refused the mouse")?;
    CGEvent::set_integer_value_field(Some(&e), CGEventField::MouseEventClickState, click);
    CGEvent::set_flags(Some(&e), CGEventFlags(0));
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
    sleep(20);
    Ok(())
}

// ------------------------------------------------------------------------------------------------- a program without names

#[derive(Default)]
pub struct Sheet {
    pid: i32,
}
impl Sheet {
    pub fn new() -> Result<Self, String> {
        Desk::new().map(|_| Self::default())
    }
    fn check(&self) -> Result<(), String> {
        if Desk::has_keys() == self.pid { Ok(()) } else { Err("another window came in front".into()) }
    }
}
impl Canvas for Sheet {
    fn front(&mut self, pid: u32) -> Result<[i32; 4], String> {
        self.pid = pid as i32;
        for _ in 0..10 {
            if Desk::has_keys() == self.pid { break }
            if let Some(a) = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid) { a.activateWithOptions(NSApplicationActivationOptions::empty()); }
            sleep(200);
        }
        self.check()?;
        let r = windows().into_iter().filter(|w| w.0 == self.pid && w.1 == 0).map(|w| w.2).max_by(|a, b| (a.size.width * a.size.height).total_cmp(&(b.size.width * b.size.height))).ok_or("its window isn't there")?;
        Ok([r.origin.x as i32, r.origin.y as i32, r.size.width as i32, r.size.height as i32])
    }
    fn mouse(&self) -> (i32, i32) {
        let p = CGEvent::location(CGEvent::new(None).as_deref());
        (p.x as i32, p.y as i32)
    }
    fn point(&mut self, p: (i32, i32)) -> Result<(), String> {
        self.check()?;
        mouse(CGEventType::MouseMoved, CGPoint { x: p.0 as f64, y: p.1 as f64 }, CGMouseButton::Left, 0)
    }
    fn click(&mut self) -> Result<(), String> {
        self.check()?;
        let p = self.mouse();
        let p = CGPoint { x: p.0 as f64, y: p.1 as f64 };
        mouse(CGEventType::LeftMouseDown, p, CGMouseButton::Left, 1)?;
        mouse(CGEventType::LeftMouseUp, p, CGMouseButton::Left, 1)
    }
    fn press(&mut self, keys: &[u8]) -> Result<(), String> {
        self.check()?;
        press(keys)
    }
    fn write(&mut self, text: &str) -> Result<(), String> {
        let letters = letter_keys()?;
        for c in text.to_lowercase().chars() {
            self.check()?;
            // the number pad gives the same digits with every keyboard
            let code = match c {
                '0'..='7' => 82 + c as u16 - '0' as u16,
                '8' => 91,
                '9' => 92,
                '.' => 65,
                '-' => 78,
                ' ' => 49,
                _ => letters.iter().find(|l| l.0 as char == c.to_ascii_uppercase()).map(|l| l.1).ok_or("this keyboard doesn't have that key")?,
            };
            key(code, true, 0)?;
            key(code, false, 0)?;
            sleep(18);
        }
        Ok(())
    }
}

/// Keys held together.
fn press(keys: &[u8]) -> Result<(), String> {
    let letters = if keys.iter().any(|k| named_key(*k).is_none()) { letter_keys()? } else { vec![] };
    let codes: Vec<u16> = keys.iter().map(|k| named_key(*k).or_else(|| letters.iter().find(|l| l.0 == *k).map(|l| l.1))).collect::<Option<_>>().ok_or("this keyboard doesn't have that key")?;
    let mut flags = 0;
    for (vk, code) in keys.iter().zip(&codes) {
        flags |= match vk { 0x5B => 0x10_0008, 0x10 => 0x2_0002, 0x12 => 0x8_0020, 0x11 => 0x4_0001, 0x25..=0x28 => 0xA0_0000, 0x21..=0x24 | 0x2E | 0x70..=0x7B => 0x80_0000, _ => 0 };
        key(*code, true, flags)?;
    }
    for code in codes.iter().rev() { key(*code, false, 0)? }
    Ok(())
}

// ------------------------------------------------------------------------------------------------- the screen

impl Desk {
    pub fn new() -> Result<Self, String> {
        if !trusted(true) {
            return Err("macOS doesn't let me use the Mac yet: switch Ultron on in System Settings > Privacy & Security > Accessibility, then ask me again".into());
        }
        Ok(Self { window: None, seen: vec![], question: None })
    }

    /// The window the owner sees in front, Ultron's own left out.
    fn front() -> Option<(i32, Ax)> {
        let me = std::process::id() as i32;
        let pid = windows().iter().find(|w| w.1 == 0 && w.0 != me && w.2.size.width > 60.0 && w.2.size.height > 40.0)?.0;
        let app = unsafe { AXUIElement::new_application(pid) };
        unsafe { app.set_messaging_timeout(1.5) };
        let w = one(&app, "AXFocusedWindow").or_else(|| one(&app, "AXMainWindow")).or_else(|| list(&app, "AXWindows").into_iter().next())?;
        Some((pid, w))
    }

    fn read(&mut self, pid: i32, w: &Ax) -> Vec<Item> {
        let (start, mut looked, frame) = (Instant::now(), 0, place_of(w));
        let (mut items, mut seen): (Vec<Item>, Vec<Seen>) = (vec![], vec![]);
        let mut todo = list(w, "AXChildren");
        todo.reverse();
        // the menus at the top of the screen belong to the window in front; they come last, with what an open one holds
        let app = unsafe { AXUIElement::new_application(pid) };
        let menus = one(&app, "AXMenuBar").map(|m| list(&m, "AXChildren")).unwrap_or_default();
        let mut menus: Vec<Ax> = menus.into_iter().skip(1).rev().collect(); // (the first is the Apple menu)
        let mut in_menus = false;
        loop {
            let Some(n) = todo.pop().or_else(|| { in_menus = true; menus.pop() }) else { break };
            looked += 1;
            if looked > MAX_PARTS || start.elapsed() > READ_TIME || items.len() >= 200 { break }
            let (kind, sub) = (text(&n, "AXRole").unwrap_or_default(), text(&n, "AXSubrole").unwrap_or_default());
            let password = sub == "AXSecureTextField";
            // a closed menu says what it holds too: only an open one is on the screen
            let closed = matches!(&kind[..], "AXMenuBarItem" | "AXMenuItem" | "AXPopUpButton" | "AXMenuButton") && on(&n, "AXSelected") != Some(true);
            if !password && !closed && !matches!(&kind[..], "AXTextField" | "AXTextArea" | "AXStaticText") {
                let mut kids = list(&n, "AXChildren");
                kids.reverse();
                if in_menus { menus.extend(kids) } else { todo.extend(kids) }
            }
            let Some(role) = role(&kind, &sub) else { continue };
            let name = name_of(&n, role);
            let at = place_of(&n);
            // scrolled away, or nothing to call it by
            if at.size.width <= 0.0 || at.size.height <= 0.0 || !in_menus && !inside(middle(&at), &frame) || name.is_empty() && ["text", "image", "row", "column", "menu item"].contains(&role) { continue }
            if role == "text" && items.last().is_some_and(|l| l.name == name) { continue }
            let value = if !password && ["edit", "document", "combo box", "spinner"].contains(&role) { text(&n, "AXValue").unwrap_or_default().chars().take(2000).collect() } else { String::new() };
            items.push(Item { role: role.into(), name: name.clone(), value, password, focused: on(&n, "AXFocused") == Some(true), enabled: on(&n, "AXEnabled") != Some(false) });
            seen.push(Seen { node: n, name, at });
        }
        self.seen = seen;
        items
    }

    /// The window read last must still be in front (a pop-up may have come, or the owner clicked elsewhere).
    fn ready(&self) -> Result<(), String> {
        let (pid, w) = self.window.as_ref().ok_or("look first")?;
        let (p, now) = Self::front().ok_or("no window is open")?;
        if p != *pid || now != *w { return Err("another window came in front; look again".into()) }
        if Self::has_keys() != *pid {
            // this one has the keyboard's attention, not Ultron's bar
            if let Some(a) = NSRunningApplication::runningApplicationWithProcessIdentifier(*pid) { a.activateWithOptions(NSApplicationActivationOptions::empty()); }
            act(w, "AXRaise");
            for _ in 0..10 {
                sleep(80);
                if Self::has_keys() == *pid { return Ok(()) }
            }
            return Err("the window couldn't be brought in front".into());
        }
        Ok(())
    }
    /// Which program gets the keys now.
    fn has_keys() -> i32 {
        let all = unsafe { AXUIElement::new_system_wide() };
        one(&all, "AXFocusedApplication").map(|a| pid_of(&a)).unwrap_or(0)
    }

    /// The middle of item `n`, if it's still the same thing at the same place.
    fn place(&self, n: usize) -> Result<(CGPoint, &Seen), String> {
        let s = self.seen.get(n).ok_or("that item is gone")?;
        let kind = role(&text(&s.node, "AXRole").ok_or("that item is gone")?, &text(&s.node, "AXSubrole").unwrap_or_default()).unwrap_or("");
        let at = place_of(&s.node);
        if name_of(&s.node, kind) != s.name || (at.origin.x - s.at.origin.x).abs() > 6.0 || (at.origin.y - s.at.origin.y).abs() > 6.0 {
            return Err("the screen changed; look again".into());
        }
        Ok((middle(&at), s))
    }
    /// Another program that covers this place (Ultron's bar, for example). macOS says what is under the pointer; the list of windows
    /// alone doesn't: the Dock has one as large as the screen, empty almost everywhere.
    fn covered(&self, p: CGPoint) -> Result<(), String> {
        let pid = self.window.as_ref().map_or(0, |w| w.0);
        let all = unsafe { AXUIElement::new_system_wide() };
        let mut e: *const AXUIElement = std::ptr::null();
        // SAFETY: `e` outlives the call; what it gives is ours to release
        let there = unsafe {
            if all.copy_element_at_position(p.x as f32, p.y as f32, NonNull::from(&mut e)) == AXError::Success { NonNull::new(e.cast_mut()).map(|e| pid_of(&CFRetained::from_raw(e))) } else { None }
        };
        let there = there.or_else(|| windows().iter().find(|w| w.1 == 0 && inside(p, &w.2)).map(|w| w.0)).unwrap_or(pid);
        // (a browser's pages belong to helpers without a window: they cover nothing)
        if there == pid || !windows().iter().any(|w| w.0 == there && inside(p, &w.2)) { return Ok(()) }
        let who = NSRunningApplication::runningApplicationWithProcessIdentifier(there).and_then(|a| called(&a)).map_or("something".into(), |a| a.0);
        Err(format!("{who} covers it"))
    }
}

impl Screen for Desk {
    fn look(&mut self) -> Result<View, String> {
        let (pid, w) = Self::front().ok_or("no window is open")?;
        self.window = Some((pid, w.clone()));
        let mut items = self.read(pid, &w);
        if items.iter().filter(|i| i.role != "menu item").count() < 8 {
            // Chrome and the programs made with it only describe their pages once somebody asks
            let app = unsafe { AXUIElement::new_application(pid) };
            if set(&app, "AXManualAccessibility", true) || text(&w, "AXTitle").is_some_and(|t| t.contains("Chrom")) && set(&app, "AXEnhancedUserInterface", true) {
                sleep(900);
                items = self.read(pid, &w);
            }
        }
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid).and_then(|a| called(&a)).map(|a| a.0).unwrap_or_else(|| "?".into()).to_lowercase();
        Ok(View { app, title: text(&w, "AXTitle").unwrap_or_default(), items })
    }

    fn click(&mut self, n: usize, how: Click) -> Result<(), String> {
        self.ready()?;
        let (p, s) = self.place(n)?;
        if let Err(e) = self.covered(p) {
            if how != Click::Right && act(&s.node, "AXPress") { return Ok(()) }
            return Err(e);
        }
        mouse(CGEventType::MouseMoved, p, CGMouseButton::Left, 0)?;
        sleep(40);
        let (down, up, b) = if how == Click::Right { (CGEventType::RightMouseDown, CGEventType::RightMouseUp, CGMouseButton::Right) }
            else { (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, CGMouseButton::Left) };
        for i in 1..=if how == Click::Double { 2 } else { 1 } {
            mouse(down, p, b, i)?;
            mouse(up, p, b, i)?;
        }
        Ok(())
    }

    fn type_text(&mut self, n: Option<usize>, words: &str, replace: bool) -> Result<(), String> {
        self.ready()?;
        if let Some(n) = n {
            let (_, s) = self.place(n)?;
            if !set(&s.node, "AXFocused", true) { self.click(n, Click::Left)? }
            sleep(120);
        }
        let (pid, _) = *self.window.as_ref().ok_or("look first")?;
        // the field that really has the cursor is what counts, whatever the list said
        let app = unsafe { AXUIElement::new_application(pid) };
        let field = one(&app, "AXFocusedUIElement");
        if field.as_ref().and_then(|f| text(f, "AXSubrole")).as_deref() == Some("AXSecureTextField") {
            return Err("not allowed: this is a password field".into());
        }
        if replace { self.keys(&[0x5B, b'A'])? }
        let from = field.as_ref().and_then(|f| marked(f)).map(|m| m.0);
        for (i, line) in words.split('\n').enumerate() {
            if i > 0 {
                key(36, true, 0)?;
                key(36, false, 0)?;
            }
            let all: Vec<char> = line.chars().collect();
            for part in all.chunks(16) {
                // the owner clicked somewhere else: don't type there
                if Self::has_keys() != pid { return Err("another window came in front while typing; look again".into()) }
                let units: Vec<u16> = part.iter().collect::<String>().encode_utf16().collect();
                for down in [true, false] {
                    let e = CGEvent::new_keyboard_event(None, 0, down).ok_or("the Mac refused a key")?;
                    CGEvent::set_flags(Some(&e), CGEventFlags(0));
                    // SAFETY: the length is the one of `units`, which outlives the call
                    unsafe { CGEvent::keyboard_set_unicode_string(Some(&e), units.len() as _, units.as_ptr()) };
                    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
                    sleep(15);
                }
            }
        }
        if let (Some(f), Some(from), true) = (&field, from, Self::has_keys() == pid) { put_back(f, from, words) }
        Ok(())
    }

    fn keys(&mut self, keys: &[u8]) -> Result<(), String> {
        self.ready()?;
        press(keys)?;
        sleep(80);
        Ok(())
    }

    fn scroll(&mut self, n: Option<usize>, down: bool) -> Result<(), String> {
        self.ready()?;
        let p = match n { Some(n) => self.place(n)?.0, None => middle(&place_of(&self.window.as_ref().ok_or("look first")?.1)) };
        self.covered(p)?;
        mouse(CGEventType::MouseMoved, p, CGMouseButton::Left, 0)?;
        for _ in 0..5 {
            let e = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 1, if down { -3 } else { 3 }, 0, 0).ok_or("the Mac refused the mouse")?;
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
            sleep(30);
        }
        Ok(())
    }

    fn places(&self) -> Vec<[i32; 4]> {
        self.seen.iter().map(|s| [s.at.origin.x as i32, s.at.origin.y as i32, s.at.size.width as i32, s.at.size.height as i32]).collect()
    }
    fn window(&self) -> (u64, u32) {
        self.window.as_ref().map_or((0, 0), |w| (w.0 as u64, w.0 as u32))
    }
    fn field(&mut self) -> Option<Item> {
        let app = unsafe { AXUIElement::new_application(self.window.as_ref()?.0) };
        let f = one(&app, "AXFocusedUIElement")?;
        let sub = text(&f, "AXSubrole").unwrap_or_default();
        let role = role(&text(&f, "AXRole")?, &sub)?;
        let password = sub == "AXSecureTextField";
        let value = if password { String::new() } else { text(&f, "AXValue").unwrap_or_default().chars().take(2000).collect() };
        Some(Item { role: role.into(), name: name_of(&f, role), value, password, focused: true, enabled: true })
    }

    fn show_question(&mut self, title: &str, text: &str) {
        self.question = Dialog::open(title, text, true);
    }
    fn answered(&mut self) -> Option<bool> {
        self.question.as_mut()?.answer()
    }
    fn hide_question(&mut self) {
        if self.question.take().is_some() { sleep(300) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_his_own_words_are_put_back() {
        let was = |all: &str, from, to, words: &str| changed(all, from, to, words);
        assert_eq!(was("Hello, it's Ultra.", 0, 18, "Hello, it's Ultron.").as_deref(), Some("Hello, it's Ultra."));
        assert_eq!(was("Hello, it's Ultron.", 0, 19, "Hello, it's Ultron."), None);
        // after the owner's own text, accents counted as the Mac counts them
        assert_eq!(was("Été 🙂 the end", 7, 10, "teh").as_deref(), Some("the"));
        // sent already (an empty field), the cursor elsewhere, or much more than he wrote
        assert_eq!(was("", 0, 0, "Hello"), None);
        assert_eq!(was("Hello", 3, 9, "Hello"), None);
        assert_eq!(was(&"x".repeat(60), 0, 60, "Hello"), None);
    }
    #[test]
    fn english_places() {
        let at = |c: u8| ENGLISH.iter().position(|x| *x == c);
        assert_eq!((at(b'A'), at(b'Q'), at(b'C'), at(b'V'), at(b'L'), at(b'N'), at(b'M')), (Some(0), Some(12), Some(8), Some(9), Some(37), Some(45), Some(46)));
        assert_eq!((at(b'1'), at(b'0'), at(b'9'), at(b'O'), at(b'P'), at(b'K')), (Some(18), Some(29), Some(25), Some(31), Some(35), Some(40)));
        assert!((b'A'..=b'Z').chain(b'0'..=b'9').all(|c| at(c).is_some()));
    }
}
