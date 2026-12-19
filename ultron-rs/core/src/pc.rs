//! PC control (step 6): volume, media keys, lock the PC, screenshots, closing apps. Port of app/pc.py.
//!
//! Everything real is Windows-only. Elsewhere each call reports that it did nothing, so the rest of
//! Ultron (and the tests) keep working. The logic lives in `Pc`; what touches Windows sits behind the
//! `Os` trait, so tests drive the same logic with a fake.
//!
//! Volume uses Windows Core Audio (exact percentages, like pycaw in Python). If Core Audio fails,
//! Ultron falls back to the keyboard volume keys (each press is about 2 %).
use chrono::Local;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Virtual-key codes of the multimedia keys.
pub fn vk(name: &str) -> Option<u8> {
    Some(match name {
        "play_pause" => 0xB3,
        "next" => 0xB0,
        "prev" => 0xB1,
        "stop" => 0xB2,
        "mute" => 0xAD,
        "vol_down" => 0xAE,
        "vol_up" => 0xAF,
        _ => return None,
    })
}

/// What PC control needs from the operating system.
pub trait Os: Send + Sync {
    /// True on Windows (Python's WINDOWS flag).
    fn windows(&self) -> bool;
    /// One press of a key (down then up).
    fn press(&self, vk: u8);
    /// Speakers' level 0.0-1.0 and mute. Err: no Core Audio (device changed, no speakers…).
    fn volume_get(&self) -> Result<(f32, bool), String>;
    /// Unmute, then set the level 0.0-1.0.
    fn volume_set(&self, scalar: f32) -> Result<(), String>;
    fn volume_mute(&self, on: bool) -> Result<(), String>;
    fn lock_workstation(&self) -> bool;
    /// The whole screen (all monitors) as a PNG file.
    fn screenshot(&self, path: &Path) -> bool;
    /// Names of the running programs (None: can't tell).
    fn running(&self) -> Option<Vec<String>>;
    /// taskkill /IM name (polite close). True if it worked.
    fn taskkill(&self, name: &str) -> bool;
}

pub struct Pc {
    os: Box<dyn Os>,
    last_volume: Mutex<Option<i64>>,
    pub shots_dir: PathBuf,
}

impl Pc {
    pub fn new(os: Box<dyn Os>, shots_dir: Option<PathBuf>) -> Self {
        let shots_dir = shots_dir.unwrap_or_else(|| home().join("Pictures").join("Ultron"));
        Self { os, last_volume: Mutex::new(None), shots_dir }
    }

    /// The real machine: Windows here, a harmless stand-in elsewhere.
    pub fn system() -> Self {
        Self::new(system_os(), None)
    }

    // ------------------------------------------------------------ media keys
    /// Press a multimedia key (play_pause, next, prev, stop, mute, vol_up, vol_down).
    pub fn key(&self, name: &str, presses: u32) -> bool {
        let Some(code) = vk(name) else { return false };
        if !self.os.windows() {
            return false;
        }
        for _ in 0..presses.max(1) {
            self.os.press(code);
        }
        true
    }

    // ------------------------------------------------------------ volume
    /// {"level": 0-100 or null, "muted": bool or null}
    pub fn volume(&self) -> Value {
        match self.core_audio(|os| os.volume_get()) {
            Some((scalar, muted)) => {
                let level = py_round(scalar as f64 * 100.0);
                *self.last_volume.lock() = Some(level);
                json!({"level": level, "muted": muted})
            }
            None => json!({"level": *self.last_volume.lock(), "muted": null}),
        }
    }

    pub fn set_volume(&self, level: i64) -> Option<i64> {
        let level = level.clamp(0, 100);
        let mut out = self.core_audio(|os| os.volume_set(level as f32 / 100.0)).map(|_| level);
        if out.is_none() && self.os.windows() {
            // no Core Audio: go to 0 with the volume keys, then up (each press is 2 %)
            self.key("vol_down", 50);
            self.key("vol_up", py_round(level as f64 / 2.0) as u32);
            out = Some(level);
        }
        if out.is_some() {
            *self.last_volume.lock() = out;
        }
        out
    }

