//! Ultron-Setup.exe: a double-click installs Ultron, or updates the one that is there, and starts him.
//! For tests: --yes (no question), --to <folder>, --no-start.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// ultron.exe and Microsoft's runtime files (build.rs)
#[cfg_attr(not(windows), allow(dead_code))]
static FILES: &[ultron_setup::File] = &include!(concat!(env!("OUT_DIR"), "/files.rs"));

#[cfg(windows)]
fn main() {
    use std::path::PathBuf;
    use ultron_setup::*;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let quiet = has("--yes");
    let fr = french();
    let t = |en: String, f: String| if fr { f } else { en };
    let fail = |text: String| -> ! {
        if quiet { eprintln!("{text}") } else { sorry(&text) }
        std::process::exit(1)
    };
    if FILES.is_empty() {
        fail("This setup is empty: it was built without ULTRON_PACKAGE.".into());
    }
    let to = args.iter().position(|a| a == "--to").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let there = match &to { Some(d) => Some(d.clone()).filter(|d| d.join(EXE).is_file()), None => installed() };
    let dir = there.clone().or(to).unwrap_or_else(usual_folder);
    let at = dir.display();
    let question = if there.is_some() {
        t(format!("Update Ultron?\n\n{at}\n\nYour conversations, memories, settings, keys and models stay as they are. If he is open, he is closed first."),
          format!("Mettre Ultron à jour ?\n\n{at}\n\nVos conversations, souvenirs, réglages, clés et modèles ne changent pas. S'il est ouvert, il sera d'abord fermé."))
    } else {
        t(format!("Install Ultron on this PC?\n\n{at}\n\nAt his first start he downloads his brain, his voice and his ears by himself (about 3.5 GB). Everything stays on this PC."),
          format!("Installer Ultron sur ce PC ?\n\n{at}\n\nÀ son premier démarrage, il télécharge lui-même son cerveau, sa voix et ses oreilles (environ 3,5 Go). Tout reste sur ce PC."))
    };
    if !quiet && !ask(&question) { return }
    if !close_ultron() {
        fail(t("Ultron is open and Windows didn't let me close him. Close him, then start this setup again.".into(),
               "Ultron est ouvert et Windows ne m'a pas laissé le fermer. Fermez-le, puis relancez cette installation.".into()));
    }
    if let Err(e) = place(&dir, FILES) {
        fail(t(format!("Ultron couldn't be written in {at}:\n{e}\n\nNothing was changed."), format!("Impossible d'écrire Ultron dans {at} :\n{e}\n\nRien n'a été modifié.")));
    }
    announce(&dir, there.is_none(), env!("CARGO_PKG_VERSION"), FILES.iter().map(|f| f.1.len() as u64).sum());
    if !has("--no-start") {
        if let Err(e) = std::process::Command::new(dir.join(EXE)).current_dir(&dir).spawn() {
            fail(t(format!("Ultron is installed in {at}, but Windows didn't start him: {e}"), format!("Ultron est installé dans {at}, mais Windows ne l'a pas démarré : {e}")));
        }
    }
}

#[cfg(not(windows))]
fn main() {
    println!("Ultron-Setup is for Windows ({} files inside).", FILES.len());
}
