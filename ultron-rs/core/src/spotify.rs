//! Spotify control (step 6) through the Spotify Web API, for your Premium account. Port of app/spotify.py.
//!
//! One-time connection: create a free app on developer.spotify.com (it gives a Client ID), paste the
//! Client ID in the dashboard and approve in your browser. Ultron uses the PKCE flow, so no client
//! secret is needed. The login token stays on this PC in secrets\ (the same files as the Python
//! version: spotify.json and spotify_token.json, so a connection made there keeps working here).
//!
//! If Spotify is not connected (or the internet is down), Ultron still controls music with the
//! keyboard media keys and can open a search in the Spotify app.
use crate::net::{Http, Offline, Req};
use crate::oauth::{self, CallbackServer};
use crate::router::norm;
use crate::storage::now;
use parking_lot::{Mutex, RwLock};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

pub const SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing \
playlist-read-private playlist-read-collaborative user-library-read user-library-modify";
pub const DEFAULT_REDIRECT: &str = "http://127.0.0.1:8765/callback";
/// Development Mode apps get small search pages: ask for few results.
const SEARCH_LIMIT: u32 = 5;
/// Seconds to approve in the browser.
const CONNECT_TIMEOUT: u64 = 240;
const LIKED: [&str; 17] = ["liked", "liked songs", "my liked songs", "favorites", "favourites", "my favorites", "my favourites",
    "titres likés", "titres likes", "mes titres likés", "mes titres likes", "mes favoris", "favoris",
    "coups de coeur", "mes coups de coeur", "coups de cœur", "mes coups de cœur"];
const API: &str = "https://api.spotify.com/v1/";
const ACCOUNTS: &str = "https://accounts.spotify.com/";

static CLIENT_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-fA-F]{32}$").unwrap());

/// code: not_connected | no_device | premium | auth | offline | refused | not_found
#[derive(Debug, Clone, PartialEq)]
pub struct SpotifyError {
    pub code: String,
    pub detail: String,
}

impl SpotifyError {
    pub fn new(code: &str) -> Self {
        Self { code: code.into(), detail: String::new() }
    }
    fn with(code: &str, detail: impl Into<String>) -> Self {
        Self { code: code.into(), detail: detail.into() }
    }
}

type R<T> = Result<T, SpotifyError>;

pub struct Spotify {
    dir: PathBuf,
    cfg_file: PathBuf,
    token_file: PathBuf,
    redirect: String,
    device_name: String,
    enabled: bool,
    http: Arc<dyn Http>,
    open_url: RwLock<Box<dyn Fn(&str) + Send + Sync>>,
    launch_app: RwLock<Box<dyn Fn() + Send + Sync>>,
    pub client_id: RwLock<String>,
    lock: Mutex<()>,
    connect: Mutex<Value>,
    cancel: Mutex<Arc<AtomicBool>>,
    now: Mutex<(Value, f64)>,
    refreshing: AtomicBool,
    /// seconds to wait for the Spotify app to appear after launching it
    pub device_wait: Mutex<f64>,
    /// this PC's name, to pick its Spotify among your devices
    pub hostname: String,
}

