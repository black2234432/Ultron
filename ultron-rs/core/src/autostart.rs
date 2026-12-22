//! Start with Windows: the same Startup\Ultron.vbs launcher name as the Python version, so turning it on in
//! the Rust version replaces the Python one (never two Ultrons at log-in).
use std::path::{Path, PathBuf};

pub const NAME: &str = "Ultron.vbs";

pub fn startup_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Startup"))
}
pub fn available() -> bool {
    cfg!(windows) && startup_dir().is_some()
}
pub fn is_on() -> bool {
    startup_dir().is_some_and(|d| d.join(NAME).exists())
}
/// What the Startup launcher runs (to tell the Python version's from ultron.exe's).
pub fn launcher() -> Option<String> {
    let bytes = std::fs::read(startup_dir()?.join(NAME)).ok()?;
    // written as UTF-16 by ultron.exe, as plain text by the Python version
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&units));
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Runs Ultron.exe as the small bar, from Ultron's folder.
pub fn script(exe: &Path, root: &Path) -> String {
    format!("Set sh = CreateObject(\"WScript.Shell\")\r\nsh.CurrentDirectory = \"{}\"\r\nsh.Run \"\"\"{}\"\" --bar\", 1, False\r\n",
            root.display(), exe.display())
}

pub fn enable(exe: &Path, root: &Path) -> bool {
    let Some(d) = startup_dir() else { return false };
    if std::fs::create_dir_all(&d).is_err() {
        return false;
    }
    // UTF-16 with a BOM: Windows Script Host reads accented folder names correctly
    let mut bytes = vec![0xFF, 0xFE];
    for u in script(exe, root).encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(d.join(NAME), bytes).is_ok()
}

/// A launcher written by an older ultron.exe, which didn't ask for the small bar.
pub fn is_old() -> bool {
    launcher().is_some_and(|l| l.to_lowercase().contains("ultron.exe") && !l.contains("--bar"))
}

pub fn disable() -> bool {
    let Some(d) = startup_dir() else { return false };
    match std::fs::remove_file(d.join(NAME)) {
        Ok(_) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}
