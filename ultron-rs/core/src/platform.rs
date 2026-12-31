//! What is different from one system to another and used in several places: where Ultron keeps his things, how he starts another
//! program, his message windows, and what the training mode looks at (idle time, program in front, sleep, battery).
//! Windows' own parts are in hands_win.rs, the Mac's in mac.rs, Linux's in linux.rs.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub const NAME: &str = if cfg!(windows) { "Windows" } else if cfg!(target_os = "macos") { "macOS" } else { "Linux" };
/// How the owner calls this machine.
pub const PC: &str = if cfg!(target_os = "macos") { "Mac" } else { "PC" };
/// Ultron's own file, for the owner's eyes.
pub const PROGRAM: &str = if cfg!(windows) { "ultron.exe" } else if cfg!(target_os = "macos") { "Ultron.app" } else { "ultron" };
/// What to type for "ultron --setup" and the others.
pub const COMMAND: &str = if cfg!(windows) { "ultron.exe" } else if cfg!(target_os = "macos") { "/Applications/Ultron.app/Contents/MacOS/ultron" } else { "ultron" };

#[cfg(windows)]
pub use crate::hands_win::{front_app, idle_seconds, keep_awake, network, power};
#[cfg(target_os = "linux")]
pub use crate::linux::{front_app, idle_seconds, keep_awake, network, power};
#[cfg(target_os = "macos")]
pub use crate::mac::{front_app, idle_seconds, keep_awake, network, power};

/// On battery with less than 40 % left.
pub fn battery_low() -> bool {
    power().is_some_and(|p| !p.plugged && p.percent < 40)
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").filter(|_| cfg!(windows)).or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Where Ultron keeps his settings, memory and models when he isn't in a folder of his own. Windows: next to ultron.exe.
/// Elsewhere programs may not write where they are installed.
pub fn data_home(exe: &Path) -> PathBuf {
    if cfg!(windows) { return exe.parent().map(Path::to_path_buf).unwrap_or_default() }
    if cfg!(target_os = "macos") { return home().join("Library").join("Application Support").join("Ultron") }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".local").join("share")).join("Ultron")
}

/// The file to start Ultron again with. (An AppImage runs from a folder that disappears: the AppImage itself.)
pub fn me() -> PathBuf {
    if cfg!(target_os = "linux") {
        if let Some(a) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()) { return a }
    }
    std::env::current_exe().unwrap_or_default()
}

/// Another program, without what an AppImage puts in the environment for Ultron alone (it would break the other one).
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    if let Some(dir) = std::env::var("APPDIR").ok().filter(|d| cfg!(target_os = "linux") && d.len() > 1) {
        for (k, v) in std::env::vars() {
            match without(&v, &dir) {
                Some(rest) if rest.is_empty() => { c.env_remove(k); }
                Some(rest) => { c.env(k, rest); }
                None => {}
            }
        }
    }
    c
}
/// A list of folders ("a:b:c") without those inside `dir`. None: nothing to change.
fn without(value: &str, dir: &str) -> Option<String> {
    value.contains(dir).then(|| value.split(':').filter(|p| !p.starts_with(dir)).collect::<Vec<_>>().join(":"))
}

/// Starts a program that lives its own life. true: it started.
pub fn launch(c: &mut Command) -> bool {
    match crate::calm::as_usual(|| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()) {
        Ok(mut p) => {
            // somebody has to take note of its end
            let _ = std::thread::Builder::new().name("launched".into()).spawn(move || p.wait());
            true
        }
        Err(_) => false,
    }
}

