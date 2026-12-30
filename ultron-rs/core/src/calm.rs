//! Going easy on the PC. While the owner works in another program, Ultron takes half of the processor's cores and lets the other
//! programs go first; on the graphics card he makes pauses, longer ones when it is warm. Nobody waits for him: everything is as
//! quick as before when his own dashboard is in front.
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

/// `calm` in the settings.
static ON: AtomicBool = AtomicBool::new(true);
/// The owner is using another program now.
static WORKING: AtomicBool = AtomicBool::new(false);
/// The graphics card's temperature in °C (0: unknown).
static HEAT: AtomicU64 = AtomicU64::new(0);
/// Something was just computed on the card.
static CARD_USED: AtomicBool = AtomicBool::new(false);
/// Programs being started right now: they mustn't inherit his place behind the others.
static STARTING: AtomicUsize = AtomicUsize::new(0);

/// From here the card gets long pauses, and from there he waits until it has cooled down. (Cards slow themselves down at 83 to 95.)
pub const WARM: u64 = 75;
pub const HOT: u64 = 83;

pub fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
    if !on { set_working(false) }
}
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}
pub fn working() -> bool {
    WORKING.load(Ordering::Relaxed)
}
/// Called again and again: programs started meanwhile change the priority.
pub fn set_working(yes: bool) {
    let yes = yes && on();
    WORKING.store(yes, Ordering::Relaxed);
    if STARTING.load(Ordering::SeqCst) == 0 { behind_others(yes) }
}

/// Is the owner busy with something else? `front`: the program in front, `idle`: seconds since the last key or click.
pub fn busy_elsewhere(front: Option<&str>, idle: f64) -> bool {
    let own = |f: &str| { let f = f.to_lowercase(); f.starts_with("ultron") || f.starts_with("msedgewebview2") };
    // the desktop and the task bar aren't work
    let desk = |f: &str| ["explorer.exe", "finder", "gnome-shell", "plasmashell", "lockapp.exe"].contains(&f.to_lowercase().as_str());
    idle < 90.0 && front.is_some_and(|f| !own(f) && !desk(f))
}

/// The processor threads he takes now, out of the `usual` ones.
pub fn threads(usual: usize) -> usize {
    if working() { (usual / 2).max(1) } else { usual }
}

/// The pause after a piece of work of this length on the graphics card.
pub fn card_pause(took: Duration, background: bool) -> Duration {
    CARD_USED.store(true, Ordering::Relaxed);
    if !on() { return Duration::ZERO }
    let heat = HEAT.load(Ordering::Relaxed);
    let part = if heat >= HOT { 4.0 } else if heat >= WARM || background { 1.0 } else if working() { 0.5 } else { 0.0 };
    // (a second at most: a stop or a question must be noticed)
    took.mul_f64(part).min(Duration::from_secs(1))
}

/// Every few seconds: how warm is the card? Only asked while he uses it, so a laptop's card can sleep.
pub fn feel_card() {
    let used = CARD_USED.swap(false, Ordering::Relaxed);
    HEAT.store(if used { heat().unwrap_or(0) } else { 0 }, Ordering::Relaxed);
}
#[cfg(test)]
fn set_heat(c: u64) {
    HEAT.store(c, Ordering::Relaxed);
}

/// The warmest graphics card, in °C. NVIDIA everywhere, AMD on Linux; the others don't say it to programs like him.
pub fn heat() -> Option<u64> {
    #[cfg(target_os = "linux")]
    if let Some(c) = amd() { return Some(c) }
    nvidia()
}