impl Spotify {
    /// secrets_dir: <Ultron>\secrets. cfg: settings.yaml "spotify:".
    pub fn new(secrets_dir: &Path, cfg: &Value, http: Arc<dyn Http>) -> Arc<Self> {
        let s = |k: &str| cfg[k].as_str().unwrap_or("").trim().to_string();
        let cfg_file = secrets_dir.join("spotify.json");
        let saved: Value = std::fs::read_to_string(&cfg_file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
        let client_id = if s("client_id").is_empty() { saved["client_id"].as_str().unwrap_or("").trim().to_string() } else { s("client_id") };
        Arc::new(Self {
            dir: secrets_dir.to_path_buf(),
            cfg_file,
            token_file: secrets_dir.join("spotify_token.json"),
            redirect: if s("redirect_uri").is_empty() { DEFAULT_REDIRECT.into() } else { s("redirect_uri") },
            device_name: s("device"),
            enabled: cfg["enabled"].as_bool().unwrap_or(true),
            http,
            open_url: RwLock::new(Box::new(|_| {})),
            launch_app: RwLock::new(Box::new(|| {})),
            client_id: RwLock::new(client_id),
            lock: Mutex::new(()),
            connect: Mutex::new(json!({"stage": "idle"})),
            cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            now: Mutex::new((json!({}), 0.0)),
            refreshing: AtomicBool::new(false),
            device_wait: Mutex::new(12.0),
            hostname: std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default(),
        })
    }

    /// How to open the approval page (the browser) and the Spotify app ("spotify:").
    pub fn set_hooks(&self, open_url: Box<dyn Fn(&str) + Send + Sync>, launch_app: Box<dyn Fn() + Send + Sync>) {
        *self.open_url.write() = open_url;
        *self.launch_app.write() = launch_app;
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect
    }

    // ------------------------------------------------------------------ setup
    pub fn connected(&self) -> bool {
        self.enabled && !self.client_id.read().is_empty() && self.token_file.exists()
    }

    pub fn status(&self) -> Value {
        json!({"enabled": self.enabled, "connected": self.connected(), "client_id": !self.client_id.read().is_empty(),
               "redirect_uri": self.redirect, "connect": self.connect.lock().clone()})
    }

    /// Save the Client ID, open Spotify's approval page and wait for it in the background.
    pub fn begin_connect(self: &Arc<Self>, client_id: &str) -> Value {
        let cid = if client_id.trim().is_empty() { self.client_id.read().clone() } else { client_id.trim().to_string() };
        if !CLIENT_ID_RE.is_match(&cid) {
            return json!({"ok": false, "error": "bad_client_id"});
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(&self.cfg_file, json!({"client_id": cid}).to_string().replace("\":\"", "\": \""));
        *self.client_id.write() = cid.clone();
        let state = oauth::token_urlsafe(16);
        let (verifier, challenge) = oauth::pkce_pair();
        let url = format!("{ACCOUNTS}authorize?{}", url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", &cid).append_pair("response_type", "code").append_pair("redirect_uri", &self.redirect)
            .append_pair("code_challenge_method", "S256").append_pair("code_challenge", &challenge)
            .append_pair("scope", SCOPES).append_pair("state", &state).finish());
        let u = url::Url::parse(&self.redirect).ok();
        let host = u.as_ref().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| "127.0.0.1".into());
        let port = u.as_ref().and_then(|u| u.port_or_known_default()).unwrap_or(80);
        let path = u.as_ref().map(|u| u.path().to_string()).unwrap_or_else(|| "/".into());
        let server = match CallbackServer::bind("spotify", &host, port, &path, false) {
            Ok(s) => s,
            Err(_) => return json!({"ok": false, "error": "port_busy"}),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        *self.cancel.lock() = cancel.clone();
        *self.connect.lock() = json!({"stage": "waiting", "url": url});
        let me = self.clone();
        std::thread::Builder::new().name("spotify-connect".into()).spawn(move || {
            let res = server.wait(Duration::from_secs(CONNECT_TIMEOUT), &cancel);
            drop(server);
            let stage = if cancel.load(Ordering::SeqCst) {
                json!({"stage": "idle"})
            } else {
                match res {
                    None => json!({"stage": "error", "error": "timeout"}),
                    Some(q) if q.contains_key("error") || q.get("state") != Some(&state) || !q.contains_key("code") =>
                        json!({"stage": "error", "error": q.get("error").cloned().unwrap_or_else(|| "denied".into())}),
                    Some(q) => match me.exchange(&cid, &q["code"], &verifier) {
                        Ok(()) => json!({"stage": "done"}),
                        Err(e) => json!({"stage": "error", "error": "token", "detail": e.chars().take(200).collect::<String>()}),
                    },
                }
            };
            *me.connect.lock() = stage;
        }).ok();
        (self.open_url.read())(&url);
        json!({"ok": true, "url": url})
    }

    /// The code from the browser -> the token, saved in secrets\spotify_token.json.
    fn exchange(&self, client_id: &str, code: &str, verifier: &str) -> Result<(), String> {
        let req = Req::new("POST", format!("{ACCOUNTS}api/token")).form(&[("client_id", client_id), ("grant_type", "authorization_code"),
            ("code", code), ("redirect_uri", &self.redirect), ("code_verifier", verifier)]);
        let (status, body) = self.http.request(&req).map_err(|e| e.to_string())?;
        if status != 200 || body["access_token"].as_str().is_none() {
            return Err(format!("{status}: {body}"));
        }
        self.save_token(body, None).map_err(|e| e.to_string())
    }

    fn save_token(&self, mut tok: Value, old_refresh: Option<&str>) -> std::io::Result<()> {
        let expires_in = tok["expires_in"].as_i64().unwrap_or(3600);
        tok["expires_at"] = json!(now() as i64 + expires_in);
        if tok.get("refresh_token").is_none_or(Value::is_null) {
            if let Some(r) = old_refresh {
                tok["refresh_token"] = json!(r);
            }
        }
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(&self.token_file, tok.to_string())
    }

    pub fn connect_status(&self) -> Value {
        let mut st = self.connect.lock().clone();
        st["connected"] = json!(self.connected());
        st
    }

    pub fn cancel_connect(&self) {
        self.cancel.lock().store(true, Ordering::SeqCst);
    }

    pub fn disconnect(&self) {
        *self.now.lock() = (json!({}), 0.0);
        let _ = std::fs::remove_file(&self.token_file);
        *self.connect.lock() = json!({"stage": "idle"});
    }

    // ------------------------------------------------------------------ calls
    /// A valid access token (refreshed when it has less than a minute left, as spotipy does).
    fn access_token(&self) -> R<String> {
        if self.client_id.read().is_empty() {
            return Err(SpotifyError::new("not_connected"));
        }
        let text = std::fs::read_to_string(&self.token_file).map_err(|_| SpotifyError::new("not_connected"))?;
        let tok: Value = serde_json::from_str(&text).map_err(|_| SpotifyError::new("not_connected"))?;
        let access = tok["access_token"].as_str().unwrap_or("").to_string();
        let expires_at = tok["expires_at"].as_f64().unwrap_or(f64::MAX);
        if expires_at - now() >= 60.0 {
            return Ok(access);
        }
        let refresh = tok["refresh_token"].as_str().ok_or_else(|| SpotifyError::with("auth", "no refresh token"))?;
        let cid = self.client_id.read().clone();
        let req = Req::new("POST", format!("{ACCOUNTS}api/token"))
            .form(&[("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", &cid)]);
        let (status, body) = self.http.request(&req).map_err(|e| SpotifyError::with("offline", e.0))?;
        let Some(fresh) = body["access_token"].as_str().map(str::to_string) else {
            return Err(SpotifyError::with("auth", format!("refresh token refused ({status}): {body}")));
        };
        let _ = self.save_token(body, Some(refresh));
        Ok(fresh)
    }

    /// One Web API call; its failures become SpotifyError codes (like _call in Python).
    fn api(&self, method: &str, path: &str, params: &[(&str, String)], body: Option<Value>) -> R<Value> {
        let token = self.access_token()?;
        let url = format!("{API}{path}");
        let mut req = Req::new(method, url.clone()).header("Authorization", format!("Bearer {token}")).timeout(6.0);
        for (k, v) in params {
            req = req.param(k, v);
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        let (status, out) = match self.http.request(&req) {
            Ok(r) => r,
            Err(Offline(e)) => return Err(SpotifyError::with("offline", e)),
        };
        if (200..300).contains(&status) {
            return Ok(out);
        }
        let reason = out["error"]["reason"].as_str().unwrap_or("").to_string();
        let message = out["error"]["message"].as_str().or_else(|| out["error"].as_str()).unwrap_or("error").to_string();
        let query = req.params.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
        let msg = format!("http status: {status}, code:-1 - {url}{}{query}:\n {message}, reason: {reason}", if query.is_empty() { "" } else { "?" });
        Err(SpotifyError::with(error_code(status, &reason, &msg), msg))
    }

    fn get(&self, path: &str, params: &[(&str, String)]) -> R<Value> {
        self.api("GET", path, params, None)
    }

    // ------------------------------------------------------------------ devices
    fn pick_device(&self, devices: &[Value]) -> Option<Value> {
        if devices.is_empty() {
            return None;
        }
        let usable: Vec<&Value> = {
            let u: Vec<&Value> = devices.iter().filter(|d| !d["is_restricted"].as_bool().unwrap_or(false)).collect();
            if u.is_empty() { devices.iter().collect() } else { u }
        };
        let name = |d: &Value| norm(d["name"].as_str().unwrap_or(""));
        if !self.device_name.is_empty() {
            if let Some(d) = usable.iter().find(|d| name(d) == norm(&self.device_name)) {
                return Some((*d).clone());
            }
        }
        if let Some(d) = usable.iter().find(|d| d["is_active"].as_bool().unwrap_or(false)) {
            return Some((*d).clone());
        }
        let host = norm(&self.hostname);
        if let Some(d) = usable.iter().find(|d| name(d) == host) {
            return Some((*d).clone());
        }
        if let Some(d) = usable.iter().find(|d| d["type"].as_str().unwrap_or("").to_lowercase() == "computer") {
            return Some((*d).clone());
        }
        Some(usable[0].clone())
    }

    fn devices(&self) -> R<Vec<Value>> {
        Ok(self.get("me/player/devices", &[])?["devices"].as_array().cloned().unwrap_or_default())
    }

    fn device(&self, wake: bool) -> R<Option<Value>> {
        let dev = self.pick_device(&self.devices()?);
        if dev.is_some() || !wake {
            return Ok(dev);
        }
        // nothing is running Spotify: open the app on this PC and wait for it to appear
        (self.launch_app.read())();
        let wait = *self.device_wait.lock();
        let end = now() + wait;
        while now() < end {
            std::thread::sleep(Duration::from_secs_f64((wait / 4.0).min(1.0)));
            if let Some(d) = self.pick_device(&self.devices()?) {
                return Ok(Some(d));
            }
        }
        Ok(None)
    }

    /// start_playback on the active device; if there is none, wake one up first.
    fn start(&self, body: Value) -> R<Value> {
        let dev = self.device(true)?.ok_or_else(|| SpotifyError::new("no_device"))?;
        let id = dev["id"].as_str().unwrap_or("").to_string();
        let params = |id: &str| if id.is_empty() { vec![] } else { vec![("device_id", id.to_string())] };
        let first = if dev["is_active"].as_bool().unwrap_or(false) { String::new() } else { id.clone() };
        if let Err(e) = self.api("PUT", "me/player/play", &params(&first), Some(body.clone())) {
            if e.code != "no_device" || id.is_empty() {
                return Err(e);
            }
            self.api("PUT", "me/player", &[], Some(json!({"device_ids": [id], "play": false})))?;
            std::thread::sleep(Duration::from_millis(600));
            self.api("PUT", "me/player/play", &params(&id), Some(body))?;
        }
        self.now.lock().1 = 0.0;
        Ok(dev)
    }

    // ------------------------------------------------------------------ search
    fn items(res: &Value, kind: &str) -> Vec<Value> {
        res[format!("{kind}s")]["items"].as_array().map(|a| a.iter().filter(|i| !i.is_null()).cloned().collect()).unwrap_or_default()
    }

    fn search(&self, q: &str, kind: &str) -> R<Value> {
        self.get("search", &[("q", q.into()), ("limit", SEARCH_LIMIT.to_string()), ("offset", "0".into()), ("type", kind.into())])
    }

    fn my_playlist(&self, name: &str, min_score: f64) -> R<Option<Value>> {
        let (mut best, mut best_score) = (None, 0.0);
        let mut offset = 0;
        for _ in 0..4 {
            // up to 200 playlists
            let page = self.get("me/playlists", &[("limit", "50".into()), ("offset", offset.to_string())])?;
            for p in page["items"].as_array().into_iter().flatten().filter(|p| !p.is_null()) {
                let score = similar(name, p["name"].as_str().unwrap_or(""));
                if score > best_score {
                    best = Some(p.clone());
                    best_score = score;
                }
            }
            if best_score == 1.0 || page["next"].is_null() {
                break;
            }
            offset += 50;
        }
        Ok(if best_score >= min_score { best } else { None })
    }

    /// -> {"uri", "name", "by", "kind"} or None.
    pub fn find(&self, query: &str, kind: Option<&str>, by: Option<&str>, mine: bool) -> R<Option<Value>> {
        let q = query.trim();
        let by = by.filter(|b| !b.is_empty());
        let pick = |v: &Value, by: &str, kind: &str| json!({"uri": v["uri"], "name": v["name"], "by": by, "kind": kind});
        if kind.is_none() || kind == Some("playlist") {
            // "play Focus": only one of your playlists with exactly that name; "my Focus playlist": closest
            let min = if mine || kind == Some("playlist") { 0.75 } else { 0.99 };
            if let Some(p) = self.my_playlist(q, min)? {
                return Ok(Some(json!({"uri": p["uri"], "name": p["name"], "by": "", "kind": "playlist", "mine": true})));
            }
            if kind == Some("playlist") {
                let found = Self::items(&self.search(q, "playlist")?, "playlist");
                return Ok(found.first().map(|p| pick(p, p["owner"]["display_name"].as_str().unwrap_or(""), "playlist")));
            }
        }
        if kind == Some("album") {
            let sq = by.map(|b| format!("album:{q} artist:{b}")).unwrap_or_else(|| q.into());
            let found = Self::items(&self.search(&sq, "album")?, "album");
            return Ok(found.first().map(|a| pick(a, &artists(a), "album")));
        }
        if kind == Some("artist") {
            let found = Self::items(&self.search(q, "artist")?, "artist");
            return Ok(found.first().map(|a| pick(a, "", "artist")));
        }
        if kind == Some("track") || by.is_some() {
            let sq = by.map(|b| format!("track:{q} artist:{b}")).unwrap_or_else(|| q.into());
            let mut found = Self::items(&self.search(&sq, "track")?, "track");
            if let (true, Some(b)) = (found.is_empty(), by) {
                found = Self::items(&self.search(&format!("{q} {b}"), "track")?, "track");
            }
            return Ok(found.first().map(|t| pick(t, &artists(t), "track")));
        }
        // no kind given ("play Daft Punk"): an artist if the name matches, else the best song
        let res = self.search(q, "artist,track")?;
        let (ars, trs) = (Self::items(&res, "artist"), Self::items(&res, "track"));
        if let Some(a) = ars.first().filter(|a| similar(q, a["name"].as_str().unwrap_or("")) >= 0.85) {
            return Ok(Some(pick(a, "", "artist")));
        }
        if let Some(t) = trs.first() {
            return Ok(Some(pick(t, &artists(t), "track")));
        }
        Ok(ars.first().map(|a| pick(a, "", "artist")))
    }

    // ------------------------------------------------------------------ commands
    /// Play something. Returns {"ok", "name", "by", "kind", "device"}.
    pub fn play(&self, query: &str, kind: Option<&str>, by: Option<&str>, mine: bool) -> R<Value> {
        let _g = self.lock.lock();
        if query.trim().is_empty() {
            let dev = self.start(json!({}))?;
            return Ok(json!({"ok": true, "kind": "resume", "device": dev["name"].as_str().unwrap_or("")}));
        }
        if LIKED.iter().any(|l| norm(l) == norm(query)) {
            let saved = self.get("me/tracks", &[("limit", "50".into()), ("offset", "0".into())])?;
            let uris: Vec<Value> = saved["items"].as_array().into_iter().flatten()
                .filter_map(|i| i["track"]["uri"].as_str().map(|u| json!(u))).collect();
            if uris.is_empty() {
                return Err(SpotifyError::new("not_found"));
            }
            let dev = self.start(json!({"uris": uris}))?;
            return Ok(json!({"ok": true, "name": "Liked Songs", "by": "", "kind": "liked", "device": dev["name"].as_str().unwrap_or("")}));
        }
        let item = self.find(query, kind, by, mine)?.ok_or_else(|| SpotifyError::new("not_found"))?;
        let body = if item["kind"] == "track" { json!({"uris": [item["uri"]]}) } else { json!({"context_uri": item["uri"]}) };
        let dev = self.start(body)?;
        let mut out = json!({"ok": true});
        for (k, v) in item.as_object().unwrap() {
            out[k] = v.clone();
        }
        out["device"] = json!(dev["name"].as_str().unwrap_or(""));
        Ok(out)
    }

    /// pause | resume | next | prev | volume (0-100) | shuffle (bool) | like
    pub fn control(&self, cmd: &str, value: Option<Value>) -> R<Value> {
        let _g = self.lock.lock();
        match cmd {
            "resume" => {
                let dev = self.start(json!({}))?;
                return Ok(json!({"ok": true, "device": dev["name"].as_str().unwrap_or("")}));
            }
            "pause" => { self.api("PUT", "me/player/pause", &[], None)?; }
            "next" => { self.api("POST", "me/player/next", &[], None)?; }
            "prev" => { self.api("POST", "me/player/previous", &[], None)?; }
            "volume" => {
                let v = value.and_then(|v| v.as_f64()).unwrap_or(0.0).clamp(0.0, 100.0) as i64;
                self.api("PUT", "me/player/volume", &[("volume_percent", v.to_string())], None)?;
            }
            "shuffle" => {
                let on = value.and_then(|v| v.as_bool()).unwrap_or(false);
                self.api("PUT", "me/player/shuffle", &[("state", on.to_string())], None)?;
            }
            "like" => {
                let now = self.playback()?;
                let Some(id) = now["id"].as_str().filter(|i| !i.is_empty()) else { return Err(SpotifyError::new("not_found")) };
                self.api("PUT", "me/tracks", &[("ids", id.to_string())], None)?;
                let mut out = json!({"ok": true});
                for (k, v) in now.as_object().unwrap() {
                    out[k] = v.clone();
                }
                return Ok(out);
            }
            _ => return Err(SpotifyError::with("refused", format!("unknown command {cmd}"))),
        }
        self.now.lock().1 = 0.0;
        Ok(json!({"ok": true}))
    }

    fn playback(&self) -> R<Value> {
        let pb = self.get("me/player", &[])?;
        let item = &pb["item"];
        if !item.is_object() || item.as_object().is_some_and(Map::is_empty) {
            return Ok(json!({"playing": false}));
        }
        let images = item["album"]["images"].as_array().cloned().unwrap_or_default();
        let art = match images.len() {
            0 => "",
            1 => images[0]["url"].as_str().unwrap_or(""),
            n => images[n - 2]["url"].as_str().unwrap_or(""),
        };
        let dev = &pb["device"];
        Ok(json!({
            "playing": pb["is_playing"].as_bool().unwrap_or(false), "id": item["id"], "uri": item["uri"],
            "track": item["name"].as_str().unwrap_or(""), "artist": artists(item),
            "album": item["album"]["name"].as_str().unwrap_or(""), "art": art,
            "progress": pb["progress_ms"].as_i64().unwrap_or(0), "duration": item["duration_ms"].as_i64().unwrap_or(0),
            "device": dev["name"].as_str().unwrap_or(""), "volume": dev["volume_percent"],
            "shuffle": pb["shuffle_state"].as_bool().unwrap_or(false),
        }))
    }

    /// What's playing (live call).
    pub fn now_playing(&self) -> R<Value> {
        let now_v = self.playback()?;
        *self.now.lock() = (now_v.clone(), now());
        Ok(now_v)
    }

    /// For the dashboard: the last known state; refreshed in the background when older than max_age.
    pub fn cached_now(self: &Arc<Self>, max_age: f64) -> Value {
        let at = self.now.lock().1;
        if self.connected() && now() - at > max_age && !self.refreshing.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            let spawned = std::thread::Builder::new().name("spotify-now".into()).spawn(move || {
                if me.now_playing().is_err() {
                    me.now.lock().1 = now();
                }
                me.refreshing.store(false, Ordering::SeqCst);
            });
            if spawned.is_err() {
                self.refreshing.store(false, Ordering::SeqCst);
            }
        }
        let (mut out, at) = self.now.lock().clone();
        if out["playing"].as_bool().unwrap_or(false) && at > 0.0 {
            let dur = out["duration"].as_i64().unwrap_or(0);
            let prog = out["progress"].as_i64().unwrap_or(0) + ((now() - at) * 1000.0) as i64;
            out["progress"] = json!(dur.min(prog));
        }
        out
    }
}

/// Python's _call: an HTTP error -> the code the router explains.
fn error_code(status: u16, reason: &str, msg: &str) -> &'static str {
    let low = msg.to_lowercase();
    if status == 404 && (reason.contains("NO_ACTIVE_DEVICE") || low.contains("device")) {
        return "no_device";
    }
    if status == 403 && format!("{reason}{msg}").to_uppercase().contains("PREMIUM") {
        return "premium";
    }
    if status == 401 || msg.contains("invalid_grant") || low.contains("refresh token") {
        return "auth";
    }
    "refused"
}

fn artists(item: &Value) -> String {
    item["artists"].as_array().into_iter().flatten().filter(|a| !a.is_null())
        .map(|a| a["name"].as_str().unwrap_or("")).collect::<Vec<_>>().join(", ")
}

/// How alike two names are, 0-1 (Python's _similar).
pub fn similar(a: &str, b: &str) -> f64 {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    if b.starts_with(&format!("{a} ")) || a.starts_with(&format!("{b} ")) {
        return 0.9;
    }
    ratio(&a, &b)
}

/// difflib.SequenceMatcher(None, a, b).ratio(), on characters.
pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    // b2j: where each character of b is (autojunk: very common characters left out when b is long)
    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    for (j, c) in b.iter().enumerate() {
        b2j.entry(*c).or_default().push(j);
    }
    if b.len() >= 200 {
        let ntest = b.len() / 100 + 1;
        b2j.retain(|_, v| v.len() <= ntest);
    }
    let longest = |alo: usize, ahi: usize, blo: usize, bhi: usize| -> (usize, usize, usize) {
        let (mut bi, mut bj, mut bk) = (alo, blo, 0usize);
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut new: HashMap<usize, usize> = HashMap::new();
            for &j in b2j.get(&a[i]).map(Vec::as_slice).unwrap_or(&[]) {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = if j > 0 { j2len.get(&(j - 1)).copied().unwrap_or(0) } else { 0 } + 1;
                new.insert(j, k);
                if k > bk {
                    (bi, bj, bk) = (i + 1 - k, j + 1 - k, k);
                }
            }
            j2len = new;
        }
        while bi > alo && bj > blo && a[bi - 1] == b[bj - 1] {
            (bi, bj, bk) = (bi - 1, bj - 1, bk + 1);
        }
        while bi + bk < ahi && bj + bk < bhi && a[bi + bk] == b[bj + bk] {
            bk += 1;
        }
        (bi, bj, bk)
    };
    let mut queue = vec![(0, a.len(), 0, b.len())];
    let mut matches = 0;
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest(alo, ahi, blo, bhi);
        if k > 0 {
            matches += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    2.0 * matches as f64 / total as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_matches_difflib() {
        // values printed by Python's difflib.SequenceMatcher(None, a, b).ratio()
        let cases = [("focus", "focus playlist", 0.5263157894736842), ("chill vibes", "chill vibe", 0.9523809523809523),
                     ("abcd", "bcde", 0.75), ("sport", "sport 2026", 0.6666666666666666), ("jazz", "daft punk", 0.15384615384615385),
                     ("abxcd", "abcd", 0.8888888888888888), ("", "", 1.0)];
        for (a, b, want) in cases {
            assert!((ratio(a, b) - want).abs() < 1e-12, "{a} / {b}: {}", ratio(a, b));
        }
        assert_eq!(similar("Chill Vibes!", "chill vibes"), 1.0);
        assert_eq!(similar("focus", "Focus Deep"), 0.9);
    }

    #[test]
    fn errors_like_spotipy() {
        assert_eq!(error_code(404, "NO_ACTIVE_DEVICE", "x"), "no_device");
        assert_eq!(error_code(403, "PREMIUM_REQUIRED", "x"), "premium");
        assert_eq!(error_code(401, "", "The access token expired"), "auth");
        assert_eq!(error_code(403, "", "Forbidden"), "refused");
    }
}
