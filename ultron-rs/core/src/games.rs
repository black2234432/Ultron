//! A game starts: Ultron closes. Not only his window: the brain, the ears, the tool programs he started, all of him, so that the
//! game has the whole PC. A look every 2 seconds at which programs are new (their name and their file, nothing else) is
//! enough. A game that was open before him doesn't close him: the owner started him on purpose.
use super::Ultron;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// What closes the program for good: the window's side (app/src/main.rs), or a test.
pub type Quit = Box<dyn Fn() + Send + Sync>;
#[derive(Default)]
pub struct Games {
    quit: Mutex<Option<Quit>>,
}

const EVERY: Duration = Duration::from_secs(2);
/// A program is looked at this many times: for a moment after its start, its file isn't known yet.
const LOOKS: u8 = 3;

// ------------------------------------------------------------------------------------------------- what is a game

/// Where shops and publishers put games: the next folder is the game.
const HOMES: [&str; 13] = ["/steamapps/common/", "/epic games/", "/riot games/", "/gog games/", "/gog galaxy/games/", "/ubisoft game launcher/games/", "/ea games/", "/origin games/",
                           "/xboxgames/", "/rockstar games/", "/amazon games/library/", "/battle.net games/", "/itch/apps/"];
/// In those folders, but not games: tools, engines and the shops themselves.
const TOOLS: [&str; 39] = ["launcher", "directxredist", "steamworks", "steamvr", "steam controller", "proton", "steamlinuxruntime", "steam linux runtime", "riot client", "riot vanguard", "social club", "ubisoft connect", "ue_", "epic online services",
    "blender", "wallpaper_engine", "wallpaper engine", "aseprite", "obs studio", "krita", "godot", "gamemaker", "rpg maker", "rpgmaker", "soundpad", "vtube studio", "lossless scaling", "borderless gaming",
    "virtual desktop", "fpsvr", "substance", "livesplit", "displayfusion", "mydockfinder", "voicemod", "source sdk", "sourcefilmmaker", "crosshair", "fences"];
/// Beside a game, or before it: not the game.
const HELPERS: [&str; 17] = ["unins", "setup", "install", "redist", "dxsetup", "crash", "report", "easyanticheat", "beservice", "battleye", "update", "patcher", "cefprocess", "webhelper", "webview", "overlay", "service"];
/// Games known by their program, wherever they are.
const KNOWN: [(&str, &str); 48] = [("robloxplayerbeta", "Roblox"), ("minecraft.windows", "Minecraft"), ("minecraftlauncher", ""), ("cs2", "Counter-Strike 2"), ("csgo", "Counter-Strike"), ("valorant", "Valorant"), ("league of legends", "League of Legends"),
    ("leagueclient", "League of Legends"), ("gta5", "GTA V"), ("gta5_enhanced", "GTA V"), ("gta_sa", "GTA San Andreas"), ("gta-sa", "GTA San Andreas"), ("gta-vc", "GTA Vice City"), ("fivem", "FiveM"), ("rdr2", "Red Dead Redemption 2"), ("rocketleague", "Rocket League"),
    ("fortnitelauncher", "Fortnite"), ("overwatch", "Overwatch"), ("wow", "World of Warcraft"), ("wowclassic", "World of Warcraft"), ("diablo iv", "Diablo IV"), ("hearthstone", "Hearthstone"), ("sc2_x64", "StarCraft II"), ("cod", "Call of Duty"), ("modernwarfare", "Call of Duty"),
    ("genshinimpact", "Genshin Impact"), ("starrail", "Honkai: Star Rail"), ("zenlesszonezero", "Zenless Zone Zero"), ("osu!", "osu!"), ("eafc", "EA Sports FC"), ("fifa", "FIFA"), ("pes20", "PES"), ("efootball", "eFootball"), ("r5apex", "Apex Legends"), ("dota2", "Dota 2"), ("tslgame", "PUBG"),
    ("eldenring", "Elden Ring"), ("witcher3", "The Witcher 3"), ("cyberpunk2077", "Cyberpunk 2077"), ("forzahorizon", "Forza Horizon"), ("samp", "GTA San Andreas"), ("pcsx2", "PCSX2"), ("rpcs3", "RPCS3"), ("dolphin-emu", "Dolphin"), ("ppsspp", "PPSSPP"), ("retroarch", "RetroArch"), ("ryujinx", "Ryujinx"), ("duckstation", "DuckStation")];
