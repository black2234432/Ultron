//! hands.rs on Windows: reads the window in front with UI Automation (what screen readers use), moves the mouse and
//! types with SendInput. Ultron's own windows are never read or clicked.
use crate::hands::{Canvas, Click, Item, Screen, View};
use std::sync::mpsc;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn esc_down() -> bool {
    // SAFETY: reads one key's state.
    unsafe { GetAsyncKeyState(0x1B) as u16 & 0x8000 != 0 }
}

/// For show.rs. Letters are only looked at with ctrl, alt or win held; without them, only that something is being typed.
pub fn eyes() -> Option<crate::show::Eyes> {
    Some(Box::new(|| {
        // SAFETY: reads the state of one key. The lowest bit: pressed since the last look, for taps shorter than that.
        let now = |k: u8| unsafe { GetAsyncKeyState(k as i32) as u16 & 0x8000 != 0 };
        let tap = |k: u8| unsafe { GetAsyncKeyState(k as i32) as u16 & 0x8001 != 0 };
        let (keys, typing) = crate::show::keys_down(|k| match k { 0x5B => now(0x5B) || now(0x5C), 0x10..=0x12 => now(k), _ => tap(k) });
        let mut p = POINT::default();
        // SAFETY: writes one point.
        let _ = unsafe { GetCursorPos(&mut p) };
        // the owner may have swapped the buttons
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let (a, b) = (tap(1), tap(2));
        let mut i = crate::show::Input { x: p.x, y: p.y, left: if swapped { b } else { a }, right: if swapped { a } else { b }, keys, typing, ..Default::default() };
        if i.left || i.right {
            // SAFETY: a window handle is only looked at.
            let w = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
            i.window = w.0 as u64;
            i.pid = pid_of(w);
            i.own = i.pid == std::process::id();
        }
        i
    }))
}

struct Seen {
    el: IUIAutomationElement,
    name: String,
    at: RECT,
}

pub struct Desk {
    ui: IUIAutomation,
    window: HWND,
    seen: Vec<Seen>,
    question: Option<(String, mpsc::Receiver<bool>)>,
}

type W<T> = windows::core::Result<T>;
fn e(x: windows::core::Error) -> String {
    x.message()
}

fn role(t: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    #[allow(non_upper_case_globals)]
    Some(match t {
        UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => "button",
        UIA_EditControlTypeId => "edit",
        UIA_DocumentControlTypeId => "document",
        UIA_HyperlinkControlTypeId => "link",
        UIA_TextControlTypeId => "text",
        UIA_CheckBoxControlTypeId => "checkbox",
        UIA_RadioButtonControlTypeId => "radio button",
        UIA_ComboBoxControlTypeId => "combo box",
        UIA_ListItemControlTypeId => "list item",
        UIA_DataItemControlTypeId => "row",
        UIA_TreeItemControlTypeId => "tree item",
        UIA_MenuItemControlTypeId => "menu item",
        UIA_TabItemControlTypeId => "tab",
        UIA_SliderControlTypeId => "slider",
        UIA_SpinnerControlTypeId => "spinner",
        UIA_ImageControlTypeId => "image",
        UIA_HeaderItemControlTypeId => "column",
        _ => return None,
    })
}

fn title_of(w: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { GetWindowTextW(w, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn pid_of(w: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: writes one number.
    unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
    pid
}

fn program_of(w: HWND) -> String {
    path_of(w).rsplit('\\').next().unwrap_or("?").to_lowercase()
}

fn path_of(w: HWND) -> String {
    // SAFETY: the handle is closed, the buffer outlives the call and its length is given.
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid_of(w)) else { return "?".into() };
        let (mut buf, mut len) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        if ok.is_err() { return "?".into() }
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

/// The window the owner sees in front, Ultron's own (the bar stays on top) left out.
fn front() -> Option<HWND> {
    // SAFETY: window handles are only looked at; a closed one gives errors, not crashes.
    unsafe {
        let mine = GetCurrentProcessId();
        let usable = |w: HWND| {
            let mut r = RECT::default();
            IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() && pid_of(w) != mine && GetWindowRect(w, &mut r).is_ok()
                && r.right - r.left > 40 && r.bottom - r.top > 30
        };
        let f = GetForegroundWindow();
        if !f.is_invalid() && usable(f) {
            return Some(f);
        }
        let mut w = GetTopWindow(None).ok()?;
        loop {
            if usable(w) && !title_of(w).is_empty() && GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0 {
                return Some(w);
            }
            w = GetWindow(w, GW_HWNDNEXT).ok()?;
        }
    }
}

fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}
fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}
fn send(list: &[INPUT]) -> Result<(), String> {
    // SAFETY: a slice of complete INPUT records and their size.
    let n = unsafe { SendInput(list, std::mem::size_of::<INPUT>() as i32) };
    if n as usize == list.len() { Ok(()) } else { Err("Windows refused it (the window may run as administrator)".into()) }
}
fn extended(vk: u8) -> KEYBD_EVENT_FLAGS {
    if matches!(vk, 0x21..=0x28 | 0x2E | 0x5B) { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) }
}
fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

