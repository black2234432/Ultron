//! Demo mode: the dashboard opened in a normal browser (design previews, tests), with made-up data.
//! Address options: ?mode=bar|lock|setup, ?reason=strikes, ?enrolled=0, ?search=busy, ?phone=0, ?google=0,
//! ?spotify=0, ?brief=1.
use crate::util::{hhmm, now_ms, param, Js};
use serde_json::{json, Value};

/// A red dot, as a picture.
const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAUAAAAFCAYAAACNbyblAAAAHElEQVQI12P4//8/w38GIAXDIBKE0DHxgljNBAAO9TXL0Y4OHwAAAABJRU5ErkJggg==";

pub struct Demo {
    mode: String,
    locked: bool,
    has_pin: bool,
    enrolled: bool,
    /// when the pretend camera of Face ID opened, and whether it learns
    face_at: (f64, bool),
    searches: Vec<Value>,
    phone: bool,
    gcal: bool,
    events: Vec<Value>,
    sp: bool,
    playing: bool,
    vol: f64,
    muted: bool,
    pos: f64,
    t0: f64,
    msgs: Vec<Value>,
    /// the stop button was pressed
    pub stop: bool,
    objs: Vec<Value>,
    timers: Vec<Value>,
    rems: Vec<Value>,
    lseq: i64,
    lt: f64,
    vdone: Vec<bool>,
    vi: usize,
    vt: f64,
    /// when the pretend deep voice started talking (0: silent)
    said: f64,
    vseq: i64,
    sp_at: f64,
    ph_at: f64,
    gc_at: f64,
    ai: (bool, bool, bool),
    prefs: Value,
    /// the designs, the last one is on
    skins: Vec<Value>,
    learn: Value,
    home: Value,
    coach: Value,
    show: Value,
    mcp: Value,
    made: Value,
    rev: i64,
}

fn now() -> f64 {
    now_ms() / 1000.0
}

/// Midnight today (local), in seconds.
fn today() -> f64 {
    crate::util::day_start(&js_sys::Date::new_0()) / 1000.0
}

fn no_skin() -> Value {
    json!({"accent": null, "css": "", "hide": [], "widgets": []})
}