/// NVIDIA's own library, which comes with the driver.
#[cfg(not(target_os = "macos"))]
fn nvidia() -> Option<u64> {
    use std::ffi::{c_int, c_uint, c_void};
    let name = if cfg!(windows) { "nvml.dll" } else { "libnvidia-ml.so.1" };
    // SAFETY: the driver's library and its documented functions: int nvmlInit_v2(), int nvmlDeviceGetHandleByIndex_v2(unsigned, void**),
    // int nvmlDeviceGetTemperature(void*, 0 (the chip), unsigned*), int nvmlShutdown(). 0 means it worked.
    unsafe {
        #[cfg(windows)]
        let lib: libloading::Library = libloading::os::windows::Library::load_with_flags(name, libloading::os::windows::LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?.into();
        #[cfg(not(windows))]
        let lib = libloading::Library::new(name).ok()?;
        let init = lib.get::<unsafe extern "C" fn() -> c_int>(b"nvmlInit_v2\0").ok()?;
        let card = lib.get::<unsafe extern "C" fn(c_uint, *mut *mut c_void) -> c_int>(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
        let temperature = lib.get::<unsafe extern "C" fn(*mut c_void, c_int, *mut c_uint) -> c_int>(b"nvmlDeviceGetTemperature\0").ok()?;
        let end = lib.get::<unsafe extern "C" fn() -> c_int>(b"nvmlShutdown\0").ok()?;
        if init() != 0 { return None }
        let warmest = (0..4).filter_map(|i| {
            let (mut h, mut c) = (std::ptr::null_mut(), 0);
            (card(i, &mut h) == 0 && temperature(h, 0, &mut c) == 0).then_some(c as u64)
        }).max();
        end();
        warmest
    }
}
#[cfg(target_os = "macos")]
fn nvidia() -> Option<u64> { None }

#[cfg(target_os = "linux")]
fn amd() -> Option<u64> {
    std::fs::read_dir("/sys/class/drm").ok()?.flatten().flat_map(|d| std::fs::read_dir(d.path().join("device").join("hwmon")).into_iter().flatten().flatten())
        .filter(|h| std::fs::read_to_string(h.path().join("name")).is_ok_and(|n| n.trim() == "amdgpu"))
        .filter_map(|h| std::fs::read_to_string(h.path().join("temp1_input")).ok()?.trim().parse::<u64>().ok()).max().map(|m| m / 1000)
}

/// The other programs get the processor first; he takes what they leave. (Windows. A Mac and Linux only let an administrator
/// take his place back afterwards: there he just uses fewer cores.)
fn behind_others(yes: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};
        // SAFETY: his own process
        unsafe { SetPriorityClass(GetCurrentProcess(), if yes { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }) };
    }
    #[cfg(not(windows))]
    let _ = yes;
}

/// Starts a program for the owner: Windows would give it Ultron's own place behind the others.
pub fn as_usual<T>(start: impl FnOnce() -> T) -> T {
    struct End;
    impl Drop for End {
        fn drop(&mut self) { STARTING.fetch_sub(1, Ordering::SeqCst); }
    }
    STARTING.fetch_add(1, Ordering::SeqCst);
    let _end = End;
    behind_others(false);
    start()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_in_front() {
        for f in ["Code.exe", "chrome.exe", "devenv.exe", "blender"] { assert!(busy_elsewhere(Some(f), 3.0), "{f}") }
        assert!(!busy_elsewhere(Some("Code.exe"), 300.0)); // gone for a coffee
        for f in ["ultron.exe", "Ultron", "msedgewebview2.exe", "explorer.exe"] { assert!(!busy_elsewhere(Some(f), 0.0), "{f}") }
        assert!(!busy_elsewhere(None, 0.0));
    }

    #[test]
    fn less_while_the_owner_works() {
        let s = Duration::from_millis(100);
        assert_eq!((threads(4), card_pause(s, false), card_pause(s, true)), (4, Duration::ZERO, s));
        set_working(true);
        assert_eq!((threads(4), threads(1), card_pause(s, false)), (2, 1, s / 2));
        set_heat(WARM);
        assert_eq!(card_pause(s, false), s);
        set_heat(HOT);
        assert_eq!((card_pause(s, false), card_pause(s * 9, false)), (s * 4, Duration::from_secs(1)));
        set_on(false);
        assert_eq!((threads(4), card_pause(s, true)), (4, Duration::ZERO));
        set_working(true);
        assert!(!working());
        set_on(true);
        set_heat(0);
        // without a card: no answer, no crash
        CARD_USED.store(true, Ordering::Relaxed);
        feel_card();
        assert!(HEAT.load(Ordering::Relaxed) < 120);
        assert_eq!(as_usual(|| 7), 7);
        assert_eq!(STARTING.load(Ordering::SeqCst), 0);
    }
}