/// Never games, even when Windows wrote them down as one or when they fill the screen.
const OTHERS: [&str; 34] = ["chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "vlc", "mpc-hc", "mpc-be", "mpv", "potplayer", "wmplayer", "video.ui", "microsoft.media.player", "powerpnt", "code", "devenv", "rider", "idea", "blender", "obs", "spotify", "discord",
    "steam", "epicgameslauncher", "photoshop", "premiere", "afterfx", "resolve", "explorer", "zoom", "teams", "ultron", "netflix"];

/// One running program.
#[derive(Debug, Clone, Default)]
pub struct Program {
    pub name: String,
    pub path: String,
    /// Linux: Windows games run inside Wine, and only the command says which
    pub args: Vec<String>,
}

/// Letters and digits only: "Rocket League" is "RocketLeague".
fn bare(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}
fn stem(name: &str) -> String {
    let low = name.to_lowercase();
    low.strip_suffix(".exe").or(low.strip_suffix(".app")).unwrap_or(&low).to_string()
}
/// Is it one the owner named? (his words, already `bare`)
fn named(list: &[String], stem: &str, title: &str) -> bool {
    let (s, t) = (bare(stem), bare(title));
    list.iter().any(|w| !w.is_empty() && (*w == s || *w == t || (w.chars().count() >= 4 && (s.starts_with(w.as_str()) || t.starts_with(w.as_str())))))
}

/// The game's folder in this path, if it is in a place for games.
fn from_folder(path: &str) -> Option<String> {
    let clean = path.replace('\\', "/");
    let low = clean.to_ascii_lowercase(); // same length: the title is cut out of `clean`
    let at = HOMES.iter().find_map(|h| low.find(h).map(|i| i + h.len()))?;
    let (title, rest) = clean[at..].split_once('/')?; // (a file right in the folder of all games is the shop's)
    let (t, inside) = (title.to_lowercase(), rest.to_lowercase());
    let helper = inside.contains("_commonredist") || HELPERS.iter().any(|h| stem(inside.rsplit('/').next().unwrap_or("")).contains(h));
    (!title.is_empty() && !helper && !TOOLS.iter().any(|x| t.starts_with(x))).then(|| title.to_string())
}

/// The name of the game this program is, or None. `mine` and `never`: the owner's own lists; `noted`: the files Windows itself
/// has recognised as games (lower case).
pub fn game(p: &Program, mine: &[String], never: &[String], noted: &HashSet<String>) -> Option<String> {
    let s = stem(&p.name);
    let title = title_of(p, &s, mine, noted)?;
    (!named(never, &s, &title)).then_some(title)
}
fn title_of(p: &Program, s: &str, mine: &[String], noted: &HashSet<String>) -> Option<String> {
    if s.is_empty() || s.starts_with("ultron") { return None }
    if named(mine, s, "") { return Some(p.name.trim_end_matches(".exe").to_string()) }
    if let Some((_, title)) = KNOWN.iter().find(|k| s == k.0 || (k.0.len() >= 4 && s.strip_prefix(k.0).is_some_and(|r| r.starts_with(|c: char| c == '-' || c == '_' || c == ' ' || c.is_ascii_digit())))) {
        return (!title.is_empty()).then(|| title.to_string());
    }
    let low = p.path.to_lowercase().replace('\\', "/");
    // Minecraft runs in a Java that its launcher brings along
    if s.starts_with("java") && (["minecraft", "4297127d64ec6", "tlauncher", "prismlauncher", "lunarclient", "badlion"].iter().any(|m| low.contains(m)) || p.args.iter().any(|a| a.contains("net.minecraft") || a.contains("--gameDir"))) {
        return Some("Minecraft".into());
    }
    if let Some(t) = from_folder(&p.path) { return Some(t) }
    if s == "reaper" || p.name.to_lowercase().ends_with(".exe") || s.starts_with("wine") {
        // the first arguments are Steam's own tools (its runtime, Proton): the game comes last
        if let Some(t) = p.args.iter().rev().find_map(|a| from_folder(a)) { return Some(t) }
    }
    if OTHERS.iter().any(|o| s == *o || (o.len() > 4 && s.starts_with(o))) { return None }
    // every game made with Unreal is called like this
    if let Some(t) = s.strip_suffix("-win64-shipping").or(s.strip_suffix("-wingdk-shipping")) { return Some(t.to_string()) }
    noted.contains(&p.path.to_lowercase()).then(|| p.name.trim_end_matches(".exe").to_string())
}