/// What a small system tool answers, in English. None: it isn't there, or it failed.
pub fn answer_of(program: &str, args: &[&str]) -> Option<String> {
    let o = command(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The file of a program, looked for as the terminal does.
pub fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

/// A message window, made by the system's own small tool (Mac: osascript; Linux: zenity or kdialog), so it also works when
/// Ultron's own window doesn't. It is closed when this is dropped.
pub struct Dialog(Child);

impl Dialog {
    /// `yes_no`: a question, "No" chosen first. None: this system has no such tool.
    pub fn open(title: &str, text: &str, yes_no: bool) -> Option<Self> {
        let start = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok().map(|c| {
            #[cfg(target_os = "linux")]
            crate::linux::on_top(c.id());
            Dialog(c)
        });
        if cfg!(target_os = "macos") {
            // the words are given apart: nothing in them can become a command
            let script = if yes_no {
                "on run a\nactivate\ndisplay dialog (item 2 of a) with title (item 1 of a) buttons {\"No\", \"Yes\"} default button \"No\" with icon caution\nif button returned of result is \"No\" then error number 1\nend run"
            } else {
                "on run a\nactivate\ndisplay dialog (item 2 of a) with title (item 1 of a) buttons {\"OK\"} default button \"OK\" with icon caution\nend run"
            };
            return start(Command::new("/usr/bin/osascript").args(["-e", script, title, text]));
        }
        if cfg!(windows) { return None }
        if which("zenity").is_some() {
            let mut c = command("zenity");
            c.args([if yes_no { "--question" } else { "--warning" }, "--no-markup", "--width=420"]);
            if yes_no { c.arg("--default-cancel"); }
            return start(c.arg(format!("--title={title}")).arg(format!("--text={text}")));
        }
        if which("kdialog").is_some() {
            return start(command("kdialog").arg("--title").arg(title).arg(if yes_no { "--warningyesno" } else { "--sorry" }).arg(text));
        }
        None
    }
    /// Some(yes?) once it is answered.
    pub fn answer(&mut self) -> Option<bool> {
        self.0.try_wait().ok().flatten().map(|s| s.success())
    }
    pub fn wait(mut self) -> bool {
        self.0.wait().is_ok_and(|s| s.success())
    }
}
impl Drop for Dialog {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_appimage_keeps_its_folders_to_itself() {
        assert_eq!(without("/tmp/.mount_U/usr/lib:/opt/lib", "/tmp/.mount_U").as_deref(), Some("/opt/lib"));
        assert_eq!(without("/tmp/.mount_U/usr/lib", "/tmp/.mount_U").as_deref(), Some(""));
        assert_eq!(without("/opt/lib", "/tmp/.mount_U"), None);
    }
    #[test]
    fn his_own_folder() {
        let d = data_home(Path::new("C:/Ultron/ultron.exe"));
        assert!(d.ends_with("Ultron"), "{}", d.display());
        if !cfg!(windows) { assert!(d.is_absolute()) }
    }
}

/// Programs he has started for himself, not for the owner (only their numbers): the tools', the graphics card's trial.
static HELPERS: parking_lot::Mutex<Vec<u32>> = parking_lot::Mutex::new(Vec::new());
pub fn helper(pid: u32) {
    HELPERS.lock().push(pid);
}
/// He closes for good: they end too, with everything they have started (npx starts node). `goodbye` lets them go by themselves.
pub fn end_helpers(goodbye: impl FnOnce()) {
    let family = family(&std::mem::take(&mut *HELPERS.lock()));
    goodbye();
    if family.is_empty() { return }
    std::thread::sleep(std::time::Duration::from_millis(300));
    end(&family);
}
/// These programs of his and everything they started: (number, when it was started).
fn family(roots: &[u32]) -> Vec<(u32, u64)> {
    let Ok(mut sys) = sysinfo::System::new() else { return vec![] };
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().without_tasks());
    let me = sysinfo::Pid::from_u32(std::process::id());
    let mut all: Vec<sysinfo::Pid> = roots.iter().map(|p| sysinfo::Pid::from_u32(*p)).filter(|p| sys.process(*p).is_some_and(|x| x.parent() == Some(me))).collect();
    let mut i = 0;
    while i < all.len() {
        let up = all[i];
        all.extend(sys.processes().values().filter(|p| p.parent() == Some(up) && p.thread_kind().is_none()).map(|p| p.pid()).filter(|p| !all.contains(p)).collect::<Vec<_>>());
        i += 1;
    }
    all.iter().filter_map(|p| Some((p.as_u32(), sys.process(*p)?.start_time()))).collect()
}
/// Ends those that are still there (the number of one that has gone may belong to another program: then the start differs).
fn end(family: &[(u32, u64)]) {
    let Ok(mut sys) = sysinfo::System::new() else { return };
    let pids: Vec<_> = family.iter().map(|p| sysinfo::Pid::from_u32(p.0)).collect();
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&pids), true, sysinfo::ProcessRefreshKind::nothing().without_tasks());
    for (pid, since) in family {
        if let Some(p) = sys.process(sysinfo::Pid::from_u32(*pid)).filter(|p| p.start_time() == *since) { p.kill(); }
    }
}
