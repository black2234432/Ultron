//! Start with the computer. Mac: a LaunchAgent. Linux: an entry in ~/.config/autostart. Windows: the same Startup\Ultron.vbs launcher name as the Python version, so turning it on in
//! the Rust version replaces the Python one (never two Ultrons at log-in).
use std::path::{Path, PathBuf};

pub const NAME: &str = if cfg!(windows) { "Ultron.vbs" } else if cfg!(target_os = "macos") { "com.ultron.assistant.plist" } else { "ultron.desktop" };

pub fn startup_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("LaunchAgents"));
    }
    if cfg!(target_os = "linux") {
        return std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))).map(|c| c.join("autostart"));
    }
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Startup"))
}
pub fn available() -> bool {
    startup_dir().is_some()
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

/// Runs Ultron as the small bar.
pub fn script(exe: &Path, root: &Path) -> String {
    if cfg!(target_os = "macos") { plist(exe) } else if cfg!(target_os = "linux") { desktop(exe) } else { vbs(exe, root) }
}
fn plist(exe: &Path) -> String {
    let exe = exe.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
        <plist version=\"1.0\"><dict>\n  <key>Label</key><string>com.ultron.assistant</string>\n  <key>ProgramArguments</key><array><string>{exe}</string><string>--bar</string></array>\n  \
        <key>RunAtLoad</key><true/>\n  <key>LimitLoadToSessionType</key><string>Aqua</string>\n</dict></plist>\n")
}
fn desktop(exe: &Path) -> String {
    // the signs an Exec line would read as its own
    let mut quoted = String::new();
    for c in exe.display().to_string().chars() {
        match c { '"' | '`' | '$' => quoted.extend(['\\', '\\', c]), '\\' => quoted.push_str("\\\\\\\\"), '%' => quoted.push_str("%%"), _ => quoted.push(c) }
    }
    format!("[Desktop Entry]\nType=Application\nName=Ultron\nIcon=ultron\nExec=\"{quoted}\" --bar\nTerminal=false\nX-GNOME-Autostart-enabled=true\n")
}
/// Windows: from Ultron's folder.
fn vbs(exe: &Path, root: &Path) -> String {
    format!("Set sh = CreateObject(\"WScript.Shell\")\r\nsh.CurrentDirectory = \"{}\"\r\nsh.Run \"\"\"{}\"\" --bar\", 1, False\r\n",
            root.display(), exe.display())
}

pub fn enable(exe: &Path, root: &Path) -> bool {
    let Some(d) = startup_dir() else { return false };
    if std::fs::create_dir_all(&d).is_err() {
        return false;
    }
    if !cfg!(windows) { return std::fs::write(d.join(NAME), script(exe, root)).is_ok() }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_system_has_its_own_launcher() {
        assert!(vbs(Path::new("C:\\U\\ultron.exe"), Path::new("C:\\U")).contains("\"\"\"C:\\U\\ultron.exe\"\" --bar\""));
        assert!(plist(Path::new("/Applications/A & B.app/ultron")).contains("<string>/Applications/A &amp; B.app/ultron</string><string>--bar</string>"));
        assert!(desktop(Path::new("/home/a b/50% $U/ultron")).contains("Exec=\"/home/a b/50%% \\\\$U/ultron\" --bar\n"));
    }
}