// ------------------------------------------------------------------------------------------------- a program without names

/// Brings a window in front, and says if it worked.
fn raise(w: HWND) -> bool {
    // SAFETY: brings a window forward; when Windows refuses, the last line says so.
    unsafe {
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
            sleep(300);
        }
        if GetForegroundWindow() != w {
            let _ = SetForegroundWindow(w);
            sleep(200);
        }
        if GetForegroundWindow() != w {
            // Windows only lets the program in use do this: a tap on Alt makes it Ultron
            let _ = send(&[key(0x12, 0, KEYBD_EVENT_FLAGS(0)), key(0x12, 0, KEYEVENTF_KEYUP)]);
            let _ = SetForegroundWindow(w);
            sleep(200);
        }
        GetForegroundWindow() == w
    }
}

#[derive(Default)]
pub struct Sheet {
    window: HWND,
}
impl Sheet {
    fn check(&self) -> Result<(), String> {
        // SAFETY: reads which window is in front.
        if unsafe { GetForegroundWindow() } == self.window { Ok(()) } else { Err("another window came in front".into()) }
    }
    /// One key, with its place on the keyboard too: Blender reads that for Shift and Ctrl.
    fn one(vk: u16, up: bool) -> Result<(), String> {
        // SAFETY: looks up a number.
        let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
        let r = send(&[key(vk, scan, extended(vk as u8) | if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) })]);
        sleep(12);
        r
    }
}
impl Canvas for Sheet {
    fn front(&mut self, pid: u32) -> Result<[i32; 4], String> {
        let mut best: Option<(i32, HWND)> = None;
        // SAFETY: window handles are only looked at; a closed one gives errors, not crashes.
        unsafe {
            let mut w = GetTopWindow(None).map_err(e)?;
            loop {
                let mut r = RECT::default();
                if pid_of(w) == pid && IsWindowVisible(w).as_bool() && GetWindowRect(w, &mut r).is_ok() {
                    let size = if IsIconic(w).as_bool() { 1 } else { (r.right - r.left) * (r.bottom - r.top) };
                    if best.is_none_or(|b| size > b.0) { best = Some((size, w)) }
                }
                let Ok(next) = GetWindow(w, GW_HWNDNEXT) else { break };
                w = next;
            }
        }
        self.window = best.ok_or("its window isn't there")?.1;
        if !raise(self.window) { return Err("the window couldn't be brought in front".into()) }
        let (mut r, mut p) = (RECT::default(), POINT::default());
        // SAFETY: writes the two records.
        unsafe {
            GetClientRect(self.window, &mut r).map_err(e)?;
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(self.window, &mut p);
        }
        Ok([p.x, p.y, r.right, r.bottom])
    }
    fn mouse(&self) -> (i32, i32) {
        let mut p = POINT::default();
        // SAFETY: writes one record.
        let _ = unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }
    fn point(&mut self, p: (i32, i32)) -> Result<(), String> {
        self.check()?;
        // SAFETY: plain numbers.
        unsafe { SetCursorPos(p.0, p.1) }.map_err(e)
    }
    fn click(&mut self) -> Result<(), String> {
        self.check()?;
        send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)])?;
        sleep(40);
        send(&[mouse(MOUSEEVENTF_LEFTUP, 0)])
    }
    fn press(&mut self, keys: &[u8]) -> Result<(), String> {
        self.check()?;
        let mut r = Ok(());
        for k in keys { r = r.and(Self::one(*k as u16, false)) }
        for k in keys.iter().rev() { r = r.and(Self::one(*k as u16, true)) }
        r
    }
    fn write(&mut self, text: &str) -> Result<(), String> {
        for c in text.chars() {
            self.check()?;
            // the number pad gives the same digits with every keyboard (AZERTY needs Shift for the others)
            let vk = match c {
                '0'..='9' => 0x60 + c as u16 - '0' as u16,
                '.' => 0x6E,
                '-' => 0x6D,
                ' ' => 0x20,
                'a'..='z' | 'A'..='Z' => c.to_ascii_uppercase() as u16,
                _ => 0,
            };
            if vk != 0 {
                Self::one(vk, false)?;
                Self::one(vk, true)?;
            } else {
                let mut units = [0; 2];
                for u in c.encode_utf16(&mut units) { send(&[key(0, *u, KEYEVENTF_UNICODE), key(0, *u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])? }
            }
            sleep(12);
        }
        Ok(())
    }
}

