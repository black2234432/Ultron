//! Spotify in Rust: the same cases as tests/test_music.py. A fake Spotify Web API (behind the `Http`
//! helper) records what Ultron asks for; nothing talks to the real Spotify.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ultron_core::net::{Http, Offline, Req};
use ultron_core::pc::{Os, Pc};
use ultron_core::spotify::Spotify;
use ultron_core::Ultron;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const CID: &str = "0123456789abcdef0123456789ABCDEF";

fn track(name: &str, artist: &str, id: &str) -> Value {
    json!({"name": name, "uri": format!("spotify:track:{id}"), "id": id, "artists": [{"name": artist}],
           "album": {"name": "Random Access Memories", "images": [{"url": "big"}, {"url": "mid"}, {"url": "small"}]},
           "duration_ms": 240000})
}

struct Api {
    calls: Vec<(String, Value)>,
    devices: Vec<Value>,
    playlists: Vec<Value>,
    catalog: HashMap<String, Vec<Value>>,
    playing: Option<Value>,
    is_playing: bool,
    /// name -> (status, message, reason): the next call of that name fails
    fail_next: HashMap<String, (u16, String, String)>,
    offline: bool,
    tokens: Vec<HashMap<String, String>>,
}

impl Default for Api {
    fn default() -> Self {
        let catalog = [
            ("artist", vec![json!({"name": "Daft Punk", "uri": "spotify:artist:daft"})]),
            ("track", vec![Value::Null, track("Get Lucky", "Daft Punk", "lucky")]),
            ("album", vec![json!({"name": "Discovery", "uri": "spotify:album:disco", "artists": [{"name": "Daft Punk"}]})]),
            ("playlist", vec![Value::Null, json!({"name": "Jazz Classics", "uri": "spotify:playlist:jazz", "owner": {"display_name": "Spotify"}})]),
        ].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        Self {
            calls: vec![],
            devices: vec![json!({"id": "pc1", "name": "LAPTOP", "type": "Computer", "is_active": false})],
            playlists: vec![json!({"name": "Focus", "uri": "spotify:playlist:focus"}), json!({"name": "Chill Vibes", "uri": "spotify:playlist:chill"}),
                            json!({"name": "Sport 2026", "uri": "spotify:playlist:sport"})],
            catalog,
            playing: Some(track("Get Lucky", "Daft Punk", "lucky")),
            is_playing: true,
            fail_next: HashMap::new(),
            offline: false,
            tokens: vec![],
        }
    }
}

#[derive(Clone, Default)]
struct FakeSpotify(Arc<Mutex<Api>>);

impl FakeSpotify {
    fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().calls.iter().map(|c| c.0.clone()).collect()
    }
    fn last(&self) -> (String, Value) {
        self.0.lock().unwrap().calls.last().cloned().unwrap()
    }
    fn fail(&self, name: &str, status: u16, msg: &str, reason: &str) {
        self.0.lock().unwrap().fail_next.insert(name.into(), (status, msg.into(), reason.into()));
    }
}