/// The program files that Windows' game bar has recognised as games.
#[cfg(windows)]
fn noted() -> HashSet<String> {
    use windows_sys::Win32::System::Registry::*;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (mut out, mut key) = (HashSet::new(), std::ptr::null_mut());
    // SAFETY: names end with 0, buffers are given with their size, the key is closed.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide("System\\GameConfigStore\\Children").as_ptr(), 0, KEY_READ, &mut key) != 0 { return out }
        for i in 0..2000 {
            let (mut name, mut n) = ([0u16; 256], 256u32);
            if RegEnumKeyExW(key, i, name.as_mut_ptr(), &mut n, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 { break }
            let (mut text, mut bytes) = ([0u16; 1024], 2048u32);
            if RegGetValueW(key, name.as_ptr(), wide("MatchedExeFullPath").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut bytes) == 0 {
                out.insert(String::from_utf16_lossy(&text[..(bytes as usize / 2).min(1024)]).trim_end_matches('\0').to_lowercase());
            }
        }
        RegCloseKey(key);
    }
    out
}
#[cfg(not(windows))]
fn noted() -> HashSet<String> { HashSet::new() }

/// Something has taken the whole screen for itself, as only games do. (Windows)
fn whole_screen() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
        let mut s = 0;
        // SAFETY: fills one number
        return unsafe { SHQueryUserNotificationState(&mut s) } == 0 && s == QUNS_RUNNING_D3D_FULL_SCREEN;
    }
    #[cfg(not(windows))]
    false
}

// ------------------------------------------------------------------------------------------------- looking

/// Which programs are new, and which games were there before.
#[derive(Default)]
pub struct Watch {
    seen: HashMap<u32, u8>,
    /// the games already open when he started, with their programs: forgotten when they are closed
    before: HashMap<String, HashSet<u32>>,
    /// the programs of the first look: one of them may only show later that it is a game
    first: HashSet<u32>,
    begun: bool,
}

impl Watch {
    /// One look at the running programs. `more` says a program's file; `is` its game. Some: a game has just started.
    pub fn step(&mut self, now: &[u32], more: &mut dyn FnMut(&[u32]) -> Vec<(u32, Program)>, is: &dyn Fn(&Program) -> Option<String>) -> Option<String> {
        let alive: HashSet<u32> = now.iter().copied().collect();
        self.seen.retain(|p, _| alive.contains(p));
        if !self.begun { self.first = alive.clone() }
        self.before.retain(|_, pids| { pids.retain(|p| alive.contains(p)); !pids.is_empty() });
        let new: Vec<u32> = now.iter().copied().filter(|p| self.seen.get(p).copied().unwrap_or(0) < LOOKS).collect();
        for p in &new { *self.seen.entry(*p).or_default() += 1 }
        let mut started = None;
        for (pid, p) in if new.is_empty() { vec![] } else { more(&new) } {
            let Some(title) = is(&p) else { continue };
            match self.before.get_mut(&title) {
                Some(pids) => { pids.insert(pid); }
                None if self.first.contains(&pid) => { self.before.insert(title, HashSet::from([pid])); }
                None => started = started.or(Some(title)),
            }
        }
        self.begun = true;
        self.first.retain(|p| alive.contains(p));
        started
    }
    /// The game that fills the screen now: new, or there before him?
    fn screen(&mut self, title: Option<String>, first: bool) -> Option<String> {
        let t = title?;
        if first { self.before.entry(t.clone()).or_default(); }
        (!self.before.contains_key(&t)).then_some(t)
    }
}

