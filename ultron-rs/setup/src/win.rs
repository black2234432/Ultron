//! The Windows side: message windows, shortcuts, the list of installed apps, and closing an Ultron that is running.
use super::*;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::time::{Duration, Instant};
use windows::core::{Interface, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::Registry::{RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_Programs,
    FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, MessageBoxW, PostMessageW, IDYES, MB_DEFBUTTON2,
    MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_ICONWARNING, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MESSAGEBOX_STYLE, WM_CLOSE};

const APP: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Ultron";

pub fn french() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x0c }
}
fn show(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Ultron"), style | MB_SETFOREGROUND | MB_TOPMOST) == IDYES }
}
pub fn ask(text: &str) -> bool {
    show(text, MB_YESNO | MB_ICONQUESTION)
}
/// Something that can't be undone: "No" is the button that Enter presses.
pub fn ask_twice(text: &str) -> bool {
    show(text, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2)
}
pub fn tell(text: &str) {
    show(text, MB_ICONINFORMATION);
}
pub fn sorry(text: &str) {
    show(text, MB_ICONERROR);
}

fn folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = OsString::from_wide(p.as_wide());
        CoTaskMemFree(Some(p.0 as _));
        Some(s.into())
    }
}

/// Every ultron.exe that runs: its process and its folder.
fn running() -> Vec<(u32, PathBuf)> {
    let mut out = vec![];
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut p = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(all, &mut p).is_ok();
        while more {
            let n = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&p.szExeFile[..n]).eq_ignore_ascii_case(EXE) && p.th32ProcessID != std::process::id() {
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.th32ProcessID) {
                    let (mut name, mut len) = ([0u16; 1024], 1024);
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len).is_ok() {
                        let path = PathBuf::from(OsString::from_wide(&name[..len as usize]));
                        out.push((p.th32ProcessID, path.parent().map(Path::to_path_buf).unwrap_or_default()));
                    }
                    let _ = CloseHandle(h);
                }
            }
            more = Process32NextW(all, &mut p).is_ok();
        }
        let _ = CloseHandle(all);
    }
    out
}

/// Closes every running Ultron the way the owner does (the dashboard, then the bar), and ends him if he doesn't answer.
/// False: Windows didn't allow it.
pub fn close_ultron() -> bool {
    unsafe extern "system" fn close(w: HWND, pid: LPARAM) -> BOOL {
        let mut of = 0;
        unsafe {
            GetWindowThreadProcessId(w, Some(&mut of));
            if of == pid.0 as u32 && IsWindowVisible(w).as_bool() { let _ = PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0)); }
        }
        true.into()
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(9) {
        let all = running();
        if all.is_empty() { return true }
        for (pid, _) in all { unsafe { let _ = EnumWindows(Some(close), LPARAM(pid as isize)); } }
        std::thread::sleep(Duration::from_millis(1500));
    }
    for (pid, _) in running() {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                let _ = TerminateProcess(h, 1);
                WaitForSingleObject(h, 5000);
                let _ = CloseHandle(h);
            }
        }
    }
    running().is_empty()
}

fn value(name: &str) -> Option<String> {
    let (mut buf, mut size) = ([0u16; 1024], 2048u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(APP), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

/// The folder of the Ultron this PC already has: the one that runs, the one installed, the one that starts with Windows, or
/// the one last used in the usual folders.
pub fn installed() -> Option<PathBuf> {
    let temp = std::env::temp_dir();
    let there = |d: PathBuf| Some(d).filter(|d| d.join(EXE).is_file() && !d.starts_with(&temp));
    if let Some(d) = running().into_iter().find_map(|(_, d)| there(d)) { return Some(d) }
    if let Some(d) = value("InstallLocation").and_then(|d| there(d.into())) { return Some(d) }
    let script = folder(&FOLDERID_Startup).and_then(|d| std::fs::read(d.join("Ultron.vbs")).ok()).map(|b| {
        if b.starts_with(&[0xFF, 0xFE]) { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) }
        else { String::from_utf8_lossy(&b).into_owned() }
    });
    if let Some(d) = script.and_then(|s| in_launcher(&s)).and_then(there) { return Some(d) }
    let mut places: Vec<(PathBuf, usize)> = [&FOLDERID_Desktop, &FOLDERID_Downloads, &FOLDERID_Documents].into_iter().filter_map(folder).map(|d| (d, 3)).collect();
    places.extend(folder(&FOLDERID_Profile).map(|d| (d, 1)));
    places.extend(('C'..='Z').map(|c| (PathBuf::from(format!("{c}:\\")), 1)).filter(|p| p.0.exists()));
    look(&places)
}

/// Where a new Ultron goes: C:\Ultron, or the owner's own folder if Windows doesn't let him write there.
pub fn usual_folder() -> PathBuf {
    let c = PathBuf::from(r"C:\Ultron");
    let test = c.join("write-test");
    let was = c.exists();
    let ok = std::fs::create_dir_all(&c).is_ok() && std::fs::write(&test, "x").is_ok();
    let _ = std::fs::remove_file(&test);
    if !was { let _ = std::fs::remove_dir(&c); }
    if ok { c } else { folder(&FOLDERID_LocalAppData).unwrap_or_else(std::env::temp_dir).join("Ultron") }
}

fn shortcuts() -> [Option<PathBuf>; 2] {
    [folder(&FOLDERID_Programs), folder(&FOLDERID_Desktop)].map(|d| d.map(|d| d.join("Ultron.lnk")))
}

fn link(at: &Path, dir: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(dir.join(EXE).as_os_str()))?;
        l.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_os_str()), true)
    }
}