impl Http for FakeSpotify {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
        let mut a = self.0.lock().unwrap();
        if a.offline {
            return Err(Offline("Failed to establish a new connection".into()));
        }
        if req.url == "https://accounts.spotify.com/api/token" {
            a.tokens.push(req.form.clone().unwrap().into_iter().collect());
            let n = a.tokens.len();
            return Ok((200, json!({"access_token": format!("fresh{n}"), "token_type": "Bearer", "expires_in": 3600, "scope": "x"})));
        }
        let path = req.url.strip_prefix("https://api.spotify.com/v1/").expect("only the Spotify API");
        assert!(req.headers.iter().any(|(k, v)| k == "Authorization" && v.starts_with("Bearer ")));
        let p = |k: &str| req.p(k).map(str::to_string);
        let body = req.body.clone().unwrap_or(json!({}));
        let (name, args) = match (req.method.as_str(), path) {
            ("GET", "me/player/devices") => ("devices", json!({})),
            ("GET", "me/playlists") => ("playlists", json!({})),
            ("GET", "search") => ("search", json!({"q": p("q"), "type": p("type"), "limit": p("limit").unwrap().parse::<u32>().unwrap()})),
            ("PUT", "me/player/play") => ("play", json!({"device_id": p("device_id"), "context_uri": body["context_uri"], "uris": body["uris"]})),
            ("PUT", "me/player") => ("transfer", json!({"device_id": body["device_ids"][0], "play": body["play"]})),
            ("PUT", "me/player/pause") => ("pause", json!({})),
            ("POST", "me/player/next") => ("next", json!({})),
            ("POST", "me/player/previous") => ("prev", json!({})),
            ("PUT", "me/player/shuffle") => ("shuffle", json!({"state": p("state")})),
            ("PUT", "me/player/volume") => ("volume", json!({"volume_percent": p("volume_percent")})),
            ("GET", "me/player") => ("playback", json!({})),
            ("GET", "me/tracks") => ("saved", json!({})),
            ("PUT", "me/tracks") => ("save", json!({"ids": p("ids")})),
            other => panic!("unexpected call {other:?}"),
        };
        a.calls.push((name.into(), args));
        if let Some((status, msg, reason)) = a.fail_next.remove(name) {
            return Ok((status, json!({"error": {"status": status, "message": msg, "reason": reason}})));
        }
        Ok(match name {
            "devices" => (200, json!({"devices": a.devices})),
            "playlists" => {
                let off: usize = req.p("offset").unwrap().parse().unwrap();
                let lim: usize = req.p("limit").unwrap().parse().unwrap();
                (200, json!({"items": a.playlists.iter().skip(off).take(lim).collect::<Vec<_>>(), "next": null}))
            }
            "search" => {
                let mut out = json!({});
                for k in req.p("type").unwrap().split(',') {
                    out[format!("{k}s")] = json!({"items": a.catalog.get(k).cloned().unwrap_or_default()});
                }
                (200, out)
            }
            "play" => { a.is_playing = true; (204, json!({})) }
            "pause" => { a.is_playing = false; (204, json!({})) }
            "playback" => match &a.playing {
                None => (204, json!({})),
                Some(t) => (200, json!({"is_playing": a.is_playing, "item": t, "progress_ms": 1000,
                                        "device": {"name": "LAPTOP", "volume_percent": 60}, "shuffle_state": false})),
            },
            "saved" => (200, json!({"items": [{"track": track("One More Time", "Daft Punk", "omt")}]})),
            _ => (204, json!({})),
        })
    }
}

struct Keys(Arc<Mutex<Vec<u8>>>);
impl Os for Keys {
    fn real(&self) -> bool { true }
    fn press(&self, vk: u8) -> bool { self.0.lock().unwrap().push(vk); true }
    fn volume_get(&self) -> Result<(f32, bool), String> { Ok((0.4, false)) }
    fn volume_set(&self, _: f32) -> Result<(), String> { Ok(()) }
    fn volume_mute(&self, _: bool) -> Result<(), String> { Ok(()) }
    fn lock_workstation(&self) -> bool { true }
    fn screenshot(&self, _: &Path) -> bool { false }
    fn running(&self) -> Option<Vec<String>> { None }
    fn taskkill(&self, _: &str) -> bool { false }
}

struct T {
    dir: tempfile::TempDir,
    u: Arc<Ultron>,
    api: FakeSpotify,
    keys: Arc<Mutex<Vec<u8>>>,
    opened: Arc<Mutex<Vec<String>>>,
}

fn write_token(dir: &Path, expires_at: f64) {
    std::fs::create_dir_all(dir.join("secrets")).unwrap();
    std::fs::write(dir.join("secrets/spotify.json"), json!({"client_id": CID}).to_string()).unwrap();
    std::fs::write(dir.join("secrets/spotify_token.json"),
                   json!({"access_token": "t", "refresh_token": "r1", "expires_at": expires_at as i64}).to_string()).unwrap();
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
}

