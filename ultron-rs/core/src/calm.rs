//! Going easy on the PC. While the owner works in another program, Ultron takes half of the processor's cores and lets the other
//! programs go first; on the graphics card he makes pauses, longer ones when it is warm. Nobody waits for him: everything is as
//! quick as before when his own dashboard is in front.
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

/// `calm` in the settings.
static ON: AtomicBool = AtomicBool::new(true);
/// The owner is using another program now.
static WORKING: AtomicBool = AtomicBool::new(false);
/// The owner plays on this PC, and Ultron shares his work with another one: the threads he may still use here (0: no game).
static GAME: AtomicUsize = AtomicUsize::new(0);
/// A laptop on its battery (around.rs).
static SAVING: AtomicBool = AtomicBool::new(false);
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
pub fn set_saving(yes: bool) {
    SAVING.store(yes, Ordering::Relaxed);
}
pub fn saving() -> bool {
    SAVING.load(Ordering::Relaxed)
}
/// Called again and again: programs started meanwhile change the priority.
pub fn set_working(yes: bool) {
    let yes = yes && on();
    WORKING.store(yes, Ordering::Relaxed);
    keep_place();
}
/// Called again and again during a game, with the threads he may use now; 0 when it is over.
pub fn set_game(threads: usize) {
    GAME.store(threads, Ordering::Relaxed);
    keep_place();
}
pub fn game() -> bool {
    GAME.load(Ordering::Relaxed) > 0
}
fn keep_place() {
    if STARTING.load(Ordering::SeqCst) > 0 { return }
    behind_others(working() || game());
    // (one core more than he thinks with: the voice and the ears must not wait for the brain)
    let n = GAME.load(Ordering::Relaxed);
    only_on(if n > 0 { n + 1 } else { 0 });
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
    match GAME.load(Ordering::Relaxed) {
        0 if working() || saving() => (usual / 2).max(1),
        0 => usual,
        n => n.min(usual).max(1),
    }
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

/// All of Ultron stays on this many cores, the last ones (on new processors: the small ones), so that a game never meets him on
/// the others. 0: on all of them again. (A Mac has no such thing.)
fn only_on(cores: usize) {
    static NOW: AtomicUsize = AtomicUsize::new(0);
    // (when nothing was ever asked for, nothing is touched)
    if NOW.swap(cores, Ordering::SeqCst) == 0 && cores == 0 { return }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask, SetProcessAffinityMask};
        static ALL: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        // SAFETY: his own process; fills two numbers
        unsafe {
            let all = *ALL.get_or_init(|| { let (mut mine, mut all) = (0, 0); if GetProcessAffinityMask(GetCurrentProcess(), &mut mine, &mut all) != 0 { mine } else { 0 } });
            let some = last_bits(all, cores);
            if some != 0 { SetProcessAffinityMask(GetCurrentProcess(), some); }
        }
    }
    #[cfg(target_os = "linux")]
    {
        static ALL: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
        // SAFETY: sets of processors of the right size; a thread that has ended meanwhile is just an error
        unsafe {
            let size = std::mem::size_of::<libc::cpu_set_t>();
            let all = ALL.get_or_init(|| {
                let mut s: libc::cpu_set_t = std::mem::zeroed();
                if libc::sched_getaffinity(0, size, &mut s) != 0 { return vec![] }
                (0..libc::CPU_SETSIZE as usize).filter(|c| libc::CPU_ISSET(*c, &s)).collect()
            });
            if all.is_empty() { return }
            let mut s: libc::cpu_set_t = std::mem::zeroed();
            for c in &all[if cores == 0 { 0 } else { all.len().saturating_sub(cores) }..] { libc::CPU_SET(*c, &mut s) }
            for t in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
                if let Some(id) = t.file_name().to_str().and_then(|n| n.parse().ok()) { libc::sched_setaffinity(id, size, &s); }
            }
        }
    }
}
/// The `n` highest of these bits (0: all of them).
#[cfg(any(windows, test))]
fn last_bits(all: usize, n: usize) -> usize {
    let (mut left, mut some) = (all, 0);
    for _ in 0..n {
        if left == 0 { break }
        let top = 1usize << (usize::BITS - 1 - left.leading_zeros());
        some |= top;
        left &= !top;
    }
    if n == 0 { all } else { some }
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
    only_on(0);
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
    fn the_last_cores() {
        assert_eq!((last_bits(0xff, 2), last_bits(0xff, 0), last_bits(0b1011, 2), last_bits(0b11, 9)), (0xc0, 0xff, 0b1010, 0b11));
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
        // on the battery: half the processor, whether he goes easy on the PC or not
        set_saving(true);
        assert_eq!((threads(4), threads(1)), (2, 1));
        set_saving(false);
        set_on(true);
        set_heat(0);
        // a game: what he is given, whatever else is going on, and everything again afterwards
        let cores = || std::thread::available_parallelism().map_or(1, |n| n.get());
        let all = cores();
        set_game(1);
        set_working(true);
        assert_eq!((game(), threads(8), threads(1)), (true, 1, 1));
        if cfg!(target_os = "linux") { assert_eq!(cores(), all.min(2)); }
        assert_eq!(as_usual(cores), all); // a program he starts gets them all
        set_game(3);
        set_working(false);
        assert_eq!((threads(8), threads(2)), (3, 2));
        set_game(0);
        assert_eq!((game(), threads(8), cores()), (false, 8, all));
        // without a card: no answer, no crash
        CARD_USED.store(true, Ordering::Relaxed);
        feel_card();
        assert!(HEAT.load(Ordering::Relaxed) < 120);
        assert_eq!(as_usual(|| 7), 7);
        assert_eq!(STARTING.load(Ordering::SeqCst), 0);
    }
}
