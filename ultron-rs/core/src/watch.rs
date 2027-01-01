//! Ultron on a watch. He keeps a small web page on the home network for the watches the owner added:
//! - a watch with a browser (Wear OS, Galaxy Watch, an Apple Watch through a link) opens the page, `/w/<key>`;
//! - an Apple Watch shortcut, or any other program, sends its words to `/ask/<key>` and gets plain words back.
//!   Every other watch shows Ultron's Telegram messages, and answers them, by itself (telegram.rs).
//!
//! The page is open only while there is a watch, or a code to add one. Only addresses at home are answered. The line isn't
//! encrypted (a watch accepts no home-made certificate), so a watch may ask and command, but never use the mouse and the
//! keyboard (hands.rs) or the connected tools (mcp.rs).
use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::time::Instant;

const PORT: u16 = 48652;
/// The longest request, and how long one may take to arrive.
const LONGEST: usize = 16 << 10;
const SLOW: Duration = Duration::from_secs(8);
/// A shortcut waits this long for its answer: watches give up after a minute.
const PATIENCE: Duration = Duration::from_secs(45);
/// Longer work (a 3D model, a video) doesn't keep the watch waiting: its result comes on the page when it's there.
const SHORT_WORK: f64 = 25.0;
const MOST: usize = 8;

/// A watch the owner added, in secrets\home.json. The key itself is only in the watch.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(in crate::ultron) struct Watch {
    id: String,
    name: String,
    /// SHA-256 of its key
    key: String,
}

#[derive(Default)]
struct Talk {
    asked: String,
    /// the last message before the question
    after: i64,
    busy: bool,
    /// what he says without writing it in the chat (he is locked)
    note: Option<String>,
    at: f64,
    /// searches and other work begun by this question and not finished
    working: Arc<AtomicUsize>,
}
#[derive(Default)]
pub(super) struct Door {
    port: AtomicU16,
    turn: AtomicU64,
    lines: Arc<AtomicUsize>,
    pub(super) code: Mutex<Option<Code>>,
    talk: Mutex<Talk>,
}