impl Desk {
    pub fn new() -> Result<Self, String> {
        // SAFETY: COM is started on this thread, which keeps the object to itself.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(e)?;
            Ok(Self { ui, window: HWND::default(), seen: vec![], question: None })
        }
    }

    /// Everything readable in the window, in one go (one call per item would take seconds).
    fn read(&mut self, w: HWND) -> W<Vec<Item>> {
        // SAFETY: COM calls on objects this thread made.
        unsafe {
            let cache = self.ui.CreateCacheRequest()?;
            for p in [UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsPasswordPropertyId,
                      UIA_HasKeyboardFocusPropertyId, UIA_IsEnabledPropertyId, UIA_ValueValuePropertyId] {
                cache.AddProperty(p)?;
            }
            let on_screen = self.ui.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &false.into())?;
            let shown = self.ui.CreateAndCondition(&on_screen, &self.ui.ControlViewCondition()?)?;
            let list = self.ui.ElementFromHandle(w)?.FindAllBuildCache(TreeScope_Descendants, &shown, &cache)?;
            let (mut items, mut seen) = (vec![], vec![]);
            for i in 0..list.Length()?.min(3000) {
                let el = list.GetElement(i)?;
                let Ok(kind) = el.CachedControlType() else { continue };
                let Some(role) = role(kind) else { continue };
                let name = el.CachedName().map(|b| b.to_string()).unwrap_or_default();
                let at = el.CachedBoundingRectangle().unwrap_or_default();
                if at.right <= at.left || at.bottom <= at.top || name.trim().is_empty() && ["text", "image", "row", "list item"].contains(&role) {
                    continue;
                }
                // a button's own label comes again as a text inside it
                if role == "text" && items.last().is_some_and(|l: &Item| l.name == name) {
                    continue;
                }
                let password = el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false);
                let mut value = String::new();
                if !password && ["edit", "document", "combo box", "slider", "spinner"].contains(&role) {
                    value = el.GetCachedPropertyValue(UIA_ValueValuePropertyId).ok().and_then(|v| windows::core::BSTR::try_from(&v).ok())
                        .map(|b| b.to_string()).unwrap_or_default();
                    if value.is_empty() && role == "document" {
                        value = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).and_then(|t| t.DocumentRange()).and_then(|r| r.GetText(2000))
                            .map(|b| b.to_string()).unwrap_or_default();
                    }
                }
                items.push(Item {
                    role: role.into(), value, password, name: name.clone(),
                    focused: el.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false),
                    enabled: el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
                });
                seen.push(Seen { el, name, at });
                if items.len() >= 200 { break }
            }
            self.seen = seen;
            Ok(items)
        }
    }

    /// The window read last must still be in front (a pop-up may have come, or the owner clicked elsewhere).
    fn ready(&self) -> Result<(), String> {
        if front() != Some(self.window) {
            return Err("another window came in front; look again".into());
        }
        if raise(self.window) { Ok(()) } else { Err("the window couldn't be brought in front".into()) }
    }

    /// The middle of item `n`, if it's still the same thing at the same place.
    fn place(&self, n: usize) -> Result<(POINT, &Seen), String> {
        let s = self.seen.get(n).ok_or("that item is gone")?;
        // SAFETY: COM calls on an element this thread holds.
        let (name, at) = unsafe { (s.el.CurrentName().map(|b| b.to_string()).map_err(|_| "that item is gone")?, s.el.CurrentBoundingRectangle().map_err(e)?) };
        if name != s.name || (at.left - s.at.left).abs() > 6 || (at.top - s.at.top).abs() > 6 {
            return Err("the screen changed; look again".into());
        }
        Ok((POINT { x: (at.left + at.right) / 2, y: (at.top + at.bottom) / 2 }, s))
    }

    /// Moves the mouse there. false: something else covers that place (Ultron's bar, for example).
    fn point(&self, p: POINT) -> Result<bool, String> {
        // SAFETY: plain calls with numbers and handles.
        unsafe {
            if GetAncestor(WindowFromPoint(p), GA_ROOT) != GetAncestor(self.window, GA_ROOT) {
                return Ok(false);
            }
            SetCursorPos(p.x, p.y).map_err(e)?;
        }
        sleep(60);
        Ok(true)
    }
}

