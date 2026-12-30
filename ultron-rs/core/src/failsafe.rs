//! Never a silent failure: message windows for when the dashboard isn't there, native crashes written down (and shown),
//! and an older Ultron that is frozen in the background and keeps the new one from opening.
use std::path::Path;

/// Another Ultron on this PC, found by the hidden window every running Ultron has.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Other {
    None,
    /// It answers: it will show its dashboard.
    Answers,
    /// It doesn't answer (its process).
    Frozen(u32),
}

#[cfg(windows)]
mod win {
    use super::Other;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW,
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, MessageBoxW, SendMessageTimeoutW,
        IDYES, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, SMTO_NORMAL, WM_NULL};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn show(text: &str, buttons: u32) -> i32 {
        let (text, title) = (wide(text), wide("Ultron"));
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), buttons | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST)
        }
    }
    pub fn message(text: &str) {
        show(text, MB_OK);
    }
    pub fn ask(text: &str) -> bool {
        show(text, MB_YESNO) == IDYES
    }

    static CRASH: OnceLock<(PathBuf, bool)> = OnceLock::new();

    unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
        let (mut code, mut at) = (0u32, std::ptr::null_mut());
        if let Some(r) = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) } {
            (code, at) = (r.ExceptionCode as u32, r.ExceptionAddress);
        }
        // the file it happened in: Ultron himself, a graphics driver, the microphone's driver...
        let mut module = std::ptr::null_mut();
        let mut name = [0u16; 512];
        let n = unsafe {
            GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                               at as *const u16, &mut module);
            if module.is_null() { 0 } else { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) }
        };
        let file = String::from_utf16_lossy(&name[..(n as usize).min(name.len())]);
        if let Some((log, visible)) = CRASH.get() {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                let _ = writeln!(f, "[crash] Windows stopped Ultron: error {code:#010X} in {file} (+{:#x})",
                                 (at as usize).wrapping_sub(module as usize));
            }
            if *visible {
                message(&format!("Ultron had to stop: error {code:#010X}\nin {file}\n\nStart him again. If it happens again, send the file\n{}", log.display()));
            }
        }
        1 // end the program
    }

    pub fn watch_crashes(log: &Path, visible: bool) {
        let _ = CRASH.set((log.to_path_buf(), visible));
        unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
    }

    pub fn other(identifier: &str, wait_ms: u32) -> Other {
        let (class, name) = (wide(&format!("{identifier}-sic")), wide(&format!("{identifier}-siw")));
        unsafe {
            let w = FindWindowW(class.as_ptr(), name.as_ptr());
            if w.is_null() {
                return Other::None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(w, &mut pid);
            if SendMessageTimeoutW(w, WM_NULL, 0, 0, SMTO_NORMAL, wait_ms, std::ptr::null_mut()) != 0 {
                return Other::Answers;
            }
            // gone while it was asked: nothing in the way any more
            if FindWindowW(class.as_ptr(), name.as_ptr()).is_null() { Other::None } else { Other::Frozen(pid) }
        }
    }

    pub fn end(pid: u32) -> bool {
        unsafe {
            let p = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
            if p.is_null() {
                return false;
            }
            let done = TerminateProcess(p, 1) != 0 && WaitForSingleObject(p, 5000) == 0;
            CloseHandle(p);
            done
        }
    }
}

/// Mac and Linux: a crash is a signal; a running Ultron leaves a sign of life every few seconds.
#[cfg(unix)]
mod unix {
    use super::Other;
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;

    static LOG: AtomicI32 = AtomicI32::new(-1);
    /// What shows the message afterwards: Ultron himself, `ultron --crashed <signal> <log>`.
    static TELL: OnceLock<(CString, CString, CString)> = OnceLock::new();
    const SIGNALS: [(i32, &str, &[u8]); 5] = [(libc::SIGSEGV, "11\0", b"11 (memory)"), (libc::SIGBUS, "7\0", b"bus (memory)"), (libc::SIGILL, "4\0", b"4 (an instruction this processor doesn't have)"),
                                             (libc::SIGFPE, "8\0", b"8 (arithmetic)"), (libc::SIGABRT, "6\0", b"6 (stopped by itself)")];