impl Demo {
    pub fn new() -> Self {
        let now = now();
        let mode = param("mode").unwrap_or_default();
        let mut searches = vec![
            json!({"id": 2, "text": "Qui a gagné le match du Raja hier ?", "status": "done", "ts": now - 4000.0, "lang": "fr",
                   "answer": "Le Raja a battu le Wydad 2-1 dimanche soir au stade Mohammed V, monsieur, grâce à un but dans les dernières minutes.",
                   "sources": [{"source": "hespress.com", "url": "https://www.hespress.com", "title": "Raja 2-1 Wydad"},
                               {"source": "le360.ma", "url": "https://le360.ma", "title": "Botola Pro"},
                               {"source": "MAP Express", "url": "https://www.mapexpress.ma", "title": "Derby"}]}),
            json!({"id": 1, "text": "Price of RTX 5060 Morocco", "status": "done", "ts": now - 9000.0, "lang": "en",
                   "answer": "The RTX 5060 sells for about 3,900 to 4,400 dirhams in Moroccan shops, sir.",
                   "sources": [{"source": "ultrapc.ma", "url": "https://www.ultrapc.ma", "title": "RTX 5060"}]}),
        ];
        if param("search").as_deref() == Some("busy") {
            searches.insert(0, json!({"id": 3, "text": "Prix du bitcoin aujourd'hui", "status": "reading", "ts": now - 3.0,
                                      "sources": [{}, {}, {}, {}, {}]}));
        }
        let d0 = today();
        let msg = |id: i64, role: &str, text: &str, source: &str, action: Value, ts: f64| {
            json!({"id": id, "role": role, "text": text, "source": source, "action": action, "ts": ts})
        };
        Demo {
            locked: mode == "lock" || mode == "face" || param("locked").is_some(),
            has_pin: mode != "setup",
            face_at: (0.0, false),
            mode: String::new(),
            enrolled: param("enrolled").as_deref() != Some("0"),
            searches,
            phone: param("phone").as_deref() != Some("0"),
            gcal: param("google").as_deref() != Some("0"),
            events: vec![
                json!({"id": "g1", "title": "Dentist · Agdal", "start": d0 + 86400.0 + 15.0 * 3600.0, "end": d0 + 86400.0 + 16.0 * 3600.0, "all_day": false}),
                json!({"id": "g2", "title": "Football with Karim", "start": d0 + 3.0 * 86400.0 + 18.0 * 3600.0, "end": d0 + 3.0 * 86400.0 + 20.0 * 3600.0, "all_day": false}),
                json!({"id": "g3", "title": "Mom's birthday", "start": d0 + 19.0 * 86400.0, "end": d0 + 20.0 * 86400.0, "all_day": true}),
            ],
            sp: param("spotify").as_deref() != Some("0"),
            playing: true,
            vol: 42.0,
            muted: false,
            pos: 74000.0,
            t0: now_ms(),
            said: 0.0,
            stop: false,
            msgs: vec![
                msg(1, "user", "Ultron, ouvre Spotify et mets ma playlist focus.", "voice", Value::Null, now - 360.0),
                msg(2, "ultron", "Bien sûr, monsieur. Spotify est ouvert, la playlist « Focus » est en lecture.", "typed",
                    json!("launched Spotify · playlist Focus"), now - 355.0),
                msg(3, "user", "Set a 25 minute timer and remind me to drink water.", "typed", Value::Null, now - 10.0),
                msg(4, "ultron", &format!("Done, sir. Timer set for 25 minutes. I'll remind you to drink water at {}.", hhmm(now + 1490.0)),
                    "typed", json!("timer 25:00 · reminder"), now - 9.0),
            ],
            objs: vec![json!({"id": 1, "text": "Morning workout", "done": 1}), json!({"id": 2, "text": "Read 30 pages", "done": 1}),
                       json!({"id": 3, "text": "Finish chapter 4", "done": 0}), json!({"id": 4, "text": "Learn 20 new words", "done": 0})],
            timers: vec![json!({"id": 1, "label": "25 minutes timer", "total": 1500, "end": now + 1491.0})],
            rems: vec![json!({"id": 1, "text": "Drink water", "due": now + 1490.0}), json!({"id": 2, "text": "Gym bag", "due": now + 36000.0}),
                       json!({"id": 3, "text": "Call grandma", "due": now + 2.0 * 86400.0 + 3600.0})],
            lseq: 0,
            lt: 0.0,
            vdone: vec![false; 7],
            vi: 0,
            vt: 0.0,
            vseq: 0,
            sp_at: 0.0,
            ph_at: 0.0,
            gc_at: 0.0,
            ai: (false, false, false),
            prefs: json!({"speak": true, "sounds": true, "briefing": true, "phone_briefing": true, "brief_time": "07:30",
                          "lock_on_start": false, "face_again": "5", "camera": "", "autostart": true, "use_pc": false,
                          "local_only": true, "gemma": true, "coder": true, "library": true, "watch": true, "study_on": true, "study_time": "02:00", "study_minutes": 120, "study_web": true, "home_on": param("home").is_some(), "home_sync": true, "home_think": true, "home_lend": "little", "game_close": true, "game_share": true, "calm": true, "adapt": true}),
            skins: vec![no_skin()],
            made: json!({"models": 3, "photos": 1, "liked": 1, "drawn": 15, "works": [
                {"id": 4, "name": "IMG_2031", "liked": 0, "photo": true, "look": "", "small": ""}, {"id": 3, "name": "<i>castle</i>", "liked": 0, "photo": false, "look": "sculpture", "small": ""},
                {"id": 2, "name": "toy robot", "liked": -1, "photo": false, "look": "clay", "small": ""}, {"id": 1, "name": "red dragon", "liked": 1, "photo": false, "look": "render", "small": DOT}]}),
            mcp: json!([
                {"name": "files", "where": "npx -y @modelcontextprotocol/server-filesystem C:\\Notes", "here": true, "program": true, "on": true, "key": false, "busy": false, "error": "", "running": true, "tools": [
                    {"name": "read_text_file", "about": "Read the complete contents of a file from the file system as text.", "allowed": true},
                    {"name": "write_file", "about": "Create a new file or completely overwrite an existing file with new content. Use with caution as it will overwrite existing files without warning.", "allowed": false},
                    {"name": "list_directory", "about": "Get a detailed listing of all files and directories in a specified path.", "allowed": true},
                    {"name": "search_files", "about": "Recursively search for files and directories matching a pattern. <b>All</b> of them.", "allowed": false}]},
                {"name": "team-notes", "where": "https://notes.example.com/mcp", "here": false, "program": false, "on": true, "key": false, "busy": false, "error": "it wants a key", "running": false, "tools": []}]),
            show: {
                let s = |kind: &str, role: &str, name: &str, text: &str, words: &str| json!({"kind": kind, "app": "excel.exe", "title": "Clients.xlsx", "role": role, "name": name, "nth": 0, "text": text, "words": words});
                json!({"on": false, "now": [], "fresh": null, "problem": "", "ai": "ChatGPT", "lessons": [
                    {"id": 2, "name": "Fill in one line per client", "ts": 2.0, "how": "Fill in one line per client: the name in the first column, then the city. Go on until every client of the list is in.", "steps": [
                        s("open", "", "", "", "went to excel.exe \"Clients.xlsx\""), s("click", "cell", "A2", "", "clicked cell \"A2\""), s("type", "edit", "A2", "Karim", "wrote \"Karim\" in edit \"A2\""),
                        s("note", "", "", "the city comes from the second sheet", "explained: \"the city comes from the second sheet\""), s("type", "edit", "B2", "Rabat", "wrote \"Rabat\" in edit \"B2\""), s("keys", "", "", "ctrl+s", "pressed ctrl+s")]},
                    {"id": 1, "name": "<b>Save</b> the invoices", "ts": 1.0, "how": "", "steps": [s("click", "button", "Download", "", "clicked button \"Download\"")]}]})
            },
            coach: json!({"profile": {"sex": "m", "age": 25, "cm": 178, "kg": 78, "goal": "lose", "diet": "all", "avoid": "nuts", "care": false, "steps": 8000, "nudge": true, "phone": false}, "known": true, "aim": "lose", "why": "",
                "steps": 6420, "moved": 310, "felt": true, "burned": 1490, "eaten": [1090, 74, 120, 31], "target": 2130, "protein": 125, "water": 750, "row": 0, "idea": null,
                "foods": [{"id": 1, "ts": today() + 28500.0, "name": "2 eggs, wholemeal bread", "kcal": 300}, {"id": 2, "ts": today() + 37200.0, "name": "coffee with milk", "kcal": 110}, {"id": 3, "ts": today() + 47400.0, "name": "chicken tagine, bread", "kcal": 680}],
                "week": (0..7).map(|i| json!({"day": (String::from(js_sys::Date::new(&((today() - (6 - i) as f64 * 86400.0 + 43200.0) * 1000.0).into()).to_iso_string())[..10].to_string()), "steps": ([7210, 9340, 4120, 8050, 11200, 8430, 6420][i as usize])})).collect::<Vec<_>>()}),
            home: json!({"name": "LAPTOP-ULTRON", "problem": null, "code": null, "watch": {"list": [{"id": "w1", "name": "Apple Watch"}], "code": null},
                "play": if param("game").is_some() { json!({"game": "Hollow Knight", "with": "OLD-LAPTOP", "theirs": 4, "mine": 2, "room": true}) } else { Value::Null },
                "pcs": if param("game").is_some() { json!([{"id": "p2", "name": "OLD-LAPTOP", "on": true, "lend": "little", "ready": true, "cores": 8, "shares": true, "thinks": true}]) } else { json!([{"id": "p1", "name": "GAMING-PC", "on": true, "lend": "full", "ready": true, "cores": 16, "shares": true, "thinks": true}, {"id": "p2", "name": "OLD-LAPTOP", "on": false}]) },
                "near": [{"id": "p3", "name": "<b>SALON</b>-PC"}],
                "devices": [{"id": "d1", "name": "Living room lamp", "kind": "light", "dims": true, "state": {"online": true, "on": true, "level": 60}},
                            {"id": "d2", "name": "Desk strip", "kind": "light", "dims": true, "state": {"online": true, "on": false, "level": 100}},
                            {"id": "d3", "name": "Heater plug", "kind": "plug", "dims": false, "state": {"online": false, "on": false}}],
                "seen": [{"id": "s1", "name": "Hue Bridge", "what": "Philips Hue bridge", "can": true, "used": false}, {"id": "s2", "name": "Home", "what": "Home Assistant", "can": true, "used": false},
                         {"id": "s3", "name": "Kitchen speaker", "what": "Chromecast or Google speaker", "can": false, "used": false}]}),
            learn: json!({"bits": 214, "notes": 131, "now": {"on": false}, "last": {"stop": now - 30000.0, "pages": 21, "notes": 96},
                "docs": [{"id": 3, "own": true, "title": "Projet Atlas.docx", "bits": 14, "notes": 14}, {"id": 2, "own": true, "title": "Blender donut course.pdf", "bits": 62, "notes": 41},
                         {"id": 1, "own": true, "title": "main.rs", "bits": 9, "notes": 9}, {"id": 4, "own": false, "title": "Blender · bevel", "bits": 5, "notes": 5}],
                "subjects": [{"id": "design", "name": "Design", "on": true}, {"id": "3d", "name": "3D modelling", "on": true}, {"id": "blender", "name": "Blender", "on": true},
                             {"id": "vscode", "name": "VS Code", "on": true}, {"id": "coding", "name": "Coding", "on": false}, {"id": "Figma", "name": "Figma", "on": true, "own": true}],
                "routines": [{"id": 1, "what": "set a 25 minute timer", "when": "4 min after you start your day", "state": "on", "times": 6},
                             {"id": 2, "what": "Open VS Code", "when": "around 09:10", "weekdays": true, "state": "ask"}]}),
            rev: 1,
        }
    }

