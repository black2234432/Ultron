//! Installing, updating and removing Ultron. What is the owner's (data, config, secrets, models) is never touched by an
//! update; the new files are all written first, then swapped in one go, and the old ones come back if anything goes wrong.
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

pub const EXE: &str = "ultron.exe";
/// What is the owner's, next to ultron.exe.
pub const OWNERS: [&str; 4] = ["data", "config", "secrets", "models"];

/// A file to install: its name and what is in it.
pub type File<'a> = (&'a str, &'a [u8]);

/// Windows gives an antivirus a moment with a new file: try for three seconds.
fn patiently(what: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut left = 15;
    loop {
        match what() {
            Err(e) if left > 0 && e.kind() == std::io::ErrorKind::PermissionDenied => std::thread::sleep(std::time::Duration::from_millis(200)),
            r => return r,
        }
        left -= 1;
    }
}

fn beside(dir: &Path, name: &str, end: &str) -> PathBuf {
    dir.join(format!("{name}{end}"))
}

/// Puts the files in `dir`, in the place of older ones. If one can't be written or replaced, everything is as before.
pub fn place(dir: &Path, files: &[File]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let clean = |end: &str| for (name, _) in files { let _ = std::fs::remove_file(beside(dir, name, end)); };
    for (name, bytes) in files {
        let new = beside(dir, name, ".new");
        let written = std::fs::write(&new, bytes).and_then(|_| std::fs::File::options().write(true).open(&new)?.sync_all());
        if let Err(e) = written {
            clean(".new");
            return Err(e);
        }
    }
    let mut done = 0;
    let swapped = files.iter().try_for_each(|(name, _)| {
        let (now, old) = (dir.join(name), beside(dir, name, ".old"));
        let _ = std::fs::remove_file(&old);
        if now.exists() { patiently(|| std::fs::rename(&now, &old))?; }
        done += 1;
        patiently(|| std::fs::rename(beside(dir, name, ".new"), &now))
    });
    if swapped.is_err() {
        for (name, _) in &files[..done] {
            let old = beside(dir, name, ".old");
            if old.exists() {
                let _ = std::fs::remove_file(dir.join(name));
                let _ = patiently(|| std::fs::rename(&old, dir.join(name)));
            } else {
                let _ = std::fs::remove_file(dir.join(name)); // it wasn't there before
            }
        }
        clean(".new");
    }
    if swapped.is_ok() { clean(".old"); }
    swapped
}

/// The folder of the ultron.exe that the Startup launcher runs (core/src/autostart.rs writes it).
pub fn in_launcher(script: &str) -> Option<PathBuf> {
    let at = script.find("sh.Run \"\"\"")? + 10;
    let path = &script[at..at + script[at..].find("\"\"")?];
    // the parent, on any system the tests run on
    path.to_lowercase().ends_with("\\ultron.exe").then(|| PathBuf::from(&path[..path.len() - EXE.len() - 1]))
}

/// When Ultron was last used in this folder. None: he isn't there.
fn used(dir: &Path) -> Option<SystemTime> {
    if !dir.join(EXE).is_file() { return None }
    ["ultron.db-wal", "ultron.db", "ultron.log"].iter().filter_map(|f| dir.join("data").join(f).metadata().ok()?.modified().ok()).max()
}

/// The Ultron that was used last, in these folders and `deep` folders below.
pub fn look(places: &[(PathBuf, usize)]) -> Option<PathBuf> {
    fn into(dir: &Path, deep: usize, left: &mut usize, best: &mut Option<(SystemTime, PathBuf)>) {
        if let Some(t) = used(dir) {
            if best.as_ref().is_none_or(|b| t > b.0) { *best = Some((t, dir.to_path_buf())) }
        }
        if deep == 0 { return }
        let Ok(list) = std::fs::read_dir(dir) else { return };
        for f in list.flatten() {
            if *left == 0 { return }
            *left -= 1;
            let name = f.file_name().to_string_lossy().to_lowercase();
            if f.file_type().is_ok_and(|t| t.is_dir()) && !name.starts_with(['.', '$']) && !["appdata", "windows", "node_modules", "target"].contains(&name.as_str()) {
                into(&f.path(), deep - 1, left, best);
            }
        }
    }
    let mut best = None;
    for (dir, deep) in places {
        into(dir, *deep, &mut 20_000, &mut best);
    }
    best.map(|b| b.1)
}

/// Where files that are still in use wait to be deleted.
pub const REMOVED: &str = ".removed";

/// Removes Ultron's own files. `everything`: the owner's too (he said so); other things in the folder always stay.
/// Files that are in use (ultron.exe removes himself) go to `REMOVED`, in the same folder: a running program can't change disks.
/// True: something is there, to delete once he has closed.
pub fn remove(dir: &Path, names: &[String], everything: bool) -> std::io::Result<bool> {
    if everything && dir.join("config").join("settings.yaml").is_file() {
        for d in OWNERS {
            let d = dir.join(d);
            if d.is_dir() { std::fs::remove_dir_all(d)?; }
        }
    }
    let mut left = false;
    for name in names {
        let f = dir.join(name);
        if f.is_file() && std::fs::remove_file(&f).is_err() {
            std::fs::create_dir_all(dir.join(REMOVED))?;
            std::fs::rename(&f, dir.join(REMOVED).join(name))?;
            left = true;
        }
    }
    let _ = std::fs::remove_dir(dir); // only if nothing is left in it
    Ok(left)
}