    /// Only what a signal handler may do: no memory asked for, no locks.
    extern "C" fn crashed(signal: i32, info: *mut libc::siginfo_t, _: *mut libc::c_void) {
        let (_, number, name) = SIGNALS.iter().find(|s| s.0 == signal).unwrap_or(&SIGNALS[0]);
        let at = if info.is_null() { 0 } else { unsafe { (*info).si_addr() as usize } };
        let mut line = [0u8; 160];
        let mut n = 0;
        let mut put = |b: &[u8]| for c in b { if n < line.len() { line[n] = *c; n += 1 } };
        put(b"[crash] the system stopped Ultron: signal ");
        put(name);
        put(b" at 0x");
        for i in (0..16).rev() { put(&[b"0123456789abcdef"[at >> (i * 4) & 15]]) }
        put(b"\n");
        unsafe {
            libc::write(LOG.load(Ordering::Relaxed), line.as_ptr().cast(), n);
            if let Some((exe, flag, log)) = TELL.get() {
                if libc::fork() == 0 {
                    for (s, ..) in SIGNALS { libc::signal(s, libc::SIG_DFL); }
                    libc::execl(exe.as_ptr(), exe.as_ptr(), flag.as_ptr(), number.as_ptr(), log.as_ptr(), std::ptr::null::<libc::c_char>());
                    libc::_exit(1);
                }
            }
            // and now it ends as it would have
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    pub fn watch_crashes(log: &Path, visible: bool) {
        use std::os::fd::IntoRawFd as _;
        let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(log) else { return };
        LOG.store(f.into_raw_fd(), Ordering::Relaxed);
        if visible {
            let c = |p: &Path| CString::new(p.as_os_str().as_bytes());
            if let (Ok(exe), Ok(log)) = (c(&std::env::current_exe().unwrap_or_default()), c(log)) {
                let _ = TELL.set((exe, c"--crashed".into(), log));
            }
        }
        for (s, ..) in SIGNALS {
            // SAFETY: a complete sigaction for a handler that only makes calls allowed in one. (Rust gives each thread the other stack.)
            unsafe {
                let mut a: libc::sigaction = std::mem::zeroed();
                a.sa_sigaction = crashed as extern "C" fn(i32, *mut libc::siginfo_t, *mut libc::c_void) as usize;
                a.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESETHAND;
                libc::sigemptyset(&mut a.sa_mask);
                libc::sigaction(s, &a, std::ptr::null_mut());
            }
        }
    }

    /// Where the running Ultron writes his process number.
    fn sign(identifier: &str) -> PathBuf {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
        // SAFETY: asks who runs this
        dir.join(format!("{identifier}-{}.alive", unsafe { libc::getuid() }))
    }
    pub fn alive(identifier: &str) {
        let _ = std::fs::write(sign(identifier), std::process::id().to_string());
    }

    pub fn other(identifier: &str, wait_ms: u32) -> Other {
        let file = sign(identifier);
        let beat = || std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        let first = beat();
        let mut waited = 0;
        loop {
            let Some(pid) = std::fs::read_to_string(&file).ok().and_then(|t| t.trim().parse::<u32>().ok()).filter(|p| *p != std::process::id() && is_ultron(*p)) else { return Other::None };
            // a new sign of life since the question: an old one, however fresh, may be the last before he froze
            if beat() != first { return Other::Answers }
            if waited >= wait_ms { return Other::Frozen(pid) }
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
    }

    /// The number may belong to another program by now.
    fn is_ultron(pid: u32) -> bool {
        let Ok(mut sys) = sysinfo::System::new() else { return false };
        let p = sysinfo::Pid::from_u32(pid);
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&[p]), true, sysinfo::ProcessRefreshKind::nothing());
        let me = std::env::current_exe().ok().and_then(|e| Some(e.file_name()?.to_string_lossy().chars().take(15).collect::<String>())).unwrap_or_default();
        sys.process(p).is_some_and(|p| p.status() != sysinfo::ProcessStatus::Zombie && p.name().to_string_lossy().chars().take(15).collect::<String>() == me)
    }

    pub fn end(identifier: &str, pid: u32) -> bool {
        // SAFETY: a signal to a process of the same owner
        let send = |s| unsafe { libc::kill(pid as i32, s) == 0 };
        let gone = send(libc::SIGKILL) && (0..50).any(|_| { std::thread::sleep(Duration::from_millis(100)); !is_ultron(pid) });
        // Linux: the desktop keeps his name a moment longer, and the next Ultron would still call the one who left
        #[cfg(target_os = "linux")]
        if gone { crate::linux::name_is_free(&format!("{identifier}.SingleInstance")); }
        #[cfg(not(target_os = "linux"))]
        let _ = identifier;
        gone
    }

    /// For the end of the program: what C++ libraries tidy up then goes away under the brain's threads if they still compute, and
    /// that is a crash. The system takes everything back anyway. Runs last of Ultron's own work, first of theirs.
    pub fn leave_quietly() {
        extern "C" fn now() {
            // SAFETY: ends the process
            unsafe { libc::_exit(0) }
        }
        // SAFETY: a function that lives as long as the program
        unsafe { libc::atexit(now) };
    }
}

/// How often a running Ultron gives a sign of life (Mac and Linux).
pub const BEAT: std::time::Duration = std::time::Duration::from_secs(1);

/// "I'm alive", every `BEAT`, from the thread that draws the window. (Windows asks the window itself.)
pub fn alive(identifier: &str) {
    #[cfg(unix)]
    unix::alive(identifier);
    #[cfg(not(unix))]
    let _ = identifier;
}

/// A message window with an OK button.
pub fn message(text: &str) {
    #[cfg(windows)]
    win::message(text);
    #[cfg(not(windows))]
    match crate::platform::Dialog::open("Ultron", text, false) {
        Some(d) => { d.wait(); }
        None => eprintln!("{text}"),
    }
}

/// A message window with Yes and No.
pub fn ask(text: &str) -> bool {
    #[cfg(windows)]
    return win::ask(text);
    #[cfg(not(windows))]
    match crate::platform::Dialog::open("Ultron", text, true) {
        Some(d) => d.wait(),
        None => { eprintln!("{text}"); false }
    }
}

/// Crashes inside native code (the brain, the voice, a driver) end a program without a word: write them to `log`,
/// and say it in a message window if `visible`.
pub fn watch_crashes(log: &Path, visible: bool) {
    #[cfg(windows)]
    win::watch_crashes(log, visible);
    #[cfg(unix)]
    unix::watch_crashes(log, visible);
}

/// Is another Ultron running, and does it answer within `wait_ms`?
pub fn other(identifier: &str, wait_ms: u32) -> Other {
    #[cfg(windows)]
    return win::other(identifier, wait_ms);
    #[cfg(unix)]
    return unix::other(identifier, wait_ms);
}

/// End a frozen Ultron (only after the owner said yes).
pub fn end(identifier: &str, pid: u32) -> bool {
    #[cfg(windows)]
    {
        let _ = identifier;
        win::end(pid)
    }
    #[cfg(unix)]
    unix::end(identifier, pid)
}

/// Ends this program now, whatever its threads and the drivers are doing.
pub fn vanish() -> ! {
    #[cfg(windows)]
    // SAFETY: his own process
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
    }
    #[cfg(unix)]
    // SAFETY: ends the process
    unsafe { libc::_exit(0) }
    #[allow(unreachable_code)]
    std::process::exit(0)
}

/// Ultron is closing: end without the C++ libraries' tidying up (Mac and Linux; Windows stops the other threads first by itself).
pub fn leave_quietly() {
    #[cfg(unix)]
    unix::leave_quietly();
}