fn set(name: &str, text: &str) {
    let w: Vec<u16> = OsString::from(text).encode_wide().chain([0]).collect();
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(APP), &HSTRING::from(name), REG_SZ.0, Some(w.as_ptr() as _), w.len() as u32 * 2); }
}
fn set_number(name: &str, n: u32) {
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(APP), &HSTRING::from(name), REG_DWORD.0, Some(&n as *const u32 as _), 4); }
}

/// The Start menu, the desktop (only the first time: the owner may have removed it), and Windows' list of apps.
pub fn announce(dir: &Path, first: bool, version: &str, bytes: u64) {
    let [start, desktop] = shortcuts();
    for at in start.into_iter().chain(desktop.filter(|_| first)) {
        let _ = link(&at, dir);
    }
    let exe = dir.join(EXE).display().to_string();
    set("DisplayName", "Ultron");
    set("DisplayVersion", version);
    set("Publisher", "Ultron");
    set("DisplayIcon", &exe);
    set("InstallLocation", &dir.display().to_string());
    set("UninstallString", &format!("\"{exe}\" --uninstall"));
    set_number("EstimatedSize", (bytes / 1024) as u32);
    set_number("NoModify", 1);
    set_number("NoRepair", 1);
}

/// "ultron.exe --uninstall" (Windows' Settings > Apps > Ultron > Uninstall). `quiet`: no question, and the owner's files stay.
pub fn uninstall(dir: &Path, quiet: bool) {
    let fr = french();
    let t = |en: &str, f: &str| if fr { f.to_string() } else { en.to_string() };
    let at = dir.display();
    if !quiet && !ask(&t("Remove Ultron from this PC?", "Retirer Ultron de ce PC ?")) { return }
    let everything = !quiet && ask_twice(&t(
        &format!("Also delete what is yours?\n\nYour conversations, memories, settings, keys, videos, pictures and his models in\n{at}\n\nThis can't be undone. No: they stay, and Ultron finds them again if you install him in the same folder."),
        &format!("Supprimer aussi ce qui est à vous ?\n\nVos conversations, souvenirs, réglages, clés, vidéos, images et ses modèles dans\n{at}\n\nC'est définitif. Non : ils restent, et Ultron les retrouvera si vous le réinstallez au même endroit.")));
    close_ultron();
    for at in shortcuts().into_iter().flatten().chain(folder(&FOLDERID_Startup).map(|d| d.join("Ultron.vbs"))) {
        let _ = std::fs::remove_file(at);
    }
    let done = remove(dir, &own_files(dir), everything);
    unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(APP)); }
    let left = matches!(done, Ok(true));
    if !quiet { match done {
        Ok(_) => tell(&t("Ultron is removed, sir.", "Ultron est retiré, monsieur.")),
        Err(e) => sorry(&t(&format!("Some files are still there ({e}). You can delete the folder yourself:\n{at}"),
                           &format!("Il reste des fichiers ({e}). Vous pouvez supprimer le dossier vous-même :\n{at}"))),
    } }
    if left { delete_after(dir) }
}


/// This very program waits in `REMOVED`: Windows' own command window deletes it, and the folder if it is empty, once it has closed.
fn delete_after(dir: &Path) {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("cmd").env("ULTRON_DIR", dir).current_dir(std::env::temp_dir()).creation_flags(NO_WINDOW)
        .raw_arg(format!(r#"/d /c "for /l %i in (1,1,60) do if exist "%ULTRON_DIR%\{REMOVED}" (ping -n 2 127.0.0.1 >nul & rd /s /q "%ULTRON_DIR%\{REMOVED}" 2>nul) & rd "%ULTRON_DIR%" 2>nul""#)).spawn();
}