/// Counts as long as it lives.
pub(in crate::ultron) struct Count(Arc<AtomicUsize>);
impl Count {
    fn new(n: &Arc<AtomicUsize>) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n.clone())
    }
}
impl Drop for Count {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn hash(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// This PC's address at home: the one it would use to reach others. Nothing is sent.
fn my_address() -> Option<IpAddr> {
    let way_out = || {
        let s = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
        s.connect(("10.254.254.254", 9)).ok()?;
        Some(s.local_addr().ok()?.ip())
    };
    let good = |ip: &IpAddr| ip.is_ipv4() && !ip.is_loopback() && !ip.is_unspecified() && link::at_home(ip);
    way_out().filter(good).or_else(|| {
        let all = sysinfo::Networks::new_with_refreshed_list().ok()?;
        let found = all.values().flat_map(|n| n.ip_networks().iter().map(|i| i.addr)).find(good);
        found
    })
}

/// A picture of the address for a phone's camera: its side, and an SVG path.
fn qr(text: &str) -> Value {
    let Ok(q) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else { return Value::Null };
    let n = q.size();
    let d: String = (0..n).flat_map(|y| (0..n).map(move |x| (x, y))).filter(|(x, y)| q.get_module(*x, *y)).map(|(x, y)| format!("M{x} {y}h1v1h-1z")).collect();
    json!({"n": n, "d": d})
}

// ---------------------------------------------------------------------------------------------- what a watch sends

#[derive(Default, Debug)]
struct Request {
    post: bool,
    path: String,
    query: String,
    head: HashMap<String, String>,
    body: Vec<u8>,
}
impl Request {
    fn read(tcp: &mut TcpStream) -> Option<Self> {
        let end = Instant::now() + SLOW;
        let mut all = Vec::new();
        let mut more = |all: &mut Vec<u8>| -> Option<()> {
            let left = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?;
            tcp.set_read_timeout(Some(left)).ok()?;
            let mut part = [0; 2048];
            let n = tcp.read(&mut part).ok().filter(|n| *n > 0)?;
            all.extend_from_slice(&part[..n]);
            (all.len() <= LONGEST).then_some(())
        };
        let stop = loop {
            if let Some(i) = all.windows(4).position(|w| w == b"\r\n\r\n") { break i }
            more(&mut all)?;
        };
        let head = String::from_utf8_lossy(&all[..stop]).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, target) = (first.next()?, first.next()?);
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let head: HashMap<String, String> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
        let long: usize = head.get("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
        if !["GET", "POST"].contains(&method) || long > LONGEST { return None }
        while all.len() < stop + 4 + long { more(&mut all)? }
        Some(Self { post: method == "POST", path: path.into(), query: query.into(), head, body: all[stop + 4..stop + 4 + long].to_vec() })
    }
    fn head(&self, k: &str) -> &str {
        self.head.get(k).map_or("", String::as_str)
    }
    /// Called by its own address, and by its own page: not through a website the owner visits.
    fn honest(&self) -> bool {
        let host = self.head("host");
        let name = host.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map_or(host, |x| x.0);
        let ours = name.trim_matches(['[', ']']).parse().is_ok_and(|ip: IpAddr| link::at_home(&ip)) || name == "localhost" || name.to_ascii_lowercase().ends_with(".local");
        let from = self.head("origin");
        ours && (from.is_empty() || from == "null" || from.strip_prefix("http://") == Some(host))
    }
    /// A field of the form, however it was sent: as a web page does, with parts, as JSON, or the bare words.
    fn field(&self, name: &str) -> String {
        let find = |b: &[u8]| url::form_urlencoded::parse(b).find(|(k, v)| k == name && !v.trim().is_empty()).map(|(_, v)| v.into_owned());
        let kind = self.head("content-type");
        let text = String::from_utf8_lossy(&self.body);
        let sent = if kind.contains("json") {
            serde_json::from_str::<Value>(&text).ok().and_then(|v| v[name].as_str().map(String::from).or_else(|| v[name].as_f64().map(|n| n.to_string())))
        } else if let Some(b) = kind.split("boundary=").nth(1).filter(|_| kind.contains("multipart")) {
            let mark = format!("--{}", b.split(';').next().unwrap_or(b).trim_matches('"'));
            text.split(mark.as_str()).filter_map(|p| p.split_once("\r\n\r\n")).find(|(h, _)| h.contains(&format!("name=\"{name}\""))).map(|(_, v)| v.trim_end_matches("\r\n").to_string())
        } else if kind.starts_with("text/plain") {
            (name == "say").then(|| text.into_owned())
        } else { find(&self.body) };
        sent.or_else(|| find(self.query.as_bytes())).unwrap_or_default().trim().chars().take(if name == "say" || name == "text" { 600 } else { 6000 }).collect()
    }
    fn french(&self) -> bool {
        self.head("accept-language").trim_start().to_ascii_lowercase().starts_with("fr")
    }
    /// What it is, as well as it says. An Apple Watch is added from its iPhone.
    fn name(&self) -> &'static str {
        let a = self.head("user-agent");
        let has = |w: &[&str]| w.iter().any(|w| a.contains(w));
        if has(&["iPhone", "Apple Watch", "Watch OS", "watchOS"]) { "Apple Watch" } else if has(&["SM-R", "SM-L"]) { "Galaxy Watch" } else if has(&["Android"]) { "Android watch" } else { "Watch" }
    }
}

enum Say { Page(String), Words(String), Go(String), Nothing }
impl Say {
    fn send(self, tcp: &mut TcpStream) {
        let (status, kind, body, more) = match self {
            Say::Page(b) => ("200 OK", "text/html", b, String::new()),
            Say::Words(b) => ("200 OK", "text/plain", b, String::new()),
            Say::Go(to) => ("303 See Other", "text/plain", String::new(), format!("Location: {to}\r\n")),
            Say::Nothing => ("404 Not Found", "text/plain", String::new(), String::new()),
        };
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n{more}Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
            X-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'\r\nConnection: close\r\n\r\n", body.len());
        let _ = tcp.set_write_timeout(Some(SLOW));
        let _ = tcp.write_all(head.as_bytes()).and_then(|()| tcp.write_all(body.as_bytes()));
    }
}

fn page(fr: bool, waiting: bool, body: &str) -> Say {
    Say::Page(include_str!("watch.html").replace("{lang}", if fr { "fr" } else { "en" }).replace("{again}", if waiting { "<meta http-equiv=\"refresh\" content=\"2\">" } else { "" })
        .replace("{class}", if waiting { "wait" } else { "" }).replace("{body}", body))
}

/// The buttons: what is written on them, and what they say.
fn quick(fr: bool, lights: bool, phone: bool) -> Vec<(&'static str, &'static str)> {
    let mut all = if fr { vec![("Aujourd'hui", "qu'est-ce que j'ai aujourd'hui ?"), ("Que manger ?", "qu'est-ce que je peux manger ?"), ("Mon bilan", "mon bilan"), ("Un verre d'eau", "j'ai bu un verre d'eau"), ("Météo", "quel temps fait-il ?"), ("Minuteur 5 min", "mets un minuteur de 5 minutes"), ("Musique · pause", "mets la musique en pause"), ("Chanson suivante", "chanson suivante")] }
        else { vec![("Today", "what's on my calendar today?"), ("What to eat?", "what should I eat?"), ("My day", "how is my day going?"), ("Glass of water", "I drank a glass of water"), ("Weather", "what's the weather?"), ("Timer 5 min", "set a 5 minute timer"), ("Music · pause", "pause the music"), ("Next song", "next song")] };
    if lights { all.push(if fr { ("Éteindre les lumières", "éteins toutes les lumières") } else { ("Lights off", "turn off all the lights") }) }
    if phone { all.push(if fr { ("Trouver mon téléphone", "fais sonner mon téléphone") } else { ("Find my phone", "find my phone") }) }
    all
}

impl Ultron {
    // ------------------------------------------------------------------------------------------ the door