/// Ultron's own files in his folder, for `remove`: ultron.exe and Microsoft's runtime files that came with him.
pub fn own_files(dir: &Path) -> Vec<String> {
    let own = |n: &str| { let n = n.to_lowercase(); n == EXE || n.ends_with(".dll") && ["vcruntime", "msvcp", "vcomp", "concrt", "vccorlib"].iter().any(|p| n.starts_with(p)) };
    std::fs::read_dir(dir).map(|l| l.flatten().filter_map(|f| f.file_name().into_string().ok()).filter(|n| own(n)).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(p: PathBuf) -> String { std::fs::read_to_string(p).unwrap() }

    #[test]
    fn an_update_keeps_what_is_the_owners() {
        let d = tempfile::tempdir().unwrap();
        let d = d.path().join("Ultron é");
        place(&d, &[(EXE, b"one"), ("vcruntime140.dll", b"a")]).unwrap();
        for f in OWNERS { std::fs::create_dir_all(d.join(f)).unwrap(); std::fs::write(d.join(f).join("mine"), f).unwrap(); }
        place(&d, &[(EXE, b"two"), ("vcruntime140.dll", b"b"), ("msvcp140.dll", b"c")]).unwrap();
        assert_eq!((read(d.join(EXE)), read(d.join("vcruntime140.dll")), read(d.join("msvcp140.dll"))), ("two".into(), "b".into(), "c".into()));
        for f in OWNERS { assert_eq!(read(d.join(f).join("mine")), f); }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 7, "no .new or .old left");
    }

    #[test]
    fn nothing_changes_if_one_file_fails() {
        let d = tempfile::tempdir().unwrap();
        let d = d.path();
        place(d, &[(EXE, b"one")]).unwrap();
        // a folder in the way of the second file's backup: it can't be swapped
        std::fs::write(d.join("z.dll"), "old").unwrap();
        std::fs::create_dir_all(d.join("z.dll.old/x")).unwrap();
        assert!(place(d, &[(EXE, b"two"), ("new.dll", b"n"), ("z.dll", b"z")]).is_err());
        assert_eq!((read(d.join(EXE)), read(d.join("z.dll")), d.join("new.dll").exists(), d.join("ultron.exe.new").exists()), ("one".into(), "old".into(), false, false));
        // ... or can't even be written
        std::fs::create_dir_all(d.join("y.dll.new/x")).unwrap();
        assert!(place(d, &[(EXE, b"two"), ("y.dll", b"y")]).is_err());
        assert!(read(d.join(EXE)) == "one" && !d.join("ultron.exe.new").exists());
    }

    #[test]
    fn finds_the_ultron_that_is_used() {
        let d = tempfile::tempdir().unwrap();
        let make = |p: &str, hours: u64| {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.join("data")).unwrap();
            std::fs::write(p.join(EXE), "x").unwrap();
            let db = std::fs::File::create(p.join("data/ultron.db")).unwrap();
            db.set_modified(SystemTime::now() - std::time::Duration::from_secs(hours * 3600)).unwrap();
            p
        };
        let all = || look(&[(d.path().join("Desktop"), 2), (d.path().join("Downloads"), 2), (d.path().join("none"), 2)]);
        assert_eq!(all(), None);
        make("Downloads/old/ultron", 90);
        let used = make("Desktop/ultron-windows", 2);
        make("Downloads/a/b/c", 1); // too deep
        make("Desktop/.hidden", 1);
        // unzipped but never started
        std::fs::create_dir_all(d.path().join("Downloads/new")).unwrap();
        std::fs::write(d.path().join("Downloads/new/ultron.exe"), "x").unwrap();
        assert_eq!(all(), Some(used));
    }

    #[test]
    fn the_launcher_says_where_he_is() {
        let s = "Set sh = CreateObject(\"WScript.Shell\")\r\nsh.CurrentDirectory = \"C:\\Mes Outils\"\r\nsh.Run \"\"\"C:\\Mes Outils\\ultron.exe\"\" --bar\", 1, False\r\n";
        assert_eq!(in_launcher(s), Some(PathBuf::from("C:\\Mes Outils")));
        assert_eq!(in_launcher("sh.Run \"\"\"C:\\x\\pythonw.exe\"\" ultron.py\""), None);
        assert_eq!(in_launcher(""), None);
    }

    #[test]
    fn removing_him() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("Ultron");
        let fill = || {
            place(&home, &[(EXE, b"one"), ("vcomp140.dll", b"a")]).unwrap();
            for f in OWNERS { std::fs::create_dir_all(home.join(f)).unwrap(); }
            std::fs::write(home.join("config/settings.yaml"), "x").unwrap();
        };
        fill();
        remove(&home, &own_files(&home), false).unwrap();
        assert!(!home.join(EXE).exists() && !home.join("vcomp140.dll").exists() && home.join("data").is_dir() && home.join("config/settings.yaml").is_file());
        fill();
        std::fs::write(home.join("holiday.jpg"), "not Ultron's").unwrap();
        remove(&home, &own_files(&home), true).unwrap();
        assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1, "what isn't his stays");
        std::fs::remove_file(home.join("holiday.jpg")).unwrap();
        fill();
        remove(&home, &own_files(&home), true).unwrap();
        assert!(!home.exists());
    }
}
