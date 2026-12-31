//! Linux: volume, media keys, screenshots, closing apps (pc.rs), and what the training mode looks at (platform.rs).
//! Works with X11 and Wayland, PipeWire and PulseAudio, GNOME, KDE and the others; what a desktop doesn't offer is said, not guessed.
use crate::pc::{running_processes, save_png, Os};
use crate::platform::{answer_of, command, which};
use parking_lot::Mutex;
use std::path::Path;
use std::time::Duration;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, ImageFormat, Window};
use x11rb::rust_connection::RustConnection;
use zbus::blocking::{connection::Builder, Connection};

/// Is the desktop itself X11? (With Wayland, X11 only knows about the older programs.)
pub fn is_x11() -> bool {
    std::env::var_os("DISPLAY").is_some() && std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland")
}

pub fn session() -> Option<Connection> {
    Builder::session().ok()?.method_timeout(Duration::from_secs(3)).build().ok()
}

// ------------------------------------------------------------------------------------------------- X11

pub struct X {
    pub c: RustConnection,
    pub root: Window,
}

impl X {
    pub fn new() -> Option<Self> {
        let (c, n) = x11rb::connect(None).ok()?;
        let root = c.setup().roots.get(n)?.root;
        Some(Self { c, root })
    }
    pub fn atom(&self, name: &str) -> Option<u32> {
        Some(self.c.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom)
    }
    fn numbers(&self, w: Window, name: &str) -> Vec<u32> {
        let ask = || self.c.get_property(false, w, self.atom(name)?, AtomEnum::ANY, 0, 4096).ok()?.reply().ok();
        ask().and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default()
    }
    pub fn pid(&self, w: Window) -> Option<u32> {
        self.numbers(w, "_NET_WM_PID").first().copied()
    }
    pub fn title(&self, w: Window) -> String {
        let ask = |name| self.c.get_property(false, w, self.atom(name)?, AtomEnum::ANY, 0, 512).ok()?.reply().ok().filter(|r| !r.value.is_empty());
        ask("_NET_WM_NAME").or_else(|| ask("WM_NAME")).map(|r| String::from_utf8_lossy(&r.value).into_owned()).unwrap_or_default()
    }
    /// Every window of the desktop, the one on top last.
    pub fn windows(&self) -> Vec<Window> {
        let w = self.numbers(self.root, "_NET_CLIENT_LIST_STACKING");
        if w.is_empty() { self.numbers(self.root, "_NET_CLIENT_LIST") } else { w }
    }
    pub fn active(&self) -> Option<Window> {
        self.numbers(self.root, "_NET_ACTIVE_WINDOW").first().copied().filter(|w| *w != 0)
    }
    fn has(&self, w: Window, list: &str, names: &[&str]) -> bool {
        let on = self.numbers(w, list);
        names.iter().any(|n| self.atom(n).is_some_and(|a| on.contains(&a)))
    }
    pub fn minimized(&self, w: Window) -> bool {
        self.has(w, "_NET_WM_STATE", &["_NET_WM_STATE_HIDDEN"])
    }
    /// Minimized, or not a window for the owner (a panel, the desktop itself).
    pub fn hidden(&self, w: Window) -> bool {
        self.minimized(w) || self.has(w, "_NET_WM_WINDOW_TYPE", &["_NET_WM_WINDOW_TYPE_DOCK", "_NET_WM_WINDOW_TYPE_DESKTOP"])
    }
    /// Asks the window manager for something about `w`.
    pub fn ask(&self, w: Window, what: &str, data: [u32; 5]) -> bool {
        let Some(a) = self.atom(what) else { return false };
        let e = ClientMessageEvent::new(32, w, a, data);
        self.c.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, e).is_ok() && self.c.flush().is_ok()
    }

    fn picture(&self) -> Option<(u32, u32, Vec<u8>)> {
        let g = self.c.get_geometry(self.root).ok()?.reply().ok()?;
        let (w, h) = (g.width as usize, g.height as usize);
        let i = self.c.get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, g.width, g.height, !0).ok()?.reply().ok()?;
        let little = self.c.setup().image_byte_order == x11rb::protocol::xproto::ImageOrder::LSB_FIRST;
        (i.depth >= 24 && i.data.len() >= w * h * 4)
            .then(|| (w as u32, h as u32, i.data.chunks_exact(4).take(w * h).flat_map(|p| if little { [p[2], p[1], p[0]] } else { [p[1], p[2], p[3]] }).collect()))
    }
}