impl Screen for Desk {
    fn look(&mut self) -> Result<View, String> {
        let w = front().ok_or("no window is open")?;
        self.window = w;
        let mut items = self.read(w).map_err(e)?;
        if items.len() < 8 {
            sleep(900); // browsers only describe their pages once somebody asks
            items = self.read(w).map_err(e)?;
        }
        Ok(View { app: program_of(w), title: title_of(w), items })
    }

    fn click(&mut self, n: usize, how: Click) -> Result<(), String> {
        self.ready()?;
        let (p, s) = self.place(n)?;
        if !self.point(p)? {
            if how != Click::Left {
                return Err("something covers it".into());
            }
            // SAFETY: a COM call on an element this thread holds.
            return unsafe { s.el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).and_then(|i| i.Invoke()) }.map_err(|_| "something covers it".into());
        }
        let (down, up) = if how == Click::Right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
        for _ in 0..if how == Click::Double { 2 } else { 1 } {
            send(&[mouse(down, 0), mouse(up, 0)])?;
            sleep(50);
        }
        Ok(())
    }

    fn type_text(&mut self, n: Option<usize>, text: &str, replace: bool) -> Result<(), String> {
        self.ready()?;
        if let Some(n) = n {
            let (p, s) = self.place(n)?;
            // SAFETY: a COM call on an element this thread holds.
            if unsafe { s.el.SetFocus() }.is_err() && self.point(p)? {
                send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0), mouse(MOUSEEVENTF_LEFTUP, 0)])?;
            }
            sleep(120);
        }
        // the field that really has the cursor is what counts, whatever the list said
        // SAFETY: COM calls on this thread's objects.
        if unsafe { self.ui.GetFocusedElement().and_then(|f| f.CurrentIsPassword()) }.is_ok_and(|b| b.as_bool()) {
            return Err("not allowed: this is a password field".into());
        }
        if replace {
            self.keys(&[0x11, b'A'])?;
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                send(&[key(0x0D, 0, KEYBD_EVENT_FLAGS(0)), key(0x0D, 0, KEYEVENTF_KEYUP)])?;
            }
            let units: Vec<u16> = line.encode_utf16().collect();
            for part in units.chunks(20) {
                // the owner clicked somewhere else: don't type there
                // SAFETY: reads which window is in front.
                if unsafe { GetForegroundWindow() } != self.window {
                    return Err("another window came in front while typing; look again".into());
                }
                let list: Vec<INPUT> = part.iter().flat_map(|u| [key(0, *u, KEYEVENTF_UNICODE), key(0, *u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]).collect();
                send(&list)?;
                sleep(15);
            }
        }
        Ok(())
    }

    fn keys(&mut self, keys: &[u8]) -> Result<(), String> {
        self.ready()?;
        let down = keys.iter().map(|k| key(*k as u16, 0, extended(*k)));
        let up = keys.iter().rev().map(|k| key(*k as u16, 0, extended(*k) | KEYEVENTF_KEYUP));
        send(&down.chain(up).collect::<Vec<_>>())?;
        sleep(80);
        Ok(())
    }

    fn scroll(&mut self, n: Option<usize>, down: bool) -> Result<(), String> {
        self.ready()?;
        let p = match n {
            Some(n) => self.place(n)?.0,
            None => {
                let mut r = RECT::default();
                // SAFETY: writes one rectangle.
                unsafe { GetWindowRect(self.window, &mut r) }.map_err(e)?;
                POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }
            }
        };
        if !self.point(p)? {
            return Err("something covers it".into());
        }
        send(&[mouse(MOUSEEVENTF_WHEEL, if down { -120 * 5 } else { 120 * 5 })])
    }

    fn places(&self) -> Vec<[i32; 4]> {
        self.seen.iter().map(|s| [s.at.left, s.at.top, s.at.right - s.at.left, s.at.bottom - s.at.top]).collect()
    }
    fn window(&self) -> (u64, u32) {
        (self.window.0 as u64, pid_of(self.window))
    }
    fn field(&mut self) -> Option<Item> {
        // SAFETY: COM calls on this thread's objects.
        unsafe {
            let f = self.ui.GetFocusedElement().ok()?;
            if f.CurrentProcessId().ok()? as u32 == GetCurrentProcessId() { return None }
            let role = role(f.CurrentControlType().ok()?)?;
            let password = f.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true);
            let mut value = String::new();
            if !password {
                value = f.GetCurrentPropertyValue(UIA_ValueValuePropertyId).ok().and_then(|v| windows::core::BSTR::try_from(&v).ok()).map(|b| b.to_string()).unwrap_or_default();
                if value.is_empty() && role == "document" {
                    value = f.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).and_then(|t| t.DocumentRange()).and_then(|r| r.GetText(2000)).map(|b| b.to_string()).unwrap_or_default();
                }
            }
            Some(Item { role: role.into(), name: f.CurrentName().map(|b| b.to_string()).unwrap_or_default(), value, password, focused: true, enabled: true })
        }
    }

    fn show_question(&mut self, title: &str, text: &str) {
        // its own title, so the box can be found and closed when the answer comes from the chat, the voice or the phone
        let title = format!("{title} · {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() % 100_000).unwrap_or(0));
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (t, x) = (wide(&title), wide(text));
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new().name("hands-question".into()).spawn(move || {
            // SAFETY: both strings end with 0 and outlive the call. "No" is the button already chosen.
            let r = unsafe { MessageBoxW(None, PCWSTR(x.as_ptr()), PCWSTR(t.as_ptr()),
                                         MB_YESNO | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND | MB_DEFBUTTON2) };
            let _ = tx.send(r == IDYES);
        });
        self.question = Some((title, rx));
    }

    fn answered(&mut self) -> Option<bool> {
        self.question.as_ref()?.1.try_recv().ok()
    }

    fn hide_question(&mut self) {
        let Some((title, rx)) = self.question.take() else { return };
        let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        // SAFETY: the title ends with 0; the message only goes to Ultron's own box.
        unsafe {
            if let Ok(w) = FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) {
                if pid_of(w) == GetCurrentProcessId() {
                    let _ = PostMessageW(Some(w), WM_COMMAND, WPARAM(IDNO.0 as usize), LPARAM(0));
                    let _ = rx.recv_timeout(Duration::from_secs(1));
                }
            }
        }
        sleep(200);
    }
}