    pub fn change_volume(&self, delta: i64) -> Option<i64> {
        if let Some(cur) = self.volume()["level"].as_i64() {
            return self.set_volume(cur + delta);
        }
        // level unknown: the keys still change it
        self.key(if delta > 0 { "vol_up" } else { "vol_down" }, (delta.unsigned_abs() / 2).max(1) as u32);
        None
    }

    pub fn mute(&self, on: bool) -> bool {
        if self.core_audio(|os| os.volume_mute(on)).is_some() {
            return true;
        }
        self.key("mute", 1) // toggles
    }

    fn core_audio<T>(&self, f: impl FnOnce(&dyn Os) -> Result<T, String>) -> Option<T> {
        if !self.os.windows() {
            return None;
        }
        f(self.os.as_ref()).ok()
    }

    // ------------------------------------------------------------ system
    pub fn lock(&self) -> bool {
        self.os.windows() && self.os.lock_workstation()
    }

    /// Save the whole screen to Pictures\Ultron. Returns the file, or None.
    pub fn screenshot(&self) -> Option<PathBuf> {
        if std::fs::create_dir_all(&self.shots_dir).is_err() {
            return None;
        }
        let path = self.shots_dir.join(Local::now().format("Screenshot %Y-%m-%d %H-%M-%S.png").to_string());
        self.os.screenshot(&path).then_some(path)
    }

    /// Politely close an app (like clicking its X), by .exe name. True if one was running.
    pub fn close_process(&self, names: &[String]) -> bool {
        let running = self.os.running();
        if let Some(running) = &running {
            let running: Vec<String> = running.iter().map(|n| n.to_lowercase()).collect();
            if !names.iter().any(|n| running.contains(&n.to_lowercase())) {
                return false;
            }
        }
        if !self.os.windows() {
            return false;
        }
        let mut hit = false;
        for n in names {
            hit = self.os.taskkill(n) || hit;
        }
        hit || running.is_some()
    }
}

/// Python's round(): halves go to the even number.
pub fn py_round(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 && r as i64 % 2 != 0 {
        (r - x.signum()) as i64
    } else {
        r as i64
    }
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Not Windows: nothing to press, lock or capture.
pub struct NoOs;

impl Os for NoOs {
    fn windows(&self) -> bool {
        false
    }
    fn press(&self, _vk: u8) {}
    fn volume_get(&self) -> Result<(f32, bool), String> {
        Err("windows only".into())
    }
    fn volume_set(&self, _s: f32) -> Result<(), String> {
        Err("windows only".into())
    }
    fn volume_mute(&self, _on: bool) -> Result<(), String> {
        Err("windows only".into())
    }
    fn lock_workstation(&self) -> bool {
        false
    }
    fn screenshot(&self, _path: &Path) -> bool {
        false
    }
    fn running(&self) -> Option<Vec<String>> {
        running_processes()
    }
    fn taskkill(&self, _name: &str) -> bool {
        false
    }
}

fn running_processes() -> Option<Vec<String>> {
    let mut sys = sysinfo::System::new().ok()?;
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing());
    Some(sys.processes().values().map(|p| p.name().to_string_lossy().into_owned()).collect())
}

#[cfg(not(windows))]
fn system_os() -> Box<dyn Os> {
    Box::new(NoOs)
}

#[cfg(windows)]
fn system_os() -> Box<dyn Os> {
    Box::new(win::WinOs::new())
}

#[cfg(windows)]
mod win {
    use super::{running_processes, Os};
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    type Job = Box<dyn FnOnce(&mut Option<IAudioEndpointVolume>) + Send>;

    /// Core Audio is COM, which lives on one thread: every volume call runs on this worker
    /// (like _ComThread in Python).
    pub struct WinOs {
        jobs: std::sync::Mutex<Option<mpsc::Sender<Job>>>,
    }

    impl WinOs {
        pub fn new() -> Self {
            Self { jobs: std::sync::Mutex::new(None) }
        }