fn setup(connected: bool) -> T {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    for f in ["settings.yaml", "apps.yaml"] {
        std::fs::copy(Path::new(REPO).join("config").join(f), dir.path().join("config").join(f)).unwrap();
    }
    if connected {
        write_token(dir.path(), now() + 3600.0);
    }
    let api = FakeSpotify::default();
    let u = Ultron::with_http(dir.path(), &dir.path().join("Ultron.exe"), Arc::new(api.clone())).unwrap();
    *u.spotify().device_wait.lock() = 0.2;
    let keys = Arc::new(Mutex::new(vec![]));
    u.set_pc(Pc::new(Box::new(Keys(keys.clone())), None));
    let opened = Arc::new(Mutex::new(vec![]));
    let rec = opened.clone();
    u.set_opener(Box::new(move |t| rec.lock().unwrap().push(t.to_string())));
    T { dir, u, api, keys, opened }
}

impl T {
    fn say(&self, text: &str) -> Value {
        self.u.call("send_message", &[json!(text)]).unwrap()
    }
    fn reply(&self, text: &str) -> String {
        self.say(text)["reply"].as_str().unwrap().to_string()
    }
}

// --- Spotify through the router (connected) ----------------------------------------------------

#[test]
fn play_my_playlist_en_fr() {
    let t = setup(true);
    let r = t.say("Ultron, play my Focus playlist");
    assert_eq!((r["reply"].as_str(), r["lang"].as_str()), (Some("Playing your Focus playlist, sir."), Some("en")));
    assert!(t.api.0.lock().unwrap().calls.contains(&("play".into(), json!({"device_id": "pc1", "context_uri": "spotify:playlist:focus", "uris": null}))));
    let r = t.say("Ultron, mets ma playlist chill vibes");
    assert_eq!((r["reply"].as_str(), r["lang"].as_str()), (Some("Je lance votre playlist Chill Vibes, monsieur."), Some("fr")));
}

#[test]
fn play_artist_track_album() {
    let t = setup(true);
    assert_eq!(t.reply("play Daft Punk"), "Playing Daft Punk, sir.");
    assert_eq!(t.api.last().1["context_uri"], "spotify:artist:daft");
    assert_eq!(t.reply("joue Get Lucky de Daft Punk"), "Je lance Get Lucky de Daft Punk, monsieur.");
    let calls = t.api.0.lock().unwrap().calls.clone();
    let searches: Vec<&Value> = calls.iter().filter(|c| c.0 == "search").map(|c| &c.1).collect();
    assert_eq!(searches.last().unwrap()["q"], "track:Get Lucky artist:Daft Punk");
    assert!(searches.iter().all(|s| s["limit"].as_u64().unwrap() <= 5)); // small pages for Development Mode apps
    assert_eq!(t.api.last().1["uris"], json!(["spotify:track:lucky"]));
    assert!(t.reply("play the album Discovery").contains("album Discovery by Daft Punk"));
}

#[test]
fn play_genre_finds_public_playlist() {
    let t = setup(true);
    assert_eq!(t.reply("play some jazz"), "Playing the playlist Jazz Classics, sir.");
}

#[test]
fn play_liked_songs() {
    let t = setup(true);
    assert_eq!(t.reply("mets mes titres likés"), "Je lance vos titres likés, monsieur.");
    assert_eq!(t.api.last().1["uris"], json!(["spotify:track:omt"]));
}

#[test]
fn open_spotify_and_play() {
    let t = setup(true);
    let r = t.say("Ultron, ouvre Spotify et mets ma playlist focus");
    assert_eq!(*t.opened.lock().unwrap(), vec!["spotify:"]);
    assert_eq!(r["reply"], "Je lance votre playlist Focus, monsieur.");
    assert_eq!(r["action"], "launched Spotify · ♫ Focus");
}