/// Puts the window that another program is about to open above all others: the desktop leaves a window nobody clicked for
/// behind the one in use, and a question must be seen.
pub fn on_top(pid: u32) {
    std::thread::spawn(move || {
        let Some(x) = X::new() else { return };
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let Some(w) = x.windows().into_iter().find(|w| x.pid(*w) == Some(pid)) else { continue };
            if let Some(above) = x.atom("_NET_WM_STATE_ABOVE") { x.ask(w, "_NET_WM_STATE", [1, above, 0, 2, 0]); }
            x.ask(w, "_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]);
            return;
        }
    });
}

/// Waits (5 s at most) until nobody has this name on the desktop's message bus.
pub fn name_is_free(name: &str) {
    let Ok(c) = Connection::session() else { return };
    for _ in 0..50 {
        let taken = c.call_method(Some("org.freedesktop.DBus"), "/", Some("org.freedesktop.DBus"), "NameHasOwner", &(name,)).ok()
            .and_then(|m| m.body().deserialize::<bool>().ok()).unwrap_or(false);
        if !taken { return }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

// ------------------------------------------------------------------------------------------------- PC control

pub struct LinuxOs;

/// "Volume: 0.40 [MUTED]" (PipeWire's wpctl)
fn wpctl(said: &str) -> Option<(f32, bool)> {
    Some((said.strip_prefix("Volume:")?.split_whitespace().next()?.parse().ok()?, said.contains("MUTED")))
}
/// "Volume: front-left: 26214 /  40% / -23,87 dB, ..." (PulseAudio's pactl)
fn pactl(said: &str) -> Option<f32> {
    let end = said.find('%')?;
    let start = said[..end].rfind(|c: char| !c.is_ascii_digit())? + 1;
    Some(said[start..end].parse::<f32>().ok()? / 100.0)
}
const NO_SOUND: &str = "no PipeWire or PulseAudio tool here (wpctl, pactl)";

/// The player that plays, else any: Spotify, VLC, a browser's video...
fn player(c: &Connection) -> Option<String> {
    let names: Vec<String> = c.call_method(Some("org.freedesktop.DBus"), "/", Some("org.freedesktop.DBus"), "ListNames", &()).ok()?.body().deserialize().ok()?;
    let all: Vec<String> = names.into_iter().filter(|n| n.starts_with("org.mpris.MediaPlayer2.")).collect();
    let state = |n: &String| -> Option<String> {
        let v: zbus::zvariant::OwnedValue = c.call_method(Some(n.as_str()), "/org/mpris/MediaPlayer2", Some("org.freedesktop.DBus.Properties"), "Get",
            &("org.mpris.MediaPlayer2.Player", "PlaybackStatus")).ok()?.body().deserialize().ok()?;
        String::try_from(v).ok()
    };
    let on = |want: &str| all.iter().find(|n| state(n).as_deref() == Some(want)).cloned();
    on("Playing").or_else(|| on("Paused")).or_else(|| all.first().cloned())
}

impl Os for LinuxOs {
    fn real(&self) -> bool { true }

    fn press(&self, vk: u8) -> bool {
        let what = match vk { 0xB3 => "PlayPause", 0xB0 => "Next", 0xB1 => "Previous", 0xB2 => "Stop", _ => return false };
        let Some(c) = session() else { return false };
        player(&c).is_some_and(|p| c.call_method(Some(p.as_str()), "/org/mpris/MediaPlayer2", Some("org.mpris.MediaPlayer2.Player"), what, &()).is_ok())
    }

    fn volume_get(&self) -> Result<(f32, bool), String> {
        if let Some(v) = answer_of("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]).as_deref().and_then(wpctl) { return Ok((v.0.min(1.0), v.1)) }
        let v = answer_of("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]).as_deref().and_then(pactl).ok_or(NO_SOUND)?;
        Ok((v.min(1.0), answer_of("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).is_some_and(|m| m.ends_with("yes"))))
    }
    fn volume_set(&self, scalar: f32) -> Result<(), String> {
        self.volume_mute(false)?;
        let percent = format!("{}%", (scalar * 100.0).round() as i32);
        answer_of("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &percent]).or_else(|| answer_of("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &percent]))
            .map(drop).ok_or(NO_SOUND.into())
    }
    fn volume_mute(&self, on: bool) -> Result<(), String> {
        let v = if on { "1" } else { "0" };
        answer_of("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", v]).or_else(|| answer_of("pactl", &["set-sink-mute", "@DEFAULT_SINK@", v])).map(drop).ok_or(NO_SOUND.into())
    }

    fn lock_workstation(&self) -> bool {
        if answer_of("loginctl", &["lock-session"]).is_some() { return true }
        session().is_some_and(|c| c.call_method(Some("org.freedesktop.ScreenSaver"), "/org/freedesktop/ScreenSaver", Some("org.freedesktop.ScreenSaver"), "Lock", &()).is_ok())
            || answer_of("xdg-screensaver", &["lock"]).is_some()
    }

    fn screenshot(&self, path: &Path) -> bool {
        if is_x11() {
            return X::new().and_then(|x| x.picture()).is_some_and(|(w, h, rgb)| save_png(path, w, h, &rgb).is_ok());
        }
        let file = path.to_string_lossy();
        // Wayland: each desktop has its own tool
        for (tool, args) in [("grim", vec![&*file]), ("gnome-screenshot", vec!["-f", &file]), ("spectacle", vec!["-b", "-n", "-f", "-o", &file])] {
            if which(tool).is_some() && answer_of(tool, &args).is_some() && path.metadata().is_ok_and(|m| m.len() > 0) { return true }
        }
        crate::portal::screenshot(path)
    }

    fn running(&self) -> Option<Vec<String>> { running_processes() }

    /// Asks its windows to close, as their X does (so it can offer to save); a program without one gets the usual "please end".
    fn taskkill(&self, name: &str) -> bool {
        let Ok(mut sys) = sysinfo::System::new() else { return false };
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
        let mine: Vec<u32> = sys.processes().iter()
            .filter(|(_, p)| p.thread_kind().is_none() && same_program(&p.name().to_string_lossy(), name)).map(|(id, _)| id.as_u32()).collect();
        if mine.is_empty() { return false }
        if let Some(x) = X::new() {
            let windows: Vec<Window> = x.windows().into_iter().filter(|w| x.pid(*w).is_some_and(|p| mine.contains(&p))).collect();
            if !windows.is_empty() { return windows.iter().filter(|w| x.ask(**w, "_NET_CLOSE_WINDOW", [0, 2, 0, 0, 0])).count() > 0 }
        }
        // SAFETY: a signal to processes found just now
        mine.iter().filter(|p| unsafe { libc::kill(**p as i32, libc::SIGTERM) == 0 }).count() > 0
    }
}

/// Linux keeps 15 letters of a program's name.
pub fn same_program(running: &str, wanted: &str) -> bool {
    let cut = |s: &str| s.to_lowercase().chars().take(15).collect::<String>();
    cut(running) == cut(wanted)
}

// ------------------------------------------------------------------------------------------------- what the training mode looks at

/// Seconds since the last key press or mouse move, anywhere.
pub fn idle_seconds() -> f64 {
    let bus = || {
        let c = session()?;
        let ask = |to: &str, path: &str, method: &str| c.call_method(Some(to), path, Some(to), method, &()).ok();
        // GNOME counts in milliseconds; KDE and the others in seconds
        if let Ok(r) = c.call_method(Some("org.gnome.Mutter.IdleMonitor"), "/org/gnome/Mutter/IdleMonitor/Core", Some("org.gnome.Mutter.IdleMonitor"), "GetIdletime", &()) {
            return r.body().deserialize::<u64>().ok().map(|ms| ms as f64 / 1000.0);
        }
        ask("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver", "GetSessionIdleTime")?.body().deserialize::<u32>().ok().map(|s| s as f64)
    };
    let x = || {
        let x = X::new()?;
        let r = x11rb::protocol::screensaver::ConnectionExt::screensaver_query_info(&x.c, x.root).ok()?.reply().ok()?;
        Some(r.ms_since_user_input as f64 / 1000.0)
    };
    if is_x11() { x().or_else(bus) } else { bus() }.unwrap_or(0.0)
}

/// The program the owner is using: (name, file). Its title and what is in it are not read.
pub fn front_app() -> Option<(String, String)> {
    let x = X::new()?;
    file_of(x.pid(x.active()?)?)
}

pub fn file_of(pid: u32) -> Option<(String, String)> {
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    // a snap's own folder changes at each update; this one doesn't
    let short = Path::new("/snap/bin").join(&name);
    Some((name, if path.starts_with("/snap") && short.exists() { short } else { path }.to_string_lossy().into_owned()))
}

/// The PC doesn't go to sleep while he studies (the screen may turn off).
pub fn keep_awake(on: bool) {
    static HELD: Mutex<Option<zbus::zvariant::OwnedFd>> = Mutex::new(None);
    *HELD.lock() = if !on { None } else {
        Builder::system().ok().and_then(|b| b.method_timeout(Duration::from_secs(3)).build().ok()).and_then(|c| {
            c.call_method(Some("org.freedesktop.login1"), "/org/freedesktop/login1", Some("org.freedesktop.login1.Manager"), "Inhibit",
                &("sleep:idle", "Ultron", "He is studying", "block")).ok()?.body().deserialize().ok()
        })
    };
}

/// The laptop's battery. None: there is none.
pub fn power() -> Option<crate::ultron::around::Power> {
    std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().find_map(|d| {
        let read = |f: &str| std::fs::read_to_string(d.path().join(f)).unwrap_or_default().trim().to_string();
        // (a wireless mouse has a battery too: its scope is "Device")
        if read("type") != "Battery" || read("scope") == "Device" { return None }
        Some(crate::ultron::around::Power { plugged: read("status") != "Discharging", percent: read("capacity").parse().ok()? })
    })
}

/// Is there a way out of this PC at all?
pub fn network() -> bool {
    let read = |f: &str| std::fs::read_to_string(f);
    // (a system that doesn't show its routes: rather believe that there is one)
    let (Ok(four), six) = (read("/proc/net/route"), read("/proc/net/ipv6_route").unwrap_or_default()) else { return true };
    routes(&four, &six)
}
/// A route to everywhere, that isn't the PC itself ("lo").
fn routes(four: &str, six: &str) -> bool {
    four.lines().skip(1).any(|l| { let mut w = l.split_whitespace(); w.next() != Some("lo") && w.next() == Some("00000000") })
        || six.lines().any(|l| { let w: Vec<&str> = l.split_whitespace().collect(); w.len() > 9 && w[0].bytes().all(|b| b == b'0') && w[1] == "00" && w[9] != "lo" })
}

/// Graphics cards with memory of their own: (name, GB).
pub fn cards() -> Vec<(String, f64)> {
    let nvidia = answer_of("nvidia-smi", &["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"]).unwrap_or_default();
    let mut out: Vec<(String, f64)> = nvidia.lines().filter_map(|l| l.rsplit_once(',')).filter_map(|(n, mb)| Some((n.trim().into(), mb.trim().parse::<f64>().ok()? / 1024.0))).collect();
    for d in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        if d.file_name().to_string_lossy().contains('-') { continue } // a screen, not a card
        let read = |f: &str| std::fs::read_to_string(d.path().join("device").join(f)).ok().map(|t| t.trim().to_string());
        // AMD says it; its processors' own graphics too, with less than 2 GB
        if let Some(b) = read("mem_info_vram_total").and_then(|t| t.parse::<f64>().ok()) {
            out.push((read("product_name").filter(|n| !n.is_empty()).unwrap_or_else(|| "AMD graphics card".into()), b / 1024f64.powi(3)));
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------- opening things

/// Opens a web page, a folder, a link ("spotify:"), an app from the menu (its .desktop file), a program's file, or the first of
/// several programs that is there ("gedit|kate").
pub fn open(target: &str) -> bool {
    let p = Path::new(target);
    if p.extension().is_some_and(|x| x == "desktop") && p.is_file() {
        let Some(e) = entry(&std::fs::read_to_string(p).unwrap_or_default()) else { return false };
        return !e.terminal && e.exec.split_first().is_some_and(|(prog, args)| crate::platform::launch(command(prog).args(args)));
    }
    let program = |p: &Path| p.is_file() && { use std::os::unix::fs::PermissionsExt; p.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0) };
    if p.is_absolute() && program(p) && !p.starts_with(crate::platform::home()) { return crate::platform::launch(&mut command(p)) }
    if p.is_absolute() || target.contains(':') { return crate::platform::launch(command("xdg-open").arg(target)) }
    target.split('|').any(|c| {
        let mut w = c.split_whitespace();
        w.next().is_some_and(|prog| which(prog).is_some() && crate::platform::launch(command(prog).args(w)))
    })
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// its other names, in the owner's languages
    pub also: Vec<String>,
    pub exec: Vec<String>,
    pub terminal: bool,
}

/// An app of the menu, as its .desktop file describes it. None: hidden, or not an app.
pub fn entry(text: &str) -> Option<Entry> {
    let (mut on, mut e, mut app) = (false, Entry { name: String::new(), also: vec![], exec: vec![], terminal: false }, true);
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') { on = l == "[Desktop Entry]"; continue }
        let Some((k, v)) = l.split_once('=').filter(|_| on) else { continue };
        let v = v.trim();
        match k.trim() {
            "Name" => e.name = v.into(),
            "Name[fr]" | "GenericName" | "GenericName[fr]" => e.also.push(v.into()),
            "Exec" => e.exec = words(&v.replace("\\\\", "\\")),
            "Terminal" => e.terminal = v == "true",
            "Type" => app &= v == "Application",
            "NoDisplay" | "Hidden" => app &= v != "true",
            _ => {}
        }
    }
    (app && !e.name.is_empty() && !e.exec.is_empty()).then_some(e)
}

/// The words of an Exec line, without its places for files (%u, %F...).
fn words(exec: &str) -> Vec<String> {
    let (mut out, mut word, mut some, mut quoted) = (vec![], String::new(), false, false);
    let mut c = exec.chars();
    while let Some(x) = c.next() {
        match x {
            '"' => { quoted = !quoted; some = true }
            '\\' => word.extend(c.next()),
            '%' => if c.next() == Some('%') { word.push('%') },
            ' ' if !quoted => { if some || !word.is_empty() { out.push(std::mem::take(&mut word)) } some = false }
            _ => word.push(x),
        }
    }
    if some || !word.is_empty() { out.push(word) }
    out
}

/// Every app of the menu: (name, its .desktop file).
pub fn apps() -> Vec<(String, std::path::PathBuf)> {
    let home = crate::platform::home();
    let mut dirs = vec![home.join(".local/share/applications"), home.join(".local/share/flatpak/exports/share/applications")];
    let shared = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(shared.split(':').map(|d| Path::new(d).join("applications")));
    dirs.extend(["/usr/share/applications", "/var/lib/flatpak/exports/share/applications", "/var/lib/snapd/desktop/applications"].map(Into::into));
    let mut out = vec![];
    for f in dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()) {
        let p = f.path();
        if p.extension().is_none_or(|x| x != "desktop") { continue }
        let Some(e) = std::fs::read_to_string(&p).ok().and_then(|t| entry(&t)).filter(|e| !e.terminal) else { continue };
        out.extend(std::iter::once(e.name).chain(e.also).map(|n| (n, p.clone())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_the_sound_tools() {
        assert_eq!(wpctl("Volume: 0.40"), Some((0.4, false)));
        assert_eq!(wpctl("Volume: 1.20 [MUTED]"), Some((1.2, true)));
        assert_eq!(pactl("Volume: front-left: 26214 /  40% / -23.87 dB,   front-right: 26214 /  40% / -23.87 dB"), Some(0.4));
        assert_eq!(pactl("Failure: no such sink"), None);
    }
    #[test]
    fn a_way_out() {
        let head = "Iface\tDestination\tGateway\tFlags\n";
        assert!(routes(&format!("{head}wlan0\t00000000\t0100A8C0\t0003\n"), ""));
        assert!(!routes(&format!("{head}docker0\t000011AC\t00000000\t0001\n"), ""));
        let six = |to: &str, by: &str| format!("{to} 00 {to} 00 {to} ffffffff 00000001 00000000 00200200 {by}\n");
        let all = "0".repeat(32);
        assert!(routes(head, &six(&all, "wlan0")) && !routes(head, &six(&all, "lo")));
    }
    #[test]
    fn an_app_of_the_menu() {
        let e = entry("[Desktop Entry]\nType=Application\nName=Text Editor\nName[fr]=Éditeur de texte\nExec=\"/opt/My App/run\" --new %U --p=100%%\n[Desktop Action x]\nName=New Window\nExec=no\n").unwrap();
        assert_eq!((e.name.as_str(), &e.also[..], e.terminal), ("Text Editor", &["Éditeur de texte".to_string()][..], false));
        assert_eq!(e.exec, ["/opt/My App/run", "--new", "--p=100%"]);
        assert_eq!(entry("[Desktop Entry]\nType=Application\nName=x\nExec=x\nNoDisplay=true"), None);
        assert_eq!(entry("[Desktop Entry]\nType=Link\nName=x\nExec=x"), None);
    }
    #[test]
    fn long_names_are_cut() {
        assert!(same_program("gnome-text-edit", "gnome-text-editor") && same_program("Spotify", "spotify") && !same_program("spotifyd", "spotify"));
    }
}