/// The real programs of this PC.
fn programs(sys: &mut sysinfo::System, only: Option<&[u32]>) -> Vec<(u32, Program)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    let pids: Option<Vec<sysinfo::Pid>> = only.map(|o| o.iter().map(|p| sysinfo::Pid::from_u32(*p)).collect());
    let what = match &pids {
        None => ProcessRefreshKind::nothing().without_tasks(),
        Some(_) if cfg!(target_os = "linux") => ProcessRefreshKind::nothing().without_tasks().with_exe(UpdateKind::Always).with_cmd(UpdateKind::Always),
        Some(_) => ProcessRefreshKind::nothing().without_tasks().with_exe(UpdateKind::OnlyIfNotSet),
    };
    sys.refresh_processes_specifics(pids.as_ref().map_or(ProcessesToUpdate::All, |p| ProcessesToUpdate::Some(p)), only.is_none(), what);
    let one = |p: &sysinfo::Process| (p.pid().as_u32(), Program {
        name: p.name().to_string_lossy().into_owned(),
        path: p.exe().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default(),
        args: p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect(),
    });
    match pids {
        None => sys.processes().values().filter(|p| p.thread_kind().is_none()).map(one).collect(),
        Some(p) => p.iter().filter_map(|p| sys.process(*p)).map(one).collect(),
    }
}

impl Ultron {
    /// The window's side gives the way out.
    pub fn set_quitter(&self, f: Quit) {
        *self.games.quit.lock() = Some(f);
    }
    fn words(&self, key: &str) -> Vec<String> {
        self.prefs.get(key).as_array().map(|a| a.iter().filter_map(Value::as_str).map(bare).collect()).unwrap_or_default()
    }

    /// Looks every 2 seconds, for as long as he runs.
    pub(super) fn watch_games(&self) {
        let Ok(mut sys) = sysinfo::System::new() else { return };
        let (mut w, mut files, mut n) = (Watch::default(), noted(), 0u32);
        loop {
            let first = !w.begun;
            let (mine, never) = (self.words("games_mine"), self.words("games_never"));
            let now: Vec<u32> = programs(&mut sys, None).into_iter().map(|p| p.0).collect();
            // (Windows adds a game to its list when it starts: read again now and then)
            if n % 5 == 4 && cfg!(windows) { files = noted() }
            n = n.wrapping_add(1);
            let found = w.step(&now, &mut |new| programs(&mut sys, Some(new)), &|p| game(p, &mine, &never, &files));
            let front = whole_screen().then(crate::platform::front_app).flatten().and_then(|(name, path)| {
                let s = stem(&name);
                let title = game(&Program { name: name.clone(), path, args: vec![] }, &mine, &never, &files).unwrap_or(s.clone());
                (!OTHERS.iter().any(|o| s.starts_with(o)) && !named(&never, &s, &title)).then_some(title)
            });
            if let Some(title) = found.or(w.screen(front, first)) {
                if self.prefs.get_bool("game_close") && self.leave_for(&title) { return }
            }
            std::thread::sleep(EVERY);
        }
    }

    /// Everything of his ends, then he does. false: nobody can close him (a test without a way out).
    pub fn leave_for(&self, title: &str) -> bool {
        if self.games.quit.lock().is_none() { return false }
        println!("[games] {title} started: closing");
        self.prefs.mark("closed_for", json!({"game": title, "at": super::now()}));
        self.store.log("system", &format!("Closed for {title}"));
        self.voice.stop();
        self.modeler.cancel.0.store(true, Ordering::SeqCst);
        self.teacher.halt();
        crate::platform::end_helpers(|| self.mcp.close_all());
        if let Some(quit) = self.games.quit.lock().as_ref() { quit() }
        true
    }