#[test]
fn media_commands_use_spotify() {
    let t = setup(true);
    assert_eq!(t.say("pause")["silent"], true);
    assert_eq!(t.reply("chanson suivante"), "Titre suivant, monsieur.");
    t.say("previous song");
    t.say("shuffle on");
    let names = t.api.names();
    assert_eq!(names[names.len() - 4..], ["pause", "next", "prev", "shuffle"]);
    assert_eq!(t.api.last().1["state"], "true");
    assert!(t.keys.lock().unwrap().is_empty());
}

#[test]
fn now_playing_and_like() {
    let t = setup(true);
    assert_eq!(t.reply("c'est quoi cette chanson ?"), "C'est Get Lucky, de Daft Punk, monsieur.");
    assert!(t.reply("like this song").contains("Get Lucky"));
    assert_eq!(t.api.last(), ("save".into(), json!({"ids": "lucky"})));
    t.api.0.lock().unwrap().playing = None;
    assert!(t.reply("what's playing").contains("Nothing is playing"));
}

#[test]
fn no_device_launches_spotify_then_plays() {
    let t = setup(true);
    let devices = std::mem::take(&mut t.api.0.lock().unwrap().devices);
    let (api, rec) = (t.api.clone(), t.opened.clone());
    t.u.set_opener(Box::new(move |target| {
        rec.lock().unwrap().push(target.to_string());
        api.0.lock().unwrap().devices = devices.clone(); // the app appears a moment later
    }));
    assert_eq!(t.reply("play Daft Punk"), "Playing Daft Punk, sir.");
    assert_eq!(*t.opened.lock().unwrap(), vec!["spotify:"]);
}

#[test]
fn no_device_at_all() {
    let t = setup(true);
    t.api.0.lock().unwrap().devices.clear();
    assert!(t.reply("play Daft Punk").contains("isn't open on any device"));
}

#[test]
fn inactive_device_is_transferred() {
    let t = setup(true);
    t.api.fail("play", 404, "Device not found", "NO_ACTIVE_DEVICE");
    assert_eq!(t.reply("play Daft Punk"), "Playing Daft Punk, sir.");
    let names = t.api.names();
    assert_eq!(names[names.len() - 3..], ["play", "transfer", "play"]);
}

#[test]
fn spotify_errors_are_explained() {
    for (status, msg, reason, words) in [(403, "Player command failed: Premium required", "PREMIUM_REQUIRED", "Premium"),
                                         (401, "The access token expired", "", "reconnect"),
                                         (403, "Forbidden", "", "refused")] {
        let t = setup(true);
        t.api.fail("play", status, msg, reason);
        let r = t.reply("play Daft Punk");
        assert!(r.contains(words), "{r}");
    }
    let t = setup(true);
    t.api.0.lock().unwrap().offline = true;
    assert!(t.reply("play Daft Punk").contains("can't reach Spotify"));
    // offline: the media keys still work
    t.say("next song");
    assert_eq!(*t.keys.lock().unwrap(), vec![0xB0]);
}

#[test]
fn pause_when_already_paused_is_fine() {
    let t = setup(true);
    t.api.fail("pause", 403, "Player command failed: Restriction violated", "");
    assert_eq!(t.reply("pause"), "Paused, sir.");
}

#[test]
fn not_found() {
    let t = setup(true);
    { let mut a = t.api.0.lock().unwrap(); a.catalog.clear(); a.playlists.clear(); }
    assert_eq!(t.reply("play the song Zzzqx"), "I couldn't find Zzzqx on Spotify, sir.");
}

// --- not connected: media keys and Spotify's own search -----------------------------------------

#[test]
fn not_connected_uses_media_keys_and_search() {
    let t = setup(false);
    assert!(!t.u.spotify().connected());
    t.say("pause");
    t.say("next");
    t.say("chanson précédente");
    assert_eq!(*t.keys.lock().unwrap(), vec![0xB3, 0xB0, 0xB1]);
    let r = t.reply("play Get Lucky by Daft Punk");
    assert_eq!(*t.opened.lock().unwrap(), vec!["spotify:search:Get+Lucky+Daft+Punk"]);
    assert!(r.contains("isn't connected") && r.contains("dashboard"), "{r}");
    t.say("play my liked songs");
    assert_eq!(t.opened.lock().unwrap().last().unwrap(), "spotify:collection:tracks");
    assert!(t.reply("like this song").to_lowercase().contains("connect"));
    assert!(t.api.names().is_empty());
}