    /// The dashboard tells the demo which mode it shows (get_state sends it back).
    pub fn set_mode(&mut self, m: &str) {
        self.mode = m.to_string();
    }

    fn reason() -> String {
        param("reason").unwrap_or_else(|| "voice".into())
    }

    fn ai_status(&self) -> Value {
        let next = self.next_ai();
        let one = |id: &str, label: &str, model: &str, has: bool, t: f64| json!({"id": id, "label": label, "model": model, "has_key": has,
            "state": if has { "ready" } else { "no_key" }, "detail": "", "retry_in": 0, "tokens_month": if has { t } else { 0.0 }, "monthly_limit": 0});
        json!({"order": [one("chatgpt", "ChatGPT", "chat-latest", self.ai.0, 48200.0), one("claude", "Claude", "claude-opus-5-5", self.ai.1, 9100.0),
                         one("grok", "Grok", "grok-4.7", self.ai.2, 3400.0),
                         {"id": "local", "label": "This PC", "state": "ready", "model": "qwen2.5-3b-instruct-q4_k_m"}],
               "source": next, "next": next, "pick": self.pick(), "effort": self.effort(), "local_only": self.prefs["local_only"]})
    }

    fn pick(&self) -> String {
        self.prefs["chat_ai"].as_str().unwrap_or("auto").into()
    }
    fn effort(&self) -> u64 {
        self.prefs["effort"].as_u64().unwrap_or(1)
    }