    pub fn watch_port(&self) -> u16 {
        self.home.watch.port.load(Ordering::SeqCst)
    }
    pub(in crate::ultron) fn watch_count(&self) -> Count {
        Count::new(&self.home.watch.talk.lock().working)
    }
    fn watches(&self) -> Vec<Watch> {
        self.home.saved.lock().watches.clone()
    }
    fn watch_code_now(&self) -> Option<(String, f64)> {
        self.home.watch.code.lock().as_ref().filter(|c| now() < c.until && c.tries < TRIES).map(|c| (c.code.clone(), c.until - now()))
    }

    /// Opens the door if a watch may come, and closes it if none can.
    pub(super) fn watch_door(&self) {
        let d = &self.home.watch;
        let wanted = self.home_port() != 0 && (!self.home.saved.lock().watches.is_empty() || self.watch_code_now().is_some());
        if wanted == (self.watch_port() != 0) { return }
        let turn = d.turn.fetch_add(1, Ordering::SeqCst) + 1;
        if !wanted {
            let port = d.port.swap(0, Ordering::SeqCst);
            let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)); // wakes it, so that it closes
            return;
        }
        let door = match TcpListener::bind(("0.0.0.0", PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", 0))) {
            Ok(l) => l,
            Err(e) => return eprintln!("[watch] {e}"),
        };
        d.port.store(door.local_addr().map_or(0, |a| a.port()), Ordering::SeqCst);
        let w = self.me.clone();
        let _ = std::thread::Builder::new().name("watch-door".into()).spawn(move || for tcp in door.incoming() {
            let Some(u) = w.upgrade().filter(|u| u.home.watch.turn.load(Ordering::SeqCst) == turn) else { return };
            let Ok(mut tcp) = tcp else { std::thread::sleep(Duration::from_millis(200)); continue };
            if u.home.watch.lines.load(Ordering::SeqCst) >= MOST || !tcp.peer_addr().is_ok_and(|a| link::at_home(&a.ip())) { continue }
            let one = Count::new(&u.home.watch.lines);
            let _ = std::thread::Builder::new().name("watch-line".into()).spawn(move || {
                let _one = one;
                if let Some(r) = Request::read(&mut tcp) { u.watch_serve(&r).send(&mut tcp) }
            });
        });
    }