// --- the dashboard -----------------------------------------------------------------------------

#[test]
fn state_has_music_and_volume() {
    let t = setup(true);
    let st = t.u.call("get_state", &[json!(0)]).unwrap();
    assert_eq!(st["volume"], json!({"level": 40, "muted": false}));
    assert_eq!(st["music"]["connected"], true);
    let end = Instant::now() + Duration::from_secs(3); // the now-playing refresh runs in the background
    let mut m = json!({});
    while Instant::now() < end {
        m = t.u.call("get_state", &[json!(0)]).unwrap()["music"].clone();
        if m.get("track").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!((m["track"].as_str(), m["artist"].as_str(), m["art"].as_str()), (Some("Get Lucky"), Some("Daft Punk"), Some("mid")));
}

#[test]
fn media_buttons() {
    let t = setup(true);
    let call = |m: &str, a: Value| t.u.call(m, a.as_array().unwrap()).unwrap();
    t.u.spotify().now_playing().unwrap(); // it is playing -> the button pauses
    call("media_button", json!(["toggle"]));
    assert_eq!(t.api.last().0, "pause");
    t.u.spotify().now_playing().unwrap();
    call("media_button", json!(["toggle"]));
    assert_eq!(t.api.last().0, "play");
    assert_eq!(call("media_button", json!(["rm -rf"])), json!({"ok": false}));
    assert_eq!(call("volume_set", json!([55]))["level"], 55);
    assert_eq!(call("spotify_status", json!([]))["connected"], true);
    assert_eq!(call("spotify_disconnect", json!([])), json!({"ok": true}));
    assert_eq!(call("spotify_status", json!([]))["connected"], false);
    assert!(!t.dir.path().join("secrets/spotify_token.json").exists());
    assert!(t.dir.path().join("secrets/spotify.json").exists()); // the Client ID stays
}

#[test]
fn expired_token_is_refreshed_like_spotipy() {
    let t = setup(true);
    write_token(t.dir.path(), now() + 10.0); // under a minute left
    assert_eq!(t.reply("play Daft Punk"), "Playing Daft Punk, sir.");
    let tokens = t.api.0.lock().unwrap().tokens.clone();
    assert_eq!(tokens.len(), 1);
    assert_eq!((tokens[0]["grant_type"].as_str(), tokens[0]["refresh_token"].as_str(), tokens[0]["client_id"].as_str()),
               ("refresh_token", "r1", CID));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(t.dir.path().join("secrets/spotify_token.json")).unwrap()).unwrap();
    assert_eq!((saved["access_token"].as_str(), saved["refresh_token"].as_str()), (Some("fresh1"), Some("r1")));
    assert!(saved["expires_at"].as_i64().unwrap() > now() as i64 + 3000);
}

