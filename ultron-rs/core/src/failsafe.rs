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

/// A message window with an OK button (Windows; elsewhere the text goes to the console).
pub fn message(text: &str) {
    #[cfg(windows)]
    win::message(text);
    #[cfg(not(windows))]
    eprintln!("{text}");
}

/// A message window with Yes and No.
pub fn ask(text: &str) -> bool {
    #[cfg(windows)]
    return win::ask(text);
    #[cfg(not(windows))]
    {
        eprintln!("{text}");
        false
    }
}

/// Crashes inside native code (the brain, the voice, a driver) end a program without a word: write them to `log`,
/// and say it in a message window if `visible`.
pub fn watch_crashes(log: &Path, visible: bool) {
    #[cfg(windows)]
    win::watch_crashes(log, visible);
    #[cfg(not(windows))]
    let _ = (log, visible);
}

/// Is another Ultron running, and does it answer within `wait_ms`?
pub fn other(identifier: &str, wait_ms: u32) -> Other {
    #[cfg(windows)]
    return win::other(identifier, wait_ms);
    #[cfg(not(windows))]
    {
        let _ = (identifier, wait_ms);
        Other::None
    }
}

/// End a frozen Ultron (only after the owner said yes).
pub fn end(pid: u32) -> bool {
    #[cfg(windows)]
    return win::end(pid);
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}