        fn com<T: Send + 'static>(&self, f: impl FnOnce(&IAudioEndpointVolume) -> windows::core::Result<T> + Send + 'static) -> Result<T, String> {
            let tx = {
                let mut g = self.jobs.lock().map_err(|e| e.to_string())?;
                if g.is_none() {
                    let (tx, rx) = mpsc::channel::<Job>();
                    std::thread::Builder::new().name("ultron-com".into()).spawn(move || {
                        unsafe {
                            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                        }
                        let mut ep: Option<IAudioEndpointVolume> = None;
                        while let Ok(job) = rx.recv() {
                            job(&mut ep);
                        }
                    }).map_err(|e| e.to_string())?;
                    *g = Some(tx);
                }
                g.as_ref().unwrap().clone()
            };
            let (back, answer) = mpsc::channel();
            tx.send(Box::new(move |ep: &mut Option<IAudioEndpointVolume>| {
                let out = (|| {
                    if ep.is_none() {
                        *ep = Some(speakers()?);
                    }
                    f(ep.as_ref().unwrap())
                })();
                if out.is_err() {
                    *ep = None; // device changed: look it up again next time
                }
                let _ = back.send(out.map_err(|e| e.to_string()));
            })).map_err(|e| e.to_string())?;
            answer.recv_timeout(Duration::from_secs(3)).map_err(|_| "volume control did not answer".to_string())?
        }
    }

    /// IAudioEndpointVolume of the default speakers.
    fn speakers() -> windows::core::Result<IAudioEndpointVolume> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
            dev.Activate(CLSCTX_ALL, None)
        }
    }

    impl Os for WinOs {
        fn windows(&self) -> bool {
            true
        }
        fn press(&self, vk: u8) {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};
            unsafe {
                keybd_event(vk, 0, KEYEVENTF_EXTENDEDKEY, 0);
                keybd_event(vk, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0);
            }
        }
        fn volume_get(&self) -> Result<(f32, bool), String> {
            self.com(|v| unsafe { Ok((v.GetMasterVolumeLevelScalar()?, v.GetMute()?.as_bool())) })
        }
        fn volume_set(&self, scalar: f32) -> Result<(), String> {
            self.com(move |v| unsafe {
                v.SetMute(false, std::ptr::null())?;
                v.SetMasterVolumeLevelScalar(scalar, std::ptr::null())
            })
        }
        fn volume_mute(&self, on: bool) -> Result<(), String> {
            self.com(move |v| unsafe { v.SetMute(on, std::ptr::null()) })
        }
        fn lock_workstation(&self) -> bool {
            unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() != 0 }
        }
        fn screenshot(&self, path: &Path) -> bool {
            match grab_screen() {
                Some((w, h, rgb)) => save_png(path, w, h, &rgb).is_ok(),
                None => false,
            }
        }
        fn running(&self) -> Option<Vec<String>> {
            running_processes()
        }
        fn taskkill(&self, name: &str) -> bool {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::process::Command::new("taskkill").args(["/IM", name]).creation_flags(CREATE_NO_WINDOW)
                .output().map(|o| o.status.success()).unwrap_or(false)
        }
    }

    /// All monitors, as (width, height, RGB bytes), with GDI.
    fn grab_screen() -> Option<(u32, u32, Vec<u8>)> {
        use windows_sys::Win32::Graphics::Gdi::*;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
            SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
        unsafe {
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            if w <= 0 || h <= 0 {
                return None;
            }
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let mem = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bmp as HGDIOBJ);
            let copied = BitBlt(mem, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT) != 0;
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h; // top-down rows
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bgra = vec![0u8; w as usize * h as usize * 4];
            let rows = if copied {
                GetDIBits(mem, bmp, 0, h as u32, bgra.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS)
            } else {
                0
            };
            SelectObject(mem, old);
            DeleteObject(bmp as HGDIOBJ);
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            if rows == 0 {
                return None;
            }
            let rgb = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
            Some((w as u32, h as u32, rgb))
        }
    }

    fn save_png(path: &Path, w: u32, h: u32, rgb: &[u8]) -> anyhow::Result<()> {
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut enc = png::Encoder::new(file, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(rgb)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[derive(Default)]
    pub struct Rec {
        pub keys: Mutex<Vec<u8>>,
        pub level: Mutex<Option<f32>>,
        pub muted: Mutex<bool>,
        pub killed: Mutex<Vec<String>>,
    }
    struct Fake(Arc<Rec>, bool);
    impl Os for Fake {
        fn windows(&self) -> bool {
            self.1
        }
        fn press(&self, vk: u8) {
            self.0.keys.lock().push(vk);
        }
        fn volume_get(&self) -> Result<(f32, bool), String> {
            self.0.level.lock().map(|l| (l, *self.0.muted.lock())).ok_or("no core audio".into())
        }
        fn volume_set(&self, s: f32) -> Result<(), String> {
            let mut l = self.0.level.lock();
            if l.is_none() {
                return Err("no core audio".into());
            }
            *l = Some(s);
            *self.0.muted.lock() = false;
            Ok(())
        }
        fn volume_mute(&self, on: bool) -> Result<(), String> {
            self.0.level.lock().ok_or("no core audio")?;
            *self.0.muted.lock() = on;
            Ok(())
        }
        fn lock_workstation(&self) -> bool {
            true
        }
        fn screenshot(&self, path: &Path) -> bool {
            std::fs::write(path, b"png").is_ok()
        }
        fn running(&self) -> Option<Vec<String>> {
            Some(vec!["Spotify.exe".into(), "explorer.exe".into()])
        }
        fn taskkill(&self, name: &str) -> bool {
            self.0.killed.lock().push(name.into());
            false
        }
    }

    fn pc(level: Option<f32>, windows: bool) -> (Pc, Arc<Rec>) {
        let rec = Arc::new(Rec::default());
        *rec.level.lock() = level;
        (Pc::new(Box::new(Fake(rec.clone(), windows)), Some(std::env::temp_dir().join("ultron-shots-test"))), rec)
    }

    #[test]
    fn exact_volume_with_core_audio() {
        let (p, rec) = pc(Some(0.4), true);
        assert_eq!(p.volume(), json!({"level": 40, "muted": false}));
        assert_eq!(p.change_volume(10), Some(50));
        assert_eq!(*rec.level.lock(), Some(0.5));
        assert_eq!(p.set_volume(130), Some(100));
        assert!(p.mute(true));
        assert_eq!(p.volume()["muted"], true);
        assert!(rec.keys.lock().is_empty());
    }

    #[test]
    fn keys_when_core_audio_fails() {
        let (p, rec) = pc(None, true);
        assert_eq!(p.set_volume(31), Some(31));
        let keys = rec.keys.lock().clone();
        assert_eq!(keys.iter().filter(|k| **k == 0xAE).count(), 50);
        assert_eq!(keys.iter().filter(|k| **k == 0xAF).count(), 16); // round(15.5) = 16 (even)
        // the level it set is remembered
        assert_eq!(p.volume(), json!({"level": 31, "muted": null}));
        assert!(p.mute(true));
        assert_eq!(*rec.keys.lock().last().unwrap(), 0xAD);
    }

    #[test]
    fn harmless_off_windows() {
        let (p, rec) = pc(Some(0.4), false);
        assert_eq!(p.volume(), json!({"level": null, "muted": null}));
        assert_eq!(p.set_volume(50), None);
        assert_eq!(p.change_volume(10), None);
        assert!(!p.key("next", 1) && !p.lock() && !p.key("nope", 1));
        assert!(!p.close_process(&["Spotify.exe".into()]));
        assert!(rec.keys.lock().is_empty());
        // the real system: does nothing off Windows (on Windows it would really lock the PC)
        #[cfg(not(windows))]
        assert!(!Pc::system().lock());
    }

    #[test]
    fn close_only_what_runs() {
        let (p, rec) = pc(None, true);
        assert!(!p.close_process(&["chrome.exe".into()]));
        assert!(rec.killed.lock().is_empty());
        assert!(p.close_process(&["spotify.exe".into()])); // running: true even if taskkill said no
        assert_eq!(*rec.killed.lock(), vec!["spotify.exe".to_string()]);
    }

    #[test]
    fn screenshot_file_name() {
        let (p, _) = pc(None, true);
        let path = p.screenshot().unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("Screenshot ") && name.ends_with(".png"), "{name}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rounds_like_python() {
        assert_eq!([py_round(0.5), py_round(1.5), py_round(2.5), py_round(39.6), py_round(40.4)], [0, 2, 2, 40, 40]);
    }
}