// --- connecting Spotify (PKCE, local callback) --------------------------------------------------

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn browser(url: &str) -> String {
    let rest = url.strip_prefix("http://127.0.0.1:").unwrap();
    let (port, path) = rest.split_once('/').unwrap();
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
    write!(c, "GET /{path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out
}

fn for_connect() -> (tempfile::TempDir, Arc<Spotify>, FakeSpotify, u16, Arc<Mutex<Vec<String>>>) {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let api = FakeSpotify::default();
    let sp = Spotify::new(&dir.path().join("secrets"), &json!({"redirect_uri": format!("http://127.0.0.1:{port}/callback")}), Arc::new(api.clone()));
    let opened = Arc::new(Mutex::new(vec![]));
    let rec = opened.clone();
    sp.set_hooks(Box::new(move |u| rec.lock().unwrap().push(u.to_string())), Box::new(|| {}));
    (dir, sp, api, port, opened)
}

fn wait_stage(sp: &Spotify, not: &str) -> Value {
    for _ in 0..100 {
        let st = sp.connect_status();
        if st["stage"] != not {
            return st;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    sp.connect_status()
}

fn query(url: &str) -> HashMap<String, String> {
    url::Url::parse(url).unwrap().query_pairs().into_owned().collect()
}

#[test]
fn connect_rejects_bad_client_id() {
    let (_d, sp, ..) = for_connect();
    assert_eq!(sp.begin_connect("not-an-id"), json!({"ok": false, "error": "bad_client_id"}));
    assert!(!sp.connected());
}

#[test]
fn connect_flow() {
    let (dir, sp, api, port, opened) = for_connect();
    let res = sp.begin_connect(CID);
    let url = res["url"].as_str().unwrap().to_string();
    assert_eq!(res["ok"], true);
    assert_eq!(*opened.lock().unwrap(), vec![url.clone()]);
    assert_eq!(sp.connect_status()["stage"], "waiting");
    let q = query(&url);
    assert!(url.starts_with("https://accounts.spotify.com/authorize?"));
    assert_eq!((q["client_id"].as_str(), q["response_type"].as_str(), q["code_challenge_method"].as_str()), (CID, "code", "S256"));
    assert_eq!(q["redirect_uri"], format!("http://127.0.0.1:{port}/callback"));
    assert!(q["scope"].contains("user-modify-playback-state"));
    let page = browser(&format!("http://127.0.0.1:{port}/callback?code=abc&state={}", q["state"]));
    assert!(page.contains("SPOTIFY CONNECTED"));
    let st = wait_stage(&sp, "waiting");
    assert_eq!((st["stage"].as_str(), st["connected"].as_bool()), (Some("done"), Some(true)));
    let tok = api.0.lock().unwrap().tokens[0].clone();
    assert_eq!((tok["code"].as_str(), tok["grant_type"].as_str()), ("abc", "authorization_code"));
    // the verifier sent matches the challenge in the link
    assert_eq!(ultron_core::oauth::challenge(&tok["code_verifier"]), q["code_challenge"]);
    // the Client ID is remembered locally (the same file and format as Python), never in the repo
    let saved = std::fs::read_to_string(dir.path().join("secrets/spotify.json")).unwrap();
    assert!(saved.contains(&format!("\"client_id\": \"{CID}\"")), "{saved}");
    let again = Spotify::new(&dir.path().join("secrets"), &json!({}), Arc::new(api.clone()));
    assert!(!again.client_id.read().is_empty() && again.connected());
    again.disconnect();
    assert!(!again.connected());
}

#[test]
fn connect_flow_wrong_state_is_refused() {
    let (_d, sp, api, port, _) = for_connect();
    sp.begin_connect(CID);
    browser(&format!("http://127.0.0.1:{port}/callback?code=abc&state=forged"));
    let st = wait_stage(&sp, "waiting");
    assert_eq!(st["stage"], "error");
    assert!(api.0.lock().unwrap().tokens.is_empty());
    assert!(!sp.connected());
}

#[test]
fn connect_cancel_and_busy_port() {
    let (_d, sp, _, port, _) = for_connect();
    sp.begin_connect(CID);
    let (_d2, other, ..) = for_connect();
    let busy = Spotify::new(_d2.path(), &json!({"redirect_uri": format!("http://127.0.0.1:{port}/callback")}), Arc::new(FakeSpotify::default()));
    assert_eq!(busy.begin_connect(CID), json!({"ok": false, "error": "port_busy"}));
    drop(other);
    sp.cancel_connect();
    assert_eq!(wait_stage(&sp, "waiting")["stage"], "idle");
}

#[test]
fn spotify_error_codes_without_client() {
    let dir = tempfile::tempdir().unwrap();
    let sp = Spotify::new(&dir.path().join("secrets"), &json!({}), Arc::new(FakeSpotify::default()));
    assert_eq!(sp.play("Daft Punk", None, None, false).unwrap_err().code, "not_connected");
}