    fn next_ai(&self) -> &'static str {
        if crate::util::truthy(&self.prefs["local_only"]) { return "local" }
        match self.pick().as_str() { "local" => return "local", "chatgpt" if self.ai.0 => return "chatgpt", "claude" if self.ai.1 => return "claude", "grok" if self.ai.2 => return "grok", _ => {} }
        match self.ai {
            (true, _, _) => "chatgpt",
            (_, true, _) => "claude",
            (_, _, true) => "grok",
            _ => "local",
        }
    }

    fn settings(&self) -> Value {
        let mut s = self.prefs.clone();
        s["autostart_available"] = json!(true);
        s["has_pin"] = json!(self.has_pin);
        s["phone"] = json!(self.phone);
        s
    }

    /// A drawn head in front of the pretend camera.
    fn someone(x: f64, y: f64) -> String {
        format!("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 200 200' width='320' height='320'%3E%3Crect width='200' height='200' fill='%23241a1c'/%3E\
            %3Cpath d='M20 200c4-44 36-58 80-58s76 14 80 58z' fill='%23501216'/%3E%3Crect x='82' y='120' width='36' height='34' fill='%23b78468'/%3E\
            %3Cellipse cx='100' cy='88' rx='41' ry='52' fill='%23cf9a7c'/%3E%3Cpath d='M57 84c-4-40 18-56 44-56s46 16 42 56c-6-24-16-30-42-31-27 1-38 7-44 31z' fill='%231c1213'/%3E\
            %3Cg transform='translate({x:.1} {y:.1})' fill='%23281617'%3E%3Cellipse cx='84' cy='86' rx='5' ry='4'/%3E%3Cellipse cx='116' cy='86' rx='5' ry='4'/%3E\
            %3Cpath d='M100 88l-5 18h9M86 119q14 9 28 0' fill='none' stroke='%23704433' stroke-width='3' stroke-linecap='round'/%3E%3C/g%3E%3C/svg%3E")
    }

    fn state(&self, after: f64) -> Value {
        let now = now();
        let next = self.next_ai();
        let progress = self.pos + if self.playing { now_ms() - self.t0 } else { 0.0 };
        json!({
            "now": now, "mode": self.mode, "locked": self.locked, "has_pin": self.has_pin, "pin_blocked_for": 0,
            "timers": self.timers.iter().map(|t| { let mut t = t.clone(); t["remaining"] = json!(t.num("end") - now); t }).collect::<Vec<_>>(),
            "objectives": self.objs, "reminders": self.rems,
            "messages": self.msgs.iter().filter(|m| m.num("id") > after).collect::<Vec<_>>(), "events": [],
            "weather": {"cities": [
                {"name": "Rabat", "temp": 17, "humidity": 72, "wind": 14, "desc_en": "Partly cloudy", "tomorrow_min": 10, "tomorrow_max": 18},
                {"name": "Salé", "temp": 16, "humidity": 78, "wind": 15, "desc_en": "Light rain", "tomorrow_min": 9, "tomorrow_max": 18}]},
            "searches": self.searches,
            "activity": [{"text": "Opened Spotify", "ts": now - 355.0}, {"text": "From your phone: remind me at 18:00…", "ts": now - 2400.0},
                         {"text": "Unknown voice → ignored", "ts": now - 6000.0}, {"text": "Started with Windows", "ts": now - 9800.0}],
            "phone": {"connected": self.phone, "problem": null},
            "calendar": {"connected": self.gcal, "problem": null, "events": if self.gcal { self.events.clone() } else { vec![] }},
            "brain": {"status": param("brain").unwrap_or("ready".into()), "model": "qwen2.5-3b-instruct-q4_k_m", "source": next, "next": next, "pick": self.pick(), "effort": self.effort(), "local_only": self.prefs["local_only"],
                      "gemma": {"on": self.prefs["gemma"], "downloaded": true, "percent": null, "using": self.prefs["gemma"]},
                      "coder": {"on": self.prefs["coder"], "downloaded": true, "percent": null, "using": false}},
            "memory_count": 12,
            "voice": {"status": "ready", "voices": {"en": "en_GB-alan-medium", "fr": "fr_FR-tom-medium"}},
            "listen": {"status": "ready", "state": "idle", "model": "small"},
            "face": {"on": param("faceid").is_some(), "learned": param("faceid").is_some(), "ready": true, "pin_only": false},
            "guard": {"status": "ready", "enrolled": self.enrolled, "id_on": self.enrolled, "kws": true, "enrolling": false},
            "lock_reason": if self.locked { json!(Self::reason()) } else { Value::Null },
            "voice_unlock": self.locked && param("faceid").is_none() && Self::reason() != "strikes",
            "strikes": 0, "max_strikes": 3,
            "system": {"around": if param("around").is_some() { json!({"battery": 17, "low": true, "tight": true, "offline": true}) } else { json!({}) }, "cpu": 41, "ram_used": 5.6, "ram_total": 7.9}, "speak": param("speak").as_deref() == Some("1"),
            "music": if self.sp { json!({"connected": true, "playing": self.playing, "track": "Instant Crush", "artist": "Daft Punk, Julian Casablancas",
                                         "device": "LAPTOP-ULTRON", "art": "", "duration": 337000, "progress": progress}) }
                     else { json!({"connected": false}) },
            "volume": {"level": self.vol, "muted": self.muted},
            "skin": self.rev, "designing": false, "training": self.learn["now"],
            "home": if self.prefs.on("home_on") && !self.locked { json!({"on": true, "pcs": self.home["pcs"], "helped": "GAMING-PC", "thinker": "GAMING-PC", "away": null}) } else { json!({"on": false}) },
            "working": match param("working").as_deref() {
                Some("download") => json!({"what": "download", "percent": 37}),
                Some("opening") => json!({"what": "opening", "app": "Steam"}),
                Some(what) => json!({"what": what, "seconds": (now - self.t0 / 1000.0).max(0.0).round() + 95.0}),
                None => Value::Null,
            },
            "show": {"on": self.show["on"], "steps": self.show["now"].as_array().map_or(0, Vec::len)},
            "hands": match param("hands").as_deref() {
                Some("ask") => json!({"on": true, "asking": true, "step": "Sir, may I press \"Send\" in \"Mail\"?"}),
                Some(_) => json!({"on": true, "asking": false, "step": "type \"Dear Karim\" in document \"Message\""}),
                None => json!({"on": false, "asking": false, "step": ""}),
            },
        })
    }

    /// "make the dashboard blue", "add a widget", or a whole design as JSON (tests): ultron.exe reads much more (core/src/skin.rs).
    fn demo_skin(&self, text: &str) -> Option<Value> {
        let mut s = self.skins.last().cloned().unwrap_or_else(no_skin);
        if text.starts_with('{') {
            let new: Value = serde_json::from_str(text).ok()?;
            for (k, v) in new.as_object()? {
                s[k] = v.clone();
            }
            return Some(s);
        }
        let low = text.to_lowercase();
        let colour = [("blue", "#2b7bff"), ("green", "#25d366"), ("purple", "#9a4bff"), ("gold", "#e8b339"), ("white", "#c8c8c8")].iter().find(|c| low.contains(c.0));
        if let (true, Some(c)) = (low.contains("dashboard"), colour) {
            s["accent"] = json!(c.1);
        } else if low.contains("widget") {
            s["css"] = json!(".w-ring { width: 92px; height: 92px; margin: 0 auto; border-radius: 50%; display: grid; place-items: center; font-weight: 650; \
                background: radial-gradient(closest-side, #0b0203 78%, transparent 79%), conic-gradient(var(--red) calc(var(--v) * 1%), rgba(255,255,255,.08) 0); }\
                .w-pair { display: flex; }");
            s["widgets"] = json!([{"id": "load", "title": "System", "place": "right",
                "html": "<div class='w-pair'><div class='w-ring' data-meter='cpu' data-live='cpu'></div><div class='w-ring' data-meter='volume' data-live='volume'></div></div>"}]);
        } else {
            return None;
        }
        Some(s)
    }

    /// What ultron.exe would answer, made up.
    pub fn call(&mut self, method: &str, args: &[Value]) -> Value {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
        let num = |i: usize| args.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let text = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or("").to_string();
        let ok = json!({"ok": true});
        match method {
            "get_state" => {
                if let Some(a) = param("about") { crate::face::about(&a) }
                self.state(num(0))
            }
            "stop_answer" => {
                self.stop = true;
                Value::Null
            }
            "send_message" if self.stop => {
                let (now, id) = (now(), self.msgs.len() as i64 + 1);
                self.msgs.push(json!({"id": id, "role": "user", "text": text(0), "source": text(1), "ts": now}));
                self.msgs.push(json!({"id": id + 1, "role": "ultron", "text": "Stopped, sir.", "action": "stopped", "source": "typed", "ts": now}));
                json!({"ok": true, "reply": "Stopped, sir.", "lang": "en", "action": "stopped", "silent": true})
            }
            "send_message" => {
                let (now, id) = (now(), self.msgs.len() as i64 + 1);
                let source = if text(1).is_empty() { "typed".to_string() } else { text(1) };
                self.msgs.push(json!({"id": id, "role": "user", "text": text(0), "source": source, "ts": now}));
                if let Some(s) = self.demo_skin(&text(0)) {
                    self.skins.push(s);
                    self.rev += 1;
                }
                let code = text(0).to_lowercase().contains("function");
                let said = if code { "```rust\nfn largest(numbers: &[i32]) -> Option<i32> {\n    numbers.iter().copied().max()\n}\n```\n(Demo mode) Call `largest(&[3, 9, 4])`, sir: it gives `Some(9)`, and `None` for an empty list." }
                    else { "(Demo mode) In the real app my local brain answers here, sir." };
                self.msgs.push(json!({"id": id + 1, "role": "ultron", "text": said, "action": if code { json!("code") } else { Value::Null },
                                      "source": "typed", "ts": now}));
                json!({"ok": true, "reply": "", "lang": "en"})
            }
            "start_listening" => {
                self.lseq += 1;
                self.lt = now_ms();
                json!({"ok": true, "seq": self.lseq})
            }
            "listen_status" => {
                let t = now_ms() - self.lt;
                if t < 2200.0 {
                    json!({"state": "listening", "level": 0.3 + 0.5 * (t / 130.0).sin().abs(), "seq": self.lseq, "result": null})
                } else if t < 3000.0 {
                    json!({"state": "transcribing", "level": 0, "seq": self.lseq, "result": null})
                } else {
                    json!({"state": "idle", "level": 0, "seq": self.lseq,
                           "result": {"seq": self.lseq, "reason": "ok", "text": "Ultron, quelle est la météo demain ?", "lang": "fr"}})
                }
            }
            "stop_listening" => {
                self.lt -= 2200.0;
                Value::Null
            }
            // a pretend deep voice: talks for 3 s with a speech-like loudness
            "say" => {
                self.said = now_ms();
                json!(true)
            }
            "stop_speaking" => {
                self.said = 0.0;
                json!({"ok": true})
            }
            "voice_level" => {
                let t = now_ms() - self.said;
                if self.said > 0.0 && t < 3000.0 {
                    let l = 0.3 + 0.6 * (0.5 + 0.5 * (t * 0.03).sin()) * (0.6 + 0.4 * (t * 0.007).sin());
                    json!({"speaking": true, "level": l})
                } else {
                    json!({"speaking": false, "level": 0})
                }
            }
            "greeting" => {
                if param("brief").as_deref() != Some("1") {
                    return json!({"lang": "en", "text": "Hello, sir."});
                }
                let brief = "Good morning, sir. It's Tuesday, December 15. In Rabat it's 17 degrees, partly cloudy. Your calendar is clear for the rest of the day. 2 objectives are open, starting with Finish chapter 4.";
                self.msgs.push(json!({"id": self.msgs.len() + 1, "role": "ultron", "text": brief, "source": "system", "action": "briefing", "ts": now()}));
                json!({"lang": "en", "text": "Good morning, sir.", "brief": brief})
            }
            "lock" => {
                self.locked = true;
                Value::Null
            }
            "face_check" if !self.locked => json!({"ok": false, "error": "open"}),
            "face_check" | "face_begin" => {
                self.face_at = (now_ms(), method == "face_begin");
                ok
            }
            "face_frame" => {
                // ?facet=2 stops the pretend check after 2 seconds
                let t = param("facet").and_then(|t| t.parse().ok()).unwrap_or((now_ms() - self.face_at.0) / 1000.0);
                let (say, way, done, x, y) = match t {
                    t if t < 1.2 => ("look", None, t / 3.6, 0.0, 0.0),
                    t if t < 2.6 => ("turn", Some("left"), 0.33 + (t - 1.2) / 4.4, 14.0 * (t - 1.2), 0.0),
                    t if t < 3.4 => ("back", None, 0.66, 0.0, 0.0),
                    t if t < 4.6 => ("turn", Some("up"), 0.66 + (t - 3.4) / 4.0, 0.0, -10.0 * (t - 3.4)),
                    _ => ("back", None, 1.0, 0.0, 0.0),
                };
                let (no, yes) = (param("face").filter(|_| t >= 2.0), t >= 5.0);
                if yes && no.is_none() { self.locked = false; }
                json!({"ok": true, "stage": if no.is_some() { "no" } else if yes { "yes" } else { "look" }, "say": no.unwrap_or(say.into()), "way": way, "done": done,
                       "left": 2, "learn": self.face_at.1, "picture": Self::someone(x, y)})
            }
            "face_cameras" => json!(["Integrated Webcam", "USB Camera"]),
            "face_forget" | "face_cancel" => ok,
            "unlock" if text(0) == "0000" => json!({"ok": false, "error": "wrong", "left": 4}),
            "unlock" => {
                self.locked = false;
                ok
            }
            "set_pin" => {
                self.has_pin = true;
                ok
            }
            "quick_timer" => {
                let m = num(0);
                self.timers.push(json!({"id": now_ms(), "label": format!("{} min timer", crate::util::js_num(m)), "total": m * 60.0, "end": now() + m * 60.0}));
                Value::Null
            }
            "cancel_timer" => {
                self.timers.retain(|t| t.num("id") != num(0));
                Value::Null
            }
            "add_objective" => {
                self.objs.push(json!({"id": now_ms(), "text": text(0), "done": 0}));
                Value::Null
            }
            "toggle_objective" => {
                if let Some(o) = self.objs.iter_mut().find(|o| o.num("id") == num(0)) {
                    o["done"] = json!(if o.on("done") { 0 } else { 1 });
                }
                Value::Null
            }
            "delete_objective" => {
                self.objs.retain(|o| o.num("id") != num(0));
                Value::Null
            }
            "delete_reminder" => {
                self.rems.retain(|r| r.num("id") != num(0));
                Value::Null
            }
            "voiceid_begin" => {
                self.vdone = vec![false; 7];
                let p = ["Ultron", "Ultron", "Ultron", "Ultron, what's the weather in Rabat today?", "Ultron, mets un minuteur de dix minutes, s'il te plaît.",
                         "I'd like to listen to some music while I work tonight.", "Bonjour, c'est moi. Tu reconnais ma voix maintenant ?"];
                let prompts: Vec<Value> = p.iter().enumerate()
                    .map(|(i, t)| json!({"kind": if i < 3 { "wake" } else if i < 5 { "cmd" } else { "other" }, "text": t})).collect();
                json!({"ok": true, "prompts": prompts})
            }
            "voiceid_record" => {
                self.vi = num(0) as usize;
                self.vt = now_ms();
                self.vseq += 1;
                json!({"ok": true, "seq": self.vseq})
            }
            "voiceid_status" => {
                let t = now_ms() - self.vt;
                if t < 1500.0 {
                    return json!({"state": "recording", "level": 0.3 + 0.4 * (t / 120.0).sin().abs(), "result": null, "done": self.vdone});
                }
                if let Some(d) = self.vdone.get_mut(self.vi) {
                    *d = true;
                }
                json!({"state": "idle", "level": 0, "result": {"seq": self.vseq, "index": self.vi, "ok": true, "reason": "ok"}, "done": self.vdone})
            }
            "voiceid_finish" => {
                self.enrolled = true;
                json!({"ok": true, "threshold": 0.45, "consistency": 0.72, "kws_hits": 4, "kws_total": 5})
            }
            "voiceid_forget" => {
                self.enrolled = false;
                ok
            }
            "media_button" => {
                match text(0).as_str() {
                    "toggle" => {
                        self.pos += if self.playing { now_ms() - self.t0 } else { 0.0 };
                        self.t0 = now_ms();
                        self.playing = !self.playing;
                    }
                    "next" | "prev" => {
                        self.pos = 0.0;
                        self.t0 = now_ms();
                    }
                    _ => {}
                }
                ok
            }
            "volume_set" => {
                self.vol = num(0);
                self.muted = false;
                json!({"ok": true, "level": self.vol})
            }
            "volume_mute" => {
                self.muted = crate::util::truthy(&arg(0));
                ok
            }
            "spotify_status" => json!({"connected": self.sp, "redirect_uri": "http://127.0.0.1:8765/callback"}),
            "spotify_connect" => {
                let id = text(0);
                if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
                    return json!({"ok": false, "error": "bad_client_id"});
                }
                self.sp_at = now_ms();
                ok
            }
            "spotify_connect_status" => {
                if now_ms() - self.sp_at < 2500.0 {
                    return json!({"stage": "waiting"});
                }
                self.sp = true;
                json!({"stage": "done", "connected": true})
            }
            "spotify_disconnect" => {
                self.sp = false;
                ok
            }
            "phone_status" => json!({"connected": self.phone, "bot": "UltronHomeBot"}),
            "ai_status" => self.ai_status(),
            "ai_set_key" => {
                let key = text(1);
                if !key.is_empty() && key.chars().count() < 20 {
                    return json!({"ok": false, "error": "bad_key"});
                }
                match text(0).as_str() {
                    "chatgpt" => self.ai.0 = !key.is_empty(),
                    "claude" => self.ai.1 = !key.is_empty(),
                    "grok" => self.ai.2 = !key.is_empty(),
                    _ => {}
                }
                json!({"ok": true, "ai": self.ai_status()})
            }
            "ai_test" => {
                let has = match text(0).as_str() { "chatgpt" => self.ai.0, "claude" => self.ai.1, "grok" => self.ai.2, _ => false };
                if has { json!({"ok": true, "text": "Ready, sir.", "ai": self.ai_status()}) } else { json!({"ok": false, "error": "no_key"}) }
            }
            "phone_connect" => {
                let tok = text(0);
                let good = tok.split_once(':').is_some_and(|(a, b)| {
                    (5..=12).contains(&a.len()) && a.chars().all(|c| c.is_ascii_digit())
                        && (30..=50).contains(&b.len()) && b.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                });
                if !good {
                    return json!({"ok": false, "error": "bad_token"});
                }
                self.ph_at = now_ms();
                json!({"ok": true, "code": "482913", "bot": "UltronHomeBot", "link": "https://t.me/UltronHomeBot?start=482913"})
            }
            "phone_pair_status" => {
                if now_ms() - self.ph_at < 4000.0 {
                    return json!({"stage": "waiting"});
                }
                self.phone = true;
                json!({"stage": "done", "connected": true})
            }
            "phone_disconnect" => {
                self.phone = false;
                ok
            }
            "phone_test" => ok,
            "calendar_status" => json!({"connected": self.gcal, "download": "client_secret_7240-ultron.apps.googleusercontent.com.json", "saved_client": false}),
            "calendar_connect" => {
                self.gc_at = now_ms();
                ok
            }
            "calendar_connect_status" => {
                if now_ms() - self.gc_at < 2500.0 {
                    return json!({"stage": "waiting"});
                }
                self.gcal = true;
                json!({"stage": "done", "connected": true})
            }
            "calendar_disconnect" => {
                self.gcal = false;
                ok
            }
            "skin_get" => {
                let mut s = self.skins.last().cloned().unwrap_or_else(no_skin);
                s["rev"] = json!(self.rev);
                s["can_undo"] = json!(self.skins.len() > 1);
                s
            }
            "skin_undo" | "skin_reset" => {
                let had = self.skins.len() > 1;
                if had {
                    if method == "skin_undo" { self.skins.pop(); } else { self.skins = vec![no_skin()]; }
                    self.rev += 1;
                }
                json!({"ok": had})
            }
            m if m.starts_with("learn_") => {
                let id = arg(0);
                let mut r = json!({"ok": true});
                match m {
                    "learn_start" => self.learn["now"] = json!({"on": true, "step": "Studying: Blender · extrude faces", "left": 2400}),
                    "learn_stop" => self.learn["now"] = json!({"on": false}),
                    "learn_add" => {
                        let n = self.learn.list("docs").len() + 10;
                        self.learn["docs"].as_array_mut().unwrap().insert(0, json!({"id": n, "own": true, "title": "<b>notes</b>.pdf", "bits": 12, "notes": 0}));
                        r = json!({"ok": true, "added": 1, "bad": [{"name": "photo.png", "why": "no_text"}]});
                    }
                    "learn_forget" => self.learn["docs"].as_array_mut().unwrap().retain(|d| d["id"] != id),
                    "learn_routine" | "learn_subject" => {
                        let list = self.learn[if m == "learn_routine" { "routines" } else { "subjects" }].as_array_mut().unwrap();
                        if arg(1).is_null() { list.retain(|d| d["id"] != id) }
                        else if let Some(x) = list.iter_mut().find(|d| d["id"] == id) {
                            if m == "learn_routine" { x["state"] = json!(if arg(1) == true { "on" } else { "off" }) } else { x["on"] = arg(1) }
                        } else { list.push(json!({"id": id, "name": id, "on": true, "own": true})) }
                    }
                    "learn_wipe" => { self.learn["docs"] = json!([]); self.learn["routines"] = json!([]); self.learn["bits"] = json!(0); }
                    _ => {}
                }
                r["learn"] = self.learn.clone();
                r["learn"]["settings"] = self.settings();
                match m {
                    "learn_like" => for w in self.made["works"].as_array_mut().unwrap().iter_mut().filter(|w| w["id"] == id) { w["liked"] = arg(1) },
                    "learn_drop" => self.made["works"].as_array_mut().unwrap().retain(|w| w["id"] != id),
                    "learn_wipe" => self.made["works"] = json!([]),
                    _ => {}
                }
                if m != "learn_get" { r["learn"]["made"] = self.made.clone() }
                r
            }
            m if m.starts_with("show_") => {
                let (id, v) = (arg(0), &mut self.show);
                let mut r = json!({"ok": true});
                let lessons = |v: &mut Value, f: &mut dyn FnMut(&mut Vec<Value>)| f(v["lessons"].as_array_mut().unwrap());
                match m {
                    "show_start" => {
                        v["on"] = json!(true);
                        v["how"] = arg(1);
                        v["now"] = v["lessons"][0]["steps"].clone();
                    }
                    "show_stop" | "show_new" => {
                        let how = if m == "show_new" { id.clone() } else { v["how"].clone() };
                        let new = json!({"id": 9, "name": how, "how": how, "ts": 9.0, "steps": if m == "show_new" { json!([]) } else { v["now"].clone() }});
                        lessons(v, &mut |l| { l.retain(|x| x["id"] != 9); l.insert(0, new.clone()) });
                        (v["on"], v["now"], v["fresh"]) = (json!(false), json!([]), json!(9));
                        r["id"] = json!(9);
                    }
                    "show_forget" => lessons(v, &mut |l| l.retain(|x| x["id"] != id)),
                    "show_edit" => {
                        let (what, n, text) = (arg(1), arg(2).as_u64().unwrap_or(0) as usize, arg(3));
                        lessons(v, &mut |l| if let Some(x) = l.iter_mut().find(|x| x["id"] == id) {
                            match what.as_str() {
                                Some("drop") => { x["steps"].as_array_mut().unwrap().remove(n); }
                                Some("text") => x["steps"][n]["text"] = text.clone(),
                                _ => x["how"] = text.clone(),
                            }
                        });
                    }
                    "show_go" => r["say"] = json!("Very well, sir. I'll use the PC. Say stop, or hold Esc, to stop me."),
                    _ => {}
                }
                r["show"] = self.show.clone();
                r
            }
            m if m.starts_with("mcp_") => {
                let (name, list) = (arg(0), self.mcp.as_array_mut().unwrap());
                let mut r = json!({"ok": true});
                match m {
                    "mcp_ready" if arg(1) == "" && !["memory", "browser", "documents", "huggingface", "exa", "context7", "deepwiki", "microsoft-learn"].contains(&name.as_str().unwrap_or("")) => r = json!({"ok": false, "error": if name == "files" || name == "excel" { "no_folder" } else { "no_key" }}),
                    "mcp_ready" => list.push(json!({"name": name, "where": "", "here": false, "program": false, "on": true, "key": true, "busy": true, "error": "", "tools": []})),
                    "mcp_add" if name.as_str().unwrap_or("").trim().is_empty() => r = json!({"ok": false, "error": "empty"}),
                    "mcp_add" => list.push(json!({"name": arg(1).as_str().filter(|n| !n.is_empty()).unwrap_or("new-box"), "where": name, "here": true, "program": true, "on": true, "key": false, "busy": true, "error": "", "tools": []})),
                    "mcp_remove" => list.retain(|b| b["name"] != name),
                    "mcp_on" => for b in list.iter_mut().filter(|b| b["name"] == name) { b["on"] = arg(1) },
                    "mcp_check" => for b in list.iter_mut().filter(|b| b["name"] == name) { b["busy"] = json!(true) },
                    "mcp_allow" => for b in list.iter_mut().filter(|b| b["name"] == name) {
                        for t in b["tools"].as_array_mut().unwrap().iter_mut().filter(|t| t["name"] == arg(1)) { t["allowed"] = arg(2) }
                    },
                    _ => {}
                }
                let one = |id: &str, name: &str, about: &str, hint: &str, page: bool, online: bool| json!({"id": id, "name": name, "about": about, "hint": hint, "page": page, "online": online, "secret": page});
                r["mcp"] = json!({"boxes": self.mcp, "local_only": false, "ready": [
                    one("firecrawl", "Firecrawl", "Searches the web and reads whole pages.", "Key (starts with fc-)", true, true),
                    one("perplexity", "Perplexity", "Answers from the web of today, with its sources. Its key uses credit you buy there.", "Key (starts with pplx-)", true, true),
                    one("composio", "Composio", "One key for many apps: Gmail, Slack, Notion, GitHub… You connect each app on its website.", "Key (starts with ck_)", true, true),
                    one("instagram", "Instagram", "Through Composio, as Instagram has no tool box of its own. Only for a Business or Creator account: connect it on Composio's website.", "Composio key (starts with ck_)", true, true),
                    one("discord", "Discord", "Reads and writes in your servers, as a bot you create and invite. Made by a volunteer, not by Discord. Needs Node.js.", "The token of your bot", true, true),
                    one("heygen", "HeyGen", "Videos with a talking avatar. Each video uses your HeyGen credit. Needs uv.", "HeyGen key", true, true),
                    one("notion", "Notion", "Your Notion pages: finds, reads and writes those you share with the key. Needs Node.js.", "Key (starts with ntn_)", true, true),
                    one("files", "Files", "Reads and writes files in one folder, and nowhere else. Needs Node.js.", "Folder, like C:\\Notes", false, false),
                    one("memory", "Memory", "A notebook on this PC where the AIs keep facts and how they are linked. Needs Node.js.", "", false, false),
                    one("browser", "Browser", "Opens websites in a window of its own and clicks, reads and fills in there. By Microsoft. Needs Node.js, and Edge (Windows) or Chrome.", "", false, true),
                    one("documents", "Documents", "Reads PDF, Word, PowerPoint and Excel files, and web pages. By Microsoft. Needs uv.", "", false, true),
                    one("excel", "Excel", "Makes and changes Excel files in one folder, without Excel. Made by a volunteer, not by Microsoft. Needs uv.", "Folder, like C:\\Budget", false, false),
                    one("github", "GitHub", "Your projects: code, issues, pull requests. It can do what you tick when you make the key.", "Key (starts with github_pat_)", true, true),
                    one("huggingface", "Hugging Face", "Finds AI models, data and papers. A free key also shows your own.", "Key (starts with hf_), or leave empty", true, true),
                    one("exa", "Exa", "Searches the web and reads pages. Works without a key; with one it can do more.", "Key, or leave empty", true, true),
                    one("tavily", "Tavily", "Searches the web, made for AIs.", "Key (starts with tvly-)", true, true),
                    one("context7", "Context7", "The newest manuals of programming tools, so the AIs write code that works today. Works without a key; a free one allows more questions.", "Key, or leave empty", true, true),
                    one("deepwiki", "DeepWiki", "Explains any public GitHub project. Free, without a key.", "", false, true),
                    one("microsoft-learn", "Microsoft Learn", "Microsoft's own help for Windows, Office, Azure and code. Free, without a key.", "", false, true),
                    one("airtable", "Airtable", "Your Airtable tables: reads and changes what you tick when you make the key.", "Key (starts with pat)", true, true),
                    one("elevenlabs", "ElevenLabs", "Voices, sounds and music, saved on your desktop. Uses your ElevenLabs credit. Needs uv.", "ElevenLabs key", true, true)]});
                r
            }
            m if m.starts_with("coach_") => {
                let c = &mut self.coach;
                let mut r = json!({"ok": true});
                match m {
                    "coach_water" => c["water"] = json!(c.num("water") + 250.0),
                    "coach_profile" => for (k, v) in args.first().and_then(Value::as_object).into_iter().flatten() { c["profile"][k] = v.clone() },
                    "coach_food" => {
                        c["foods"].as_array_mut().unwrap().push(json!({"id": now(), "ts": now(), "name": arg(0), "kcal": 250}));
                        c["eaten"][0] = json!(c["eaten"][0].as_f64().unwrap_or(0.0) + 250.0);
                        r["said"] = json!(format!("Noted, sir: {}, about 250 calories.", arg(0).as_str().unwrap_or("")));
                    }
                    "coach_remove" => { let id = args[0].as_f64(); c["foods"].as_array_mut().unwrap().retain(|f| f["id"].as_f64() != id) }
                    "coach_idea" => c["idea"] = json!({"name": "Salmon, sweet potato and broccoli", "parts": "150 g salmon, 210 g sweet potato, 190 g broccoli", "kcal": 570, "protein": 42}),
                    "coach_eat" => c["idea"] = Value::Null,
                    _ => {}
                }
                r["coach"] = c.clone();
                r
            }
            m if m.starts_with("home_") => {
                let (id, h) = (arg(0), &mut self.home);
                let mut r = json!({"ok": true});
                let list = |h: &mut Value, k: &str, f: &mut dyn FnMut(&mut Vec<Value>)| f(h[k].as_array_mut().unwrap());
                match m {
                    "home_code" => h["code"] = json!({"code": "482913", "left": 300}),
                    "home_code_stop" => h["code"] = Value::Null,
                    "home_watch_code" => h["watch"]["code"] = json!({"code": "482913", "left": 300, "at": "192.168.1.20:48652", "qr": {"n": 21, "d": (0..441).filter(|i| i * 7 % 5 < 2).map(|i| format!("M{} {}h1v1h-1z", i % 21, i / 21)).collect::<String>()}}),
                    "home_watch_stop" => h["watch"]["code"] = Value::Null,
                    "home_watch_forget" => h["watch"]["list"] = json!([]),
                    "home_link" if arg(1) == "482913" => {
                        list(h, "near", &mut |l| l.retain(|p| p["id"] != id));
                        list(h, "pcs", &mut |l| l.push(json!({"id": id, "name": "SALON-PC", "on": true, "lend": "off", "shares": true})));
                    }
                    "home_link" => r = json!({"error": "wrong_code"}),
                    "home_unlink" => list(h, "pcs", &mut |l| l.retain(|p| p["id"] != id)),
                    "home_forget" => list(h, "devices", &mut |l| l.retain(|p| p["id"] != id)),
                    "home_name" => list(h, "devices", &mut |l| for d in l.iter_mut().filter(|d| d["id"] == id) { d["name"] = arg(1) }),
                    "home_do" => list(h, "devices", &mut |l| for d in l.iter_mut().filter(|d| d["id"] == id) {
                        if arg(1).is_boolean() { d["state"]["on"] = arg(1) } else { d["state"]["level"] = arg(1) }
                    }),
                    "home_allow" if id == "s1" => r = json!({"error": "press_button"}),
                    "home_allow" if arg(1) == "" => r = json!({"error": "token"}),
                    "home_allow" => {
                        list(h, "seen", &mut |l| for d in l.iter_mut().filter(|d| d["id"] == id) { d["used"] = json!(true) });
                        list(h, "devices", &mut |l| l.push(json!({"id": "d9", "name": "Volet du salon", "kind": "blind", "dims": true, "state": {"online": true, "on": true, "level": 100}})));
                        r["added"] = json!(1);
                    }
                    "home_add" => r = json!({"error": "bad_address"}),
                    _ => {}
                }
                let on = self.prefs.on("home_on");
                r["home"] = self.home.clone();
                r["home"]["on"] = json!(on);
                r["home"]["settings"] = self.settings();
                if !on { for k in ["pcs", "near", "devices", "seen"] { r["home"][k] = json!([]) } }
                r
            }
            "settings_get" => self.settings(),
            "settings_set" => {
                let (k, v) = (text(0), arg(1));
                if k == "phone_briefing" && crate::util::truthy(&v) && !self.phone {
                    return json!({"ok": false, "error": "no_phone", "settings": self.settings()});
                }
                self.prefs[k.as_str()] = v;
                json!({"ok": true, "settings": self.settings()})
            }
            // expand, collapse, stop_speaking, cancel_listening, voiceid_cancel, open_link, open_source…: nothing to do
            _ => Value::Null,
        }
    }
}

impl Default for Demo {
    fn default() -> Self {
        Self::new()
    }
}