    fn watch_serve(&self, r: &Request) -> Say {
        if !r.honest() { return Say::Nothing }
        if r.path == "/" { return self.watch_add(r) }
        let mut parts = r.path.trim_matches('/').split('/');
        let (what, key, more) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next());
        let h = hash(key);
        if key.is_empty() || !self.home.saved.lock().watches.iter().any(|w| w.key == h) { return Say::Nothing }
        let said = Some(r.field("say")).filter(|s| !s.is_empty()).unwrap_or_else(|| r.field("text"));
        match (what, more) {
            ("w", None) if r.post => {
                if !said.is_empty() { self.watch_ask(&said); }
                self.watch_wait(Duration::from_millis(2500));
                Say::Go(format!("/w/{key}"))
            }
            ("w", None) => self.watch_page(r.french(), key),
            ("w", Some("apple")) => self.watch_apple(r, key),
            // what the watch counted, sent by a shortcut on its phone
            ("health", None) => {
                let fr = r.french();
                Say::Words(self.coach_watch(&r.field("steps"), &r.field("active"), &r.field("weight"), if fr { "fr" } else { "en" }))
            }
            ("ask", None) => {
                let fr = if said.is_empty() { r.french() } else { detect_lang(&said) == "fr" };
                if !said.is_empty() && !self.watch_ask(&said) {
                    return Say::Words(if fr { "Je réponds encore à votre dernière question, monsieur." } else { "I'm still answering your last question, sir." }.into());
                }
                let done = self.watch_wait(PATIENCE) && self.home.watch.talk.lock().working.load(Ordering::SeqCst) == 0;
                let mut words = self.watch_answers().join("\n");
                if !done { words = format!("{words}\n{}", if fr { "Je n'ai pas encore fini, monsieur. La réponse sera aussi dans la discussion." } else { "I'm not done yet, sir. The answer will be in the chat too." }) }
                if words.trim().is_empty() { words = if fr { "À votre service, monsieur." } else { "At your service, sir." }.into() }
                Say::Words(words.trim().into())
            }
            _ => Say::Nothing,
        }
    }

    // ------------------------------------------------------------------------------------------ adding one

    fn watch_add(&self, r: &Request) -> Say {
        let fr = r.french();
        let code: String = r.field("code").chars().filter(char::is_ascii_digit).collect();
        let mut problem = "";
        if r.post {
            // a try counts before anything is answered
            let mut c = self.home.watch.code.lock();
            let right = match c.as_mut() {
                Some(x) if now() < x.until && x.tries < TRIES => { x.tries += 1; code == x.code }
                _ => { *c = None; problem = if fr { "Ce code n'est plus valable. Demandez-en un nouveau à Ultron." } else { "That code is over. Ask Ultron for a new one." }; false }
            };
            if right {
                *c = None;
                drop(c);
                let mut b = [0; 16];
                if getrandom::fill(&mut b).is_err() { return Say::Nothing }
                let key: String = b.iter().map(|b| format!("{b:02x}")).collect();
                let h = hash(&key);
                let name = self.home.change(|s| {
                    let same = s.watches.iter().filter(|w| w.name.starts_with(r.name())).count();
                    let name = if same == 0 { r.name().to_string() } else { format!("{} {}", r.name(), same + 1) };
                    s.watches.push(Watch { id: h[..12].into(), name: name.clone(), key: h });
                    name
                });
                self.store.log("system", &format!("{name} added"));
                self.store.add_message("ultron", &format!("{name} may talk to me now, sir."), "system", Some("home"), "en");
                return Say::Go(format!("/w/{key}{}", if name.starts_with("Apple") { "/apple" } else { "" }));
            }
            if problem.is_empty() { problem = if fr { "Ce n'est pas le code." } else { "That isn't the code." } }
        }
        let (note, go) = if fr { ("Le code à 6 chiffres affiché par Ultron", "Continuer") } else { ("The 6 digits Ultron shows", "Continue") };
        page(fr, false, &format!("<p>{}</p><form method=\"post\" action=\"/\" autocomplete=\"off\"><input class=\"code\" name=\"code\" inputmode=\"numeric\" maxlength=\"7\" aria-label=\"{note}\" value=\"{}\"><button class=\"go\">{go}</button></form>",
            if problem.is_empty() { note } else { problem }, if r.post { String::new() } else { code }))
    }

    /// How to make the shortcut: an Apple Watch has no browser of its own.
    fn watch_apple(&self, r: &Request, key: &str) -> Say {
        let at = format!("http://{}", r.head("host"));
        let (ask, open, health) = (esc(&format!("{at}/ask/{key}")), esc(&format!("{at}/w/{key}")), esc(&format!("{at}/health/{key}")));
        let fr = r.french();
        let steps = if fr { format!("<p><b>Ultron sur votre Apple Watch</b></p><small>Faites ceci une fois, sur l'iPhone.</small><ol>\
            <li>Ouvrez <b>Raccourcis</b>, touchez <b>+</b> et nommez-le <b>Ultron</b>.</li>\
            <li>Ajoutez <b>Dicter le texte</b>.</li>\
            <li>Ajoutez <b>Obtenir le contenu de l'URL</b> et collez ceci :<code>{ask}</code></li>\
            <li>Dépliez cette action. Méthode : <b>POST</b>. Corps : <b>Formulaire</b>. Ajoutez un champ texte : clé <b>say</b>, valeur <b>Texte dicté</b>.</li>\
            <li>Ajoutez <b>Énoncer le texte</b> (ou <b>Afficher le résultat</b>) avec le contenu de l'URL.</li>\
            <li>Touchez <b>ⓘ</b> et activez <b>Afficher sur l'Apple Watch</b>.</li></ol>\
            <p>Dites ensuite « Dis Siri, Ultron » à votre montre, ou touchez le raccourci.</p>\
            <small>La page peut aussi s'ouvrir sur la montre : envoyez-vous ce lien par Messages et touchez-le sur la montre.</small><code>{open}</code>\
            <p><b>Vos pas et vos calories</b></p><small>Un second raccourci, pour que votre coach les connaisse.</small><ol>\
            <li>Nouveau raccourci : nommez-le <b>Ma santé</b>.</li>\
            <li>Ajoutez <b>Rechercher des échantillons de santé</b>. Type : <b>Pas</b>. Date de début : <b>aujourd'hui</b>. Regrouper par : <b>Jour</b>.</li>\
            <li>Ajoutez la même action avec le type <b>Énergie active</b>.</li>\
            <li>Ajoutez <b>Obtenir le contenu de l'URL</b> et collez ceci :<code>{health}</code></li>\
            <li>Méthode : <b>POST</b>. Corps : <b>Formulaire</b>. Deux champs texte : <b>steps</b> avec les premiers échantillons, <b>active</b> avec les seconds.</li>\
            <li>Ajoutez <b>Afficher le résultat</b>, lancez-le et autorisez l'accès à Santé. Comparez le nombre avec l'app Santé.</li>\
            <li>Pour que ce soit automatique : onglet <b>Automatisation</b>, <b>+</b>, <b>App</b>, une app que vous ouvrez souvent, <b>Exécuter immédiatement</b>, puis ce raccourci.</li></ol>\
            <small>Un iPhone verrouillé ne donne pas vos données de santé : cela marche quand vous l'utilisez.</small>\
            <small>Ces adresses sont votre clé : ne les donnez à personne.</small><a class=\"go\" href=\"/w/{key}\">Ouvrir la page</a>") }
            else { format!("<p><b>Ultron on your Apple Watch</b></p><small>Do this once, on the iPhone.</small><ol>\
            <li>Open <b>Shortcuts</b>, tap <b>+</b> and name it <b>Ultron</b>.</li>\
            <li>Add <b>Dictate Text</b>.</li>\
            <li>Add <b>Get Contents of URL</b> and paste this:<code>{ask}</code></li>\
            <li>Open that action. Method: <b>POST</b>. Request Body: <b>Form</b>. Add a text field: key <b>say</b>, value <b>Dictated Text</b>.</li>\
            <li>Add <b>Speak Text</b> (or <b>Show Result</b>) with Contents of URL.</li>\
            <li>Tap <b>ⓘ</b> and switch on <b>Show on Apple Watch</b>.</li></ol>\
            <p>Then say \"Hey Siri, Ultron\" to your watch, or tap the shortcut.</p>\
            <small>The page can open on the watch too: send yourself this link with Messages and tap it on the watch.</small><code>{open}</code>\
            <p><b>Your steps and calories</b></p><small>A second shortcut, so that your coach knows them.</small><ol>\
            <li>New shortcut: name it <b>My health</b>.</li>\
            <li>Add <b>Find Health Samples</b>. Type: <b>Steps</b>. Start Date: <b>is today</b>. Group by: <b>Day</b>.</li>\
            <li>Add the same action with the type <b>Active Energy</b>.</li>\
            <li>Add <b>Get Contents of URL</b> and paste this:<code>{health}</code></li>\
            <li>Method: <b>POST</b>. Request Body: <b>Form</b>. Two text fields: <b>steps</b> with the first samples, <b>active</b> with the second.</li>\
            <li>Add <b>Show Result</b>, run it and allow it to read Health. Compare the number with the Health app.</li>\
            <li>To make it automatic: <b>Automation</b> tab, <b>+</b>, <b>App</b>, an app you open often, <b>Run Immediately</b>, then this shortcut.</li></ol>\
            <small>A locked iPhone doesn't give your health data: this works while you use it.</small>\
            <small>These addresses are your key: give them to nobody.</small><a class=\"go\" href=\"/w/{key}\">Open the page</a>") };
        page(fr, false, &steps)
    }

    // ------------------------------------------------------------------------------------------ talking

    /// false: he is still answering the last one.
    fn watch_ask(&self, text: &str) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        {
            let mut k = self.home.watch.talk.lock();
            if k.busy { return false }
            *k = Talk { asked: text.into(), after: self.store.messages_after(0, 1).last().and_then(|m| m["id"].as_i64()).unwrap_or(0), busy: true, at: now(), ..Default::default() };
        }
        let text = text.to_string();
        let spawned = std::thread::Builder::new().name("watch".into()).spawn(move || {
            struct Done(Arc<Ultron>);
            impl Drop for Done { fn drop(&mut self) { self.0.home.watch.talk.lock().busy = false } }
            let done = Done(me);
            let note = done.0.from_watch(&text);
            done.0.home.watch.talk.lock().note = note;
        });
        if spawned.is_err() { self.home.watch.talk.lock().busy = false }
        spawned.is_ok()
    }
    /// Like a message from the phone. What he says beside the chat, if anything.
    fn from_watch(&self, text: &str) -> Option<String> {
        let bare = strip_wake(text);
        let lang = detect_lang(if bare.is_empty() { text } else { &bare });
        if self.barred() {
            return Some(t(lang, "Ultron is locked, sir. Unlock it on the laptop with your PIN.", "Ultron est verrouillé, monsieur. Déverrouillez-le sur l'ordinateur avec votre code PIN.").into());
        }
        self.store.log("phone", &format!("From your watch: {}", text.chars().take(48).collect::<String>()));
        let r = crate::ultron::as_asked_from(crate::ultron::WATCH, || self.send_message(text, "watch"));
        (r["ok"] != true).then(|| t(lang, "I can't answer now, sir.", "Je ne peux pas répondre maintenant, monsieur.").into())
    }
    fn watch_pending(&self) -> bool {
        let k = self.home.watch.talk.lock();
        k.busy || (k.working.load(Ordering::SeqCst) > 0 && now() - k.at < SHORT_WORK)
    }
    /// true: everything is answered.
    fn watch_wait(&self, most: Duration) -> bool {
        let end = Instant::now() + most;
        while self.watch_pending() {
            if Instant::now() > end { return false }
            std::thread::sleep(Duration::from_millis(40));
        }
        true
    }
    /// All he said since the question.
    fn watch_answers(&self) -> Vec<String> {
        let (after, note) = { let k = self.home.watch.talk.lock(); if k.asked.is_empty() { return vec![] } (k.after, k.note.clone()) };
        let said = self.store.messages_after(after, 30);
        said.iter().filter(|m| m["role"] == "ultron").filter_map(|m| m["text"].as_str().map(String::from)).chain(note).collect()
    }

    fn watch_page(&self, fr: bool, key: &str) -> Say {
        let waiting = self.watch_pending();
        let (barred, asked) = (self.barred(), self.home.watch.talk.lock().asked.clone());
        let mut b = String::new();
        if barred {
            b = format!("<p class=\"he\">{}</p>", if fr { "Ultron est verrouillé. Déverrouillez-le sur l'ordinateur." } else { "Ultron is locked. Unlock it on the laptop." });
        } else if asked.is_empty() {
            b = format!("<p class=\"he\">{}</p>", if fr { "À votre service, monsieur." } else { "At your service, sir." });
        } else {
            b += &format!("<p class=\"you\">{}</p>", esc(&asked));
            for a in self.watch_answers() { b += &format!("<p class=\"he\">{}</p>", esc(&a)) }
            if waiting { b += &format!("<small>{}</small>", if fr { "Je réfléchis…" } else { "Thinking…" }) }
        }
        if !barred && !waiting {
            let timers: Vec<(String, f64)> = self.live.lock().timers.values().map(|t| (t.label.clone(), t.end)).collect();
            for (label, end) in timers {
                let at = chrono::DateTime::from_timestamp(end as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
                b += &format!("<small>⏱ {} · {at}</small>", esc(&label));
            }
            if let Some(l) = self.coach_line(if fr { "fr" } else { "en" }) { b += &format!("<small>{}</small>", esc(&l)) }
            let lights = self.home.devices().iter().any(|d| d.kind == "light");
            let buttons: String = quick(fr, lights, self.phone.connected()).iter().map(|(name, says)| format!("<button name=\"say\" value=\"{}\">{}</button>", esc(says), esc(name))).collect();
            let (hint, go) = if fr { ("Parlez ou écrivez", "Demander") } else { ("Speak or type", "Ask") };
            b += &format!("<form method=\"post\" action=\"/w/{key}\" autocomplete=\"off\"><input name=\"text\" maxlength=\"600\" placeholder=\"{hint}\" aria-label=\"{hint}\"><button class=\"go\">{go}</button><div class=\"quick\">{buttons}</div></form>");
        }
        page(fr, waiting, &b)
    }

    // ------------------------------------------------------------------------------------------ the Home window

    pub(super) fn watch_call(&self, method: &str, id: &str) -> Option<Value> {
        let d = &self.home.watch;
        let r = match method {
            "home_watch_code" => match link::new_code() {
                Ok(code) => { *d.code.lock() = Some(Code { code, until: now() + CODE_LASTS, tries: 0 }); ok() }
                Err(_) => err("failed"),
            },
            "home_watch_stop" => { *d.code.lock() = None; ok() }
            "home_watch_forget" => { self.home.change(|s| s.watches.retain(|w| w.id != id)); ok() }
            _ => return None,
        };
        self.watch_door();
        Some(r)
    }
    pub(super) fn watch_view(&self) -> Value {
        let list: Vec<Value> = self.watches().iter().map(|w| json!({"id": w.id, "name": w.name})).collect();
        let port = self.watch_port();
        let code = self.watch_code_now().filter(|_| port != 0).map(|(code, left)| {
            let at = my_address().map(|ip| format!("{ip}:{port}"));
            json!({"code": code, "left": left.round(), "at": at, "qr": at.as_ref().map(|a| qr(&format!("http://{a}/?code={code}")))})
        });
        json!({"list": list, "code": code})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(kind: &str, body: &str) -> Request {
        Request { post: true, head: [("content-type", kind), ("host", "192.168.1.20:48652")].map(|(k, v)| (k.into(), v.into())).into(), body: body.into(), ..Default::default() }
    }

    #[test]
    fn every_way_to_send_words() {
        for (kind, body) in [("application/x-www-form-urlencoded", "say=quel+temps+fait-il+%C3%A0+F%C3%A8s+%3F"), ("application/json", r#"{"say": "quel temps fait-il à Fès ?"}"#),
            ("multipart/form-data; boundary=\"X1\"", "--X1\r\nContent-Disposition: form-data; name=\"say\"\r\n\r\nquel temps fait-il à Fès ?\r\n--X1--\r\n"), ("text/plain", "quel temps fait-il à Fès ?")] {
            assert_eq!(sent(kind, body).field("say"), "quel temps fait-il à Fès ?", "{kind}");
        }
        let r = Request { query: "say=next%20song".into(), ..Default::default() };
        assert_eq!((r.field("say").as_str(), r.field("code").as_str()), ("next song", ""));
    }

    #[test]
    fn only_called_directly() {
        let ask = |host: &str, origin: &str| Request { head: [("host".to_string(), host.to_string()), ("origin".into(), origin.into())].into(), ..Default::default() }.honest();
        assert!(ask("192.168.1.20:48652", "") && ask("192.168.1.20:48652", "http://192.168.1.20:48652") && ask("laptop.local:48652", "") && ask("127.0.0.1:1", "null"));
        assert!(!ask("evil.example:48652", "") && !ask("192.168.1.20:48652", "http://evil.example") && !ask("8.8.8.8", "") && !ask("", ""));
    }

    #[test]
    fn the_address_as_a_picture() {
        let v = qr("http://192.168.1.20:48652/?code=482913");
        let (n, d) = (v["n"].as_i64().unwrap(), v["d"].as_str().unwrap());
        assert!((21..=41).contains(&n) && d.starts_with("M0 0h1v1h-1z"), "{n}");
        println!("{v}");
    }
}