// ------------------------------------------------------------------------------------------------- learning (teacher.rs)

/// Seconds since the last key press or mouse move, anywhere.
pub fn idle_seconds() -> f64 {
    let mut i = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: fills one struct whose size is given.
    unsafe {
        if !GetLastInputInfo(&mut i).as_bool() { return 0.0 }
        // (both count milliseconds and start again after 49 days)
        windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(i.dwTime) as f64 / 1000.0
    }
}

/// The program the owner is using: (name, file). Its title and what is in it are not read.
pub fn front_app() -> Option<(String, String)> {
    // SAFETY: a window handle is only looked at.
    let w = unsafe { GetForegroundWindow() };
    if w.is_invalid() { return None }
    let path = path_of(w);
    Some((path.rsplit('\\').next()?.to_string(), path))
}

/// The PC doesn't go to sleep while this thread studies (the screen may turn off).
pub fn keep_awake(on: bool) {
    use windows::Win32::System::Power::*;
    // SAFETY: a flag for this thread; Windows drops it when the thread ends.
    unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
}

/// The laptop's battery. None: there is none.
pub fn power() -> Option<crate::ultron::around::Power> {
    use windows::Win32::System::Power::*;
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: fills one struct.
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    // (flag 128: no battery; 255: Windows doesn't know)
    if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 { return None }
    Some(crate::ultron::around::Power { plugged: s.ACLineStatus != 0, percent: s.BatteryLifePercent as u32 })
}

/// Is there a way out of this PC at all? Windows knows it; nothing is sent. When it doesn't say: yes.
pub fn network() -> bool {
    use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager, NLM_CONNECTIVITY_DISCONNECTED};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
    // (a thread of its own: COM belongs to a thread, and others may use it differently)
    std::thread::spawn(|| {
        // SAFETY: COM is started and ended on this thread, and the manager is let go before.
        unsafe {
            let started = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let said = CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL).and_then(|m| m.GetConnectivity());
            if started { CoUninitialize() }
            said.map_or(true, |c| c != NLM_CONNECTIVITY_DISCONNECTED)
        }
    }).join().unwrap_or(true)
}