    /// Back after a game: he says why he was gone.
    pub(super) fn back_from_game(&self) {
        let v = self.prefs.get("closed_for");
        let Some(title) = v["game"].as_str() else { return };
        self.prefs.mark("closed_for", Value::Null);
        let at = chrono::DateTime::from_timestamp(v["at"].as_f64().unwrap_or(0.0) as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
        let mut text = format!("I closed at {at} to leave the whole PC to {title}, sir.");
        let told: Vec<Value> = self.prefs.get("games_told").as_array().cloned().unwrap_or_default();
        if !told.iter().any(|t| t == title) {
            text += &format!(" If that isn't a game, tell me \"{title} is not a game\".");
            self.prefs.mark("games_told", json!(told.into_iter().chain([json!(title)]).collect::<Vec<_>>()));
        }
        self.store.add_message("ultron", &text, "system", None, "en");
    }

    /// "Paint is not a game", "Notepad is a game". "it": the last one he closed for.
    pub(super) fn game_said(&self, name: &str, yes: bool) -> Value {
        let last = || self.prefs.get("games_told").as_array().and_then(|a| a.last()?.as_str().map(str::to_string));
        let it = ["it", "this", "that", "ce", "c", "ça", "ca"].contains(&name.to_lowercase().as_str());
        let Some(name) = (if it { last() } else { Some(name.trim().to_string()) }).filter(|n| !bare(n).is_empty()) else { return super::err("unknown") };
        for (key, put) in [("games_mine", yes), ("games_never", !yes)] {
            let mut list: Vec<String> = self.prefs.get(key).as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
            list.retain(|x| bare(x) != bare(&name));
            if put { list.push(name.clone()) }
            self.prefs.mark(key, json!(list));
        }
        self.store.log("system", &if yes { format!("{name} is a game") } else { format!("{name} isn't a game") });
        json!({"ok": true, "name": name})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(path: &str) -> Program {
        Program { name: path.rsplit(['\\', '/']).next().unwrap().into(), path: path.into(), args: vec![] }
    }
    fn is(path: &str) -> Option<String> {
        game(&p(path), &[], &[], &HashSet::new())
    }

    #[test]
    fn knows_games() {
        for (path, title) in [
            (r"D:\SteamLibrary\steamapps\common\Hollow Knight\hollow_knight.exe", "Hollow Knight"), (r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe", "Counter-Strike 2"),
            (r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe", "Fortnite"), (r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe", "Valorant"),
            (r"C:\Riot Games\League of Legends\LeagueClient.exe", "League of Legends"), (r"C:\Games\Something\Hidden-Win64-Shipping.exe", "hidden"), (r"C:\Users\a\AppData\Local\Roblox\Versions\version-1\RobloxPlayerBeta.exe", "Roblox"),
            (r"C:\XboxGames\Halo Infinite\Content\HaloInfinite.exe", "Halo Infinite"), (r"D:\GTA V\GTA5.exe", "GTA V"), (r"C:\Users\a\AppData\Roaming\.minecraft\runtime\java-runtime-delta\bin\javaw.exe", "Minecraft"),
            (r"C:\Users\a\AppData\Local\Packages\Microsoft.4297127D64EC6_8wekyb3d8bbwe\LocalCache\Local\runtime\java-runtime-delta\bin\javaw.exe", "Minecraft"), (r"D:\FIFA 23\FIFA23.exe", "FIFA"),
            ("/home/a/.local/share/Steam/steamapps/common/Dota 2 beta/game/bin/linuxsteamrt64/dota2", "Dota 2"), ("/Users/a/Library/Application Support/Steam/steamapps/common/Hades/Hades.app/Contents/MacOS/Hades", "Hades")] {
            assert_eq!(is(path).as_deref(), Some(title), "{path}");
        }
        // Steam on Linux: a Windows game inside Proton
        let args = ["/home/a/.steam/ubuntu12_32/reaper", "SteamLaunch", "AppId=1", "--", "/home/a/.local/share/Steam/steamapps/common/SteamLinuxRuntime_sniper/_v2-entry-point", "/home/a/.local/share/Steam/steamapps/common/Proton 10.0/proton",
                    "waitforexitandrun", "/home/a/.local/share/Steam/steamapps/common/Celeste/Celeste.exe"].map(String::from).to_vec();
        assert_eq!(game(&Program { name: "reaper".into(), path: "/home/a/.steam/ubuntu12_32/reaper".into(), args }, &[], &[], &HashSet::new()).as_deref(), Some("Celeste"));
    }

    #[test]
    fn leaves_the_rest_alone() {
        for path in [r"C:\Program Files (x86)\Steam\steam.exe", r"C:\Program Files (x86)\Steam\bin\cef\steamwebhelper.exe", r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe",
            r"C:\Riot Games\Riot Client\RiotClientServices.exe", r"C:\Program Files\Riot Vanguard\vgtray.exe", r"D:\SteamLibrary\steamapps\common\Blender\blender.exe", r"D:\SteamLibrary\steamapps\common\wallpaper_engine\wallpaper64.exe",
            r"D:\SteamLibrary\steamapps\common\Hades\_CommonRedist\vcredist\2022\VC_redist.x64.exe", r"D:\SteamLibrary\steamapps\common\Hades\UnityCrashHandler64.exe", r"C:\Program Files\Epic Games\UE_5.4\Engine\Binaries\Win64\UnrealEditor.exe",
            r"C:\Users\a\AppData\Local\Programs\Microsoft VS Code\Code.exe", r"C:\Program Files\Google\Chrome\Application\chrome.exe", r"C:\Program Files\Java\jdk-21\bin\java.exe", r"C:\XboxGames\GameSave\MinecraftLauncher.exe",
            r"C:\Ultron\ultron.exe", r"C:\Windows\System32\codegen.exe", r"C:\work\cs2json.exe", "/home/a/.local/share/Steam/steamapps/common/Proton 10.0/files/bin/wineserver", "", r"C:\Program Files (x86)\Steam\steamapps\common\readme.exe"] {
            assert_eq!(is(path), None, "{path}");
        }
    }

    #[test]
    fn the_owner_decides() {
        let list = |w: &[&str]| w.iter().map(|x| bare(x)).collect::<Vec<_>>();
        let none = HashSet::new();
        let mine = p(r"E:\old\Heroes3.exe");
        assert_eq!(game(&mine, &[], &[], &none), None);
        assert_eq!(game(&mine, &list(&["heroes 3"]), &[], &none).as_deref(), Some("Heroes3"));
        // Windows' own list, but not for a browser
        let noted = HashSet::from([r"e:\old\heroes3.exe".to_string(), r"c:\chrome.exe".into()]);
        assert_eq!(game(&mine, &[], &[], &noted).as_deref(), Some("Heroes3"));
        assert_eq!(game(&p(r"C:\chrome.exe"), &[], &[], &noted), None);
        let steam = p(r"D:\steamapps\common\Stardew Valley\StardewModdingAPI.exe");
        assert_eq!(game(&steam, &[], &list(&["Stardew Valley"]), &none), None);
        assert_eq!(game(&steam, &[], &list(&["Star"]), &none), None); // the start of the name is enough
        assert_eq!(game(&steam, &[], &list(&["st"]), &none).as_deref(), Some("Stardew Valley"));
    }

    #[test]
    fn only_a_new_game_closes_him() {
        let what: HashMap<u32, Program> = [(1, p("/usr/bin/bash")), (2, p("/g/steamapps/common/Hades/Hades")), (3, p("/g/steamapps/common/Hades/HadesTwo")), (4, p("/g/steamapps/common/Celeste/Celeste"))].into();
        let mut w = Watch::default();
        let mut asked = 0;
        let mut look = |w: &mut Watch, now: &[u32]| w.step(now, &mut |new| { asked += new.len(); new.iter().map(|n| (*n, what[n].clone())).collect() }, &|p| game(p, &[], &[], &HashSet::new()));
        assert_eq!(look(&mut w, &[1, 2]), None); // Hades was open before him
        assert_eq!(look(&mut w, &[1, 2, 3]), None); // and starts another of its programs
        assert_eq!(look(&mut w, &[1, 2, 3, 4]).as_deref(), Some("Celeste"));
        assert_eq!(look(&mut w, &[1]), None);
        assert_eq!(look(&mut w, &[1, 2]).as_deref(), Some("Hades")); // closed, and started again
        // one that was just loading when he started, still without its file
        let mut slow = Watch::default();
        assert_eq!(slow.step(&[4], &mut |_| vec![(4, Program::default())], &|p| game(p, &[], &[], &HashSet::new())), None);
        assert_eq!(look(&mut slow, &[4]), None);
        assert_eq!(look(&mut slow, &[4, 2]).as_deref(), Some("Hades"));
        for _ in 0..9 { look(&mut w, &[1]); }
        assert!(asked < 20, "{asked}"); // an old program isn't looked at any more
    }

    #[test]
    fn the_programs_of_this_pc() {
        let mut sys = sysinfo::System::new().unwrap();
        let me = std::process::id();
        let all = programs(&mut sys, None);
        assert!(all.iter().any(|p| p.0 == me));
        let t = std::time::Instant::now();
        for _ in 0..20 { programs(&mut sys, None); }
        println!("one look at {} programs: {:.2} ms", all.len(), t.elapsed().as_secs_f64() * 50.0);
        let mine = programs(&mut sys, Some(&[me]));
        assert!(mine.len() == 1 && std::path::Path::new(&mine[0].1.path).is_file(), "{mine:?}");
    }
}
