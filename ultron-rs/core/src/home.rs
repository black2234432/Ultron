//! The whole home: the owner's PCs linked together, and the devices around them. (A part of `Ultron`, see ultron.rs.)
//! - Linked PCs (link.rs): found on the home network, linked once with a code, then they share memories, reminders,
//!   objectives and devices (sync.rs), lend each other their power, repeat an announcement, and only the nearest answers "Ultron".
//! - Home devices (devices.rs): seen on the network, used only once the owner allowed them.
//!
//! Off until the owner turns it on, and then only the home network is used: nothing goes to the internet.
use super::*;
use crate::brain::{Gen, Helper, Msg, STUDY};
use crate::devices::{self, Choice, Device, Do, LanHttp, Seen, State};
use crate::link::{self, Keys, Line, LONGEST, PORT};
use crate::sync::{self, Row};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize};
use std::sync::mpsc;
use std::time::Duration;

#[path = "watch.rs"]
pub(super) mod watch;

const SERVICE: &str = "_ultron-home._tcp.local.";
/// How often linked PCs say hello, and how long without one until a PC counts as off (seconds).
const HELLO: f64 = 5.0;
const AWAY: f64 = 16.0;
/// A code is good for this long, and for this many tries.
const CODE_LASTS: f64 = 300.0;
const TRIES: u32 = 5;
/// On a PC with less memory than this (GB), the brain sleeps while another PC thinks for it.
const SMALL: f64 = 12.0;

/// A linked PC, kept in secrets\home.json.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Peer {
    id: String,
    name: String,
    key: String,
    addr: String,
}
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    private: String,
    #[serde(default)]
    public: String,
    #[serde(default)]
    pcs: Vec<Peer>,
    #[serde(default)]
    devices: Vec<Device>,
    #[serde(default)]
    watches: Vec<watch::Watch>,
}

/// What a linked PC says about itself.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Info {
    name: String,
    /// off | little | full
    lend: String,
    ready: bool,
    cores: usize,
    /// it shares its memories, and one of its AIs is on the internet
    share: bool,
    cloud: bool,
    digest: String,
    /// its owner is playing on it: it isn't asked for anything
    gaming: bool,
    /// its brain sleeps only because another PC thinks for it, and comes back when that one stops
    resting: bool,
    /// it can turn speech into words
    ears: bool,
}

/// This part of a PC's cores, one at least.
fn some_of(cores: usize, part: usize) -> usize {
    (cores / part).max(1)
}

struct Code {
    code: String,
    until: f64,
    tries: u32,
}

#[derive(Default)]
pub struct Home {
    file: PathBuf,
    saved: Mutex<Saved>,
    /// linked PCs that answered: when, and what they said
    live: Mutex<HashMap<String, (f64, Info)>>,
    /// other Ultrons on the network: name, address
    near: Mutex<HashMap<String, (String, SocketAddr)>>,
    /// home devices on the network, by the name of their service
    seen: Mutex<BTreeMap<String, Seen>>,
    states: Mutex<HashMap<String, State>>,
    code: Mutex<Option<Code>>,
    http: RwLock<Option<Arc<dyn Http>>>,
    /// counts starts and stops: work that began before the last one ends
    turn: AtomicU64,
    port: AtomicU16,
    lines: AtomicUsize,
    problem: Mutex<Option<String>>,
    /// when the Home window last asked for its data
    looked: Mutex<f64>,
    /// "Ultron" heard here: when, how loud
    heard: Mutex<(f64, f64)>,
    /// every linked PC was called once since the start
    met: AtomicBool,
    resting: AtomicBool,
    steady: Mutex<Option<f64>>,
    syncing: Mutex<()>,
    /// the page for the owner's watches
    watch: watch::Door,
}

impl Home {
    pub fn new(root: &Path) -> Self {
        let file = root.join("secrets").join("home.json");
        let saved = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, saved: Mutex::new(saved), ..Default::default() }
    }
    fn save(&self, s: &Saved) {
        if let Some(d) = self.file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.file.with_extension("tmp");
        if serde_json::to_vec_pretty(s).ok().and_then(|b| std::fs::write(&tmp, b).ok()).is_none() || std::fs::rename(&tmp, &self.file).is_err() {
            eprintln!("[home] couldn't save {}", self.file.display());
        }
    }
    fn change<T>(&self, f: impl FnOnce(&mut Saved) -> T) -> T {
        let mut s = self.saved.lock();
        let r = f(&mut s);
        self.save(&s);
        r
    }
    /// This PC's key, made the first time it is needed.
    fn keys(&self) -> anyhow::Result<Keys> {
        let mut s = self.saved.lock();
        if s.private.is_empty() {
            let k = Keys::new()?;
            (s.private, s.public) = (link::b64(&k.private), link::b64(&k.public));
            self.save(&s);
        }
        Ok(Keys { private: link::unb64(&s.private), public: link::unb64(&s.public) })
    }
    fn my_id(&self) -> String {
        link::id_of(&link::unb64(&self.saved.lock().public))
    }
    fn peers(&self) -> Vec<Peer> {
        self.saved.lock().pcs.clone()
    }
    fn devices(&self) -> Vec<Device> {
        self.saved.lock().devices.clone()
    }
    fn http(&self) -> Arc<dyn Http> {
        self.http.read().clone().unwrap_or_else(|| Arc::new(LanHttp))
    }
    /// What this linked PC said, if it is on.
    fn info(&self, id: &str) -> Option<Info> {
        self.live.lock().get(id).filter(|l| now() - l.0 < AWAY).map(|l| l.1.clone())
    }
    /// Asks a linked PC something, wherever it is on the network now.
    fn ask(&self, p: &Peer, q: &Value) -> anyhow::Result<Value> {
        let keys = self.keys()?;
        let near = self.near.lock().get(&p.id).map(|n| n.1);
        let mut at: Vec<SocketAddr> = near.into_iter().chain(p.addr.parse().ok()).collect();
        at.dedup();
        let mut why = anyhow::anyhow!("not on the network");
        for a in at {
            match Line::call(a, &keys, Some(&link::unb64(&p.key))) {
                Ok(mut line) => {
                    line.room = LONGEST;
                    line.send(q)?;
                    let r = line.hear()?;
                    if p.addr != a.to_string() {
                        self.change(|s| if let Some(x) = s.pcs.iter_mut().find(|x| x.id == p.id) { x.addr = a.to_string() });
                    }
                    return match r["error"].as_str() { Some(e) => Err(anyhow::anyhow!("{e}")), None => Ok(r) };
                }
                Err(e) => why = e,
            }
        }
        Err(why)
    }
}

fn pc_name() -> String {
    sysinfo::System::host_name().into_iter().find(|n| !n.trim().is_empty()).unwrap_or_else(|| "PC".into()).chars().take(40).collect()
}
/// A name another PC or device gave itself, made harmless for a sentence.
fn clean(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    if n.trim().is_empty() { "PC".into() } else { n.trim().into() }
}
fn devices_json(d: &[Device]) -> Vec<Value> {
    d.iter().map(|d| json!(d)).collect()
}

/// The other PCs, as the brain sees them (brain.rs).
struct Others(Weak<Ultron>);
impl Helper for Others {
    fn there(&self) -> bool {
        self.0.upgrade().is_some_and(|u| !u.home_thinkers().is_empty())
    }
    fn free(&self) -> bool {
        self.0.upgrade().is_none_or(|u| u.game_room())
    }
    fn think(&self, messages: &[Msg], gen: &Gen, code: bool) -> anyhow::Result<(String, String)> {
        let u = self.0.upgrade().ok_or_else(|| anyhow::anyhow!("closed"))?;
        let mut why = anyhow::anyhow!("no other PC");
        for p in u.home_thinkers() {
            match u.home_think_on(&p, messages, gen, code) {
                Ok(text) => return Ok((text, p.name)),
                Err(e) if e.to_string().contains(crate::brain::TOO_LONG) => return Err(e),
                Err(e) => {
                    // it was switched off a moment ago: don't wait for it again (it says hello when it is back)
                    if e.to_string() != "busy" { u.home.live.lock().remove(&p.id); }
                    why = e;
                }
            }
        }
        Err(why)
    }
}

impl Ultron {
    /// Tests put fake devices here.
    pub fn set_home_http(&self, h: Arc<dyn Http>) {
        *self.home.http.write() = Some(h);
    }
    pub fn home_port(&self) -> u16 {
        self.home.port.load(Ordering::SeqCst)
    }
    fn home_on(&self) -> bool {
        self.prefs.get_bool("home_on")
    }

    // ------------------------------------------------------------------ on and off

    /// After a change in the settings, and at the start.
    pub fn home_changed(&self) {
        let running = self.home_port() != 0;
        match (self.home_on(), running) {
            (true, false) => if let Err(e) = self.home_start() {
                eprintln!("[home] {e:#}");
                *self.home.problem.lock() = Some(format!("{e:#}"));
            },
            (false, true) => self.home_stop(),
            _ => {}
        }
    }

    fn home_start(&self) -> anyhow::Result<()> {
        let h = &self.home;
        let keys = h.keys()?;
        let door = TcpListener::bind(("0.0.0.0", PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
        let port = door.local_addr()?.port();
        let turn = h.turn.fetch_add(1, Ordering::SeqCst) + 1;
        h.port.store(port, Ordering::SeqCst);
        h.met.store(false, Ordering::SeqCst);
        *h.problem.lock() = None;
        self.brain.set_helper(Arc::new(Others(self.me.clone())));
        let w = self.me.clone();
        self.listener.set_away(Arc::new(move |audio| w.upgrade().filter(|u| u.playing())?.home_hear(audio)));
        let still = move |w: &Weak<Ultron>| w.upgrade().filter(|u| u.home.turn.load(Ordering::SeqCst) == turn);

        // the door the other PCs knock on
        let w = self.me.clone();
        std::thread::Builder::new().name("home-door".into()).spawn(move || for tcp in door.incoming() {
            let Some(u) = still(&w) else { return };
            let Ok(tcp) = tcp else { std::thread::sleep(Duration::from_millis(200)); continue };
            if u.home.lines.fetch_add(1, Ordering::SeqCst) >= 24 {
                u.home.lines.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let u2 = u.clone();
            if std::thread::Builder::new().name("home-line".into()).spawn(move || {
                let _ = u2.home_serve(tcp);
                u2.home.lines.fetch_sub(1, Ordering::SeqCst);
            }).is_err() {
                u.home.lines.fetch_sub(1, Ordering::SeqCst);
            }
        })?;

        // hello to the linked PCs, and the devices' states while the window is open
        let w = self.me.clone();
        std::thread::Builder::new().name("home".into()).spawn(move || {
            let (mut hello, mut look) = (0.0, 0.0);
            while let Some(u) = still(&w) {
                if now() - hello >= HELLO {
                    hello = now();
                    u.home_hello();
                }
                u.watch_door();
                if now() - *u.home.looked.lock() < 5.0 && now() - look > 4.0 {
                    look = now();
                    u.home_states();
                }
                drop(u);
                std::thread::sleep(Duration::from_millis(500));
            }
        })?;

        // finding PCs and devices. Without it (a network that blocks it), an address can still be typed.
        let w = self.me.clone();
        let id = keys.id();
        std::thread::Builder::new().name("home-look".into()).spawn(move || {
            let run = || -> Result<(), mdns_sd::Error> {
                let d = ServiceDaemon::new()?;
                let me = ServiceInfo::new(SERVICE, &id, &format!("ultron-{id}.local."), "", port, &[("name", pc_name().as_str())][..])?.enable_addr_auto();
                d.register(me)?;
                let mut found = vec![(SERVICE, d.browse(SERVICE)?)];
                for l in devices::LOOK_FOR {
                    found.push((l.0, d.browse(l.0)?));
                }
                while let Some(u) = still(&w) {
                    for (service, rx) in &found {
                        while let Ok(ev) = rx.try_recv() {
                            u.home_found(service, ev, &id);
                        }
                    }
                    drop(u);
                    std::thread::sleep(Duration::from_millis(500));
                }
                d.shutdown().map(|_| ())
            };
            if let Err(e) = run() {
                eprintln!("[home] can't look around: {e}");
                if let Some(u) = still(&w) {
                    *u.home.problem.lock() = Some("look".into());
                }
            }
        })?;
        Ok(())
    }

    fn home_stop(&self) {
        let h = &self.home;
        h.turn.fetch_add(1, Ordering::SeqCst);
        let port = h.port.swap(0, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)); // wakes the door, so that it closes
        h.live.lock().clear();
        h.near.lock().clear();
        h.seen.lock().clear();
        *h.code.lock() = None;
        *h.watch.code.lock() = None;
        self.watch_door();
        self.home_rest();
    }

    fn home_found(&self, service: &str, ev: ServiceEvent, me: &str) {
        match ev {
            ServiceEvent::ServiceResolved(s) => {
                let Some(ip) = s.get_addresses_v4().into_iter().filter(|a| link::at_home(&(*a).into())).min_by_key(|a| a.is_link_local()) else { return };
                let addr = SocketAddr::from((ip, s.get_port()));
                let name = clean(&mdns_sd::instance_name_unescaped(s.get_fullname()));
                if service == SERVICE {
                    if name != me {
                        let said = clean(s.get_property_val_str("name").unwrap_or("PC"));
                        self.home.near.lock().insert(name, (said, addr));
                    }
                } else if let Some(d) = devices::seen(service, &name, &|k| s.get_property_val_str(k).map(String::from), addr) {
                    self.home_moved(&d);
                    self.home.seen.lock().insert(s.get_fullname().to_string(), d);
                }
            }
            ServiceEvent::ServiceRemoved(_, full) => {
                self.home.seen.lock().remove(&full);
                if service == SERVICE {
                    self.home.near.lock().remove(&mdns_sd::instance_name_unescaped(&full));
                }
            }
            _ => {}
        }
    }
    /// An allowed device has a new address. One that Ultron has a key for must be allowed again: the key could go to
    /// something that only pretends to be it.
    fn home_moved(&self, d: &Seen) {
        let mine = |x: &Device| x.key.is_empty() && x.id.starts_with(&format!("{}/", d.id)) && x.addr != d.addr;
        if self.home.saved.lock().devices.iter().any(mine) {
            self.home.change(|s| for x in s.devices.iter_mut().filter(|x| mine(x)) { x.addr = d.addr.clone() });
        }
    }

    // ------------------------------------------------------------------ between linked PCs

    fn home_info(&self, rows: Option<&[Row]>) -> Info {
        let share = self.prefs.get_bool("home_sync");
        let digest = match rows {
            _ if !share => String::new(),
            Some(r) => sync::digest(r),
            None => sync::digest(&self.home_rows()),
        };
        Info { name: pc_name(), lend: self.home_lend(), ready: self.brain.can(), cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
               share, cloud: self.brain.next_cloud().is_some(), digest, gaming: self.playing(), resting: self.home.resting.load(Ordering::SeqCst), ears: self.listener.status() == "ready" }
    }
    fn home_lend(&self) -> String {
        self.prefs.get_str("home_lend").unwrap_or_else(|| "off".into())
    }
    fn home_rows(&self) -> Vec<Row> {
        let s = self.home.saved.lock();
        self.store.shared(&link::id_of(&link::unb64(&s.public)), &devices_json(&s.devices))
    }
    fn home_take(&self, rows: &[Row]) -> usize {
        let mut s = self.home.saved.lock();
        let (n, moved) = self.store.take(&link::id_of(&link::unb64(&s.public)), &devices_json(&s.devices), rows);
        if !moved.is_empty() {
            for (uid, d) in moved {
                s.devices.retain(|x| sync::device_uid(&x.id) != uid);
                if let Some(d) = d.and_then(|d| serde_json::from_value(d).ok()) { s.devices.push(d) }
            }
            self.home.save(&s);
        }
        n
    }
    /// May this PC get the owner's memories? Only if both share, and never from a PC that keeps everything at home to one
    /// that asks an AI on the internet.
    fn home_shares(&self, them: &Info) -> bool {
        self.prefs.get_bool("home_sync") && them.share && (!them.cloud || self.brain.next_cloud().is_some())
    }

    pub(super) fn home_hello(&self) {
        let peers = self.home.peers();
        if !peers.is_empty() {
            let me = self.home_info(None);
            let mut q = json!(me);
            q["do"] = json!("hello");
            std::thread::scope(|s| for p in &peers {
                let (q, me) = (&q, &me);
                s.spawn(move || if let Ok(r) = self.home.ask(p, q) {
                    let them: Info = serde_json::from_value(r).unwrap_or_default();
                    self.home_heard_from(p, &them);
                    if them.digest != me.digest && self.home_shares(&them) {
                        self.home_sync_with(p);
                    }
                });
            });
        }
        self.home.met.store(true, Ordering::SeqCst);
        self.home_rest();
    }
    fn home_heard_from(&self, p: &Peer, them: &Info) {
        self.home.live.lock().insert(p.id.clone(), (now(), them.clone()));
        let name = clean(&them.name);
        if name != p.name {
            self.home.change(|s| if let Some(x) = s.pcs.iter_mut().find(|x| x.id == p.id) { x.name = name });
        }
    }
    fn home_sync_with(&self, p: &Peer) {
        let Some(_one) = self.home.syncing.try_lock() else { return };
        match self.home.ask(p, &json!({"do": "sync", "rows": self.home_rows()})) {
            Ok(r) => {
                let n = self.home_take(&serde_json::from_value::<Vec<Row>>(r["rows"].clone()).unwrap_or_default());
                if n > 0 { println!("[home] {n} things from {}", p.name) }
            }
            Err(e) => println!("[home] sharing with {}: {e:#}", p.name),
        }
    }

    /// Another PC knocked.
    fn home_serve(&self, tcp: TcpStream) -> anyhow::Result<()> {
        let from = tcp.peer_addr()?;
        let mut line = Line::answer(tcp, &self.home.keys()?)?;
        let key = link::b64(&line.peer);
        let peer = self.home.peers().into_iter().find(|p| p.key == key);
        if peer.is_some() {
            line.room = LONGEST;
        }
        let q = line.hear()?;
        if q["do"] == "pair" {
            return self.home_paired(&mut line, &q, from);
        }
        let Some(p) = peer else { return line.send(&json!({"error": "not_linked"})) };
        let answer = match q["do"].as_str().unwrap_or("") {
            "hello" => {
                self.home_heard_from(&p, &serde_json::from_value(q).unwrap_or_default());
                json!(self.home_info(None))
            }
            "sync" => if self.home.info(&p.id).is_some_and(|i| self.home_shares(&i)) {
                self.home_take(&serde_json::from_value::<Vec<Row>>(q["rows"].clone()).unwrap_or_default());
                json!({"rows": self.home_rows()})
            } else { json!({"error": "not_shared"}) },
            "think" => return self.home_lend_out(&mut line, &q, &p),
            "hear" => return self.home_listen(&mut line, &q),
            "announce" => {
                let text: String = q["text"].as_str().unwrap_or("").chars().take(300).collect();
                self.home_announced(&text, if q["lang"] == "fr" { "fr" } else { "en" });
                json!({"ok": true})
            }
            "heard" => {
                let (at, level) = *self.home.heard.lock();
                json!({"level": if now() - at < 2.5 { level } else { 0.0 }})
            }
            "bye" => {
                self.home_drop(&p.id);
                self.store.add_message("ultron", &format!("{} is no longer linked to this PC, sir.", p.name), "system", Some("home"), "en");
                json!({"ok": true})
            }
            _ => json!({"error": "unknown"}),
        };
        line.send(&answer)
    }

    /// This PC shows a code, and another one says it knows it.
    fn home_paired(&self, line: &mut Line, q: &Value, from: SocketAddr) -> anyhow::Result<()> {
        // a try counts before anything is answered
        let code = {
            let mut c = self.home.code.lock();
            match c.as_mut() {
                Some(x) if now() < x.until && x.tries < TRIES => { x.tries += 1; Some(x.code.clone()) }
                _ => { *c = None; None }
            }
        };
        let Some(code) = code else { return line.send(&json!({"error": "no_code"})) };
        let name = line.paired(q, &code, &pc_name())?;
        *self.home.code.lock() = None;
        self.home_linked(&line.peer.clone(), &name, None);
        println!("[home] linked with {name} at {from}");
        Ok(())
    }
    fn home_linked(&self, key: &[u8], name: &str, addr: Option<SocketAddr>) {
        let (id, name) = (link::id_of(key), clean(name));
        self.home.change(|s| {
            s.pcs.retain(|p| p.id != id);
            s.pcs.push(Peer { id, name: name.clone(), key: link::b64(key), addr: addr.map(|a| a.to_string()).unwrap_or_default() });
        });
        self.store.log("system", &format!("Linked with {name}"));
        self.store.add_message("ultron", &format!("{name} is linked to this PC now, sir."), "system", Some("home"), "en");
    }
    fn home_drop(&self, id: &str) {
        self.home.change(|s| s.pcs.retain(|p| p.id != id));
        self.home.live.lock().remove(id);
    }

    // ------------------------------------------------------------------ lending power

    /// The linked PCs that can answer a question now, the best first. A PC that lends everything thinks for this one when
    /// the owner chose so; one that lends a little only if this one can't, or while the owner plays here.
    fn home_thinkers(&self) -> Vec<Peer> {
        if !self.prefs.get_bool("home_think") || self.home_port() == 0 {
            return vec![];
        }
        let here = self.brain.can() && !self.playing();
        let mut v: Vec<(bool, usize, Peer)> = self.home.peers().into_iter().filter_map(|p| {
            let i = self.home.info(&p.id).filter(|i| i.ready && !i.gaming && (i.lend == "full" || i.lend == "little" && !here))?;
            Some((i.lend == "full", i.cores, p))
        }).collect();
        v.sort_by_key(|(full, cores, _)| std::cmp::Reverse((*full, *cores)));
        v.into_iter().map(|x| x.2).collect()
    }
    /// The linked PCs that take a part of the studying (teacher.rs).
    pub(super) fn home_students(&self) -> Vec<Peer> {
        self.home.peers().into_iter().filter(|p| self.prefs.get_bool("home_think") && self.home.info(&p.id).is_some_and(|i| i.ready && !i.gaming && ["little", "full"].contains(&i.lend.as_str()))).collect()
    }
    /// The linked PC that takes Ultron's work while the owner plays on this one: its name, and how many of its cores it gives.
    /// It may still be waking up.
    pub(super) fn home_partner(&self) -> Option<(String, usize)> {
        if !self.prefs.get_bool("home_think") || self.home_port() == 0 { return None }
        let all = self.home.peers().into_iter().filter_map(|p| Some((self.home.info(&p.id)?, p.name)));
        all.filter(|(i, _)| !i.gaming && (i.ready || i.resting) && ["little", "full"].contains(&i.lend.as_str()))
            .map(|(i, name)| (i.ready, if i.lend == "full" { i.cores } else { some_of(i.cores, 2) }, name))
            .max_by_key(|x| (x.0, x.1)).map(|x| (x.2, x.1))
    }
    /// Are there linked PCs that weren't asked yet since the start?
    pub(super) fn home_unmet(&self) -> bool {
        self.home_port() != 0 && !self.home.met.load(Ordering::SeqCst) && !self.home.peers().is_empty()
    }
    /// What was said, understood by another PC. The sound goes there encrypted and isn't kept.
    fn home_hear(&self, audio: &[f32]) -> Option<(String, String)> {
        let sound: Vec<u8> = audio.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
        let q = json!({"do": "hear", "sound": link::b64(&sound)});
        self.home_thinkers().into_iter().filter(|p| self.home.info(&p.id).is_some_and(|i| i.ears)).find_map(|p| {
            let r = self.home.ask(&p, &q).map_err(|e| println!("[home] {} didn't listen: {e:#}", p.name)).ok()?;
            Some((r["text"].as_str()?.into(), r["lang"].as_str()?.into()))
        })
    }
    /// Another PC, busy with a game, asks what was said to it.
    fn home_listen(&self, line: &mut Line, q: &Value) -> anyhow::Result<()> {
        let no = if !["little", "full"].contains(&self.home_lend().as_str()) { "not_lent" } else if self.playing() || self.listener.status() != "ready" { "busy" } else { "" };
        if !no.is_empty() { return line.send(&json!({"error": no})) }
        // (a minute at most)
        let audio: Vec<f32> = link::unb64(q["sound"].as_str().unwrap_or("")).chunks_exact(2).take(60 * 16000).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).collect();
        let ears = self.listener.clone();
        self.home_work(line, "home-hear", move || match ears.transcribe(&audio) {
            (text, Some(lang)) => json!({"text": text, "lang": lang}),
            _ => json!({"error": "busy"}),
        })
    }
    /// One page of the owner's studies, on that PC. None: not now.
    pub(super) fn home_study_on(&self, p: &Peer, messages: &[Msg]) -> Option<String> {
        self.home_think_on(p, messages, &STUDY, false).ok().filter(|t| !t.trim().is_empty())
    }
    fn home_think_on(&self, p: &Peer, messages: &[Msg], gen: &Gen, code: bool) -> anyhow::Result<String> {
        let m: Vec<Value> = messages.iter().map(|m| json!([m.role, m.content])).collect();
        let r = self.home.ask(p, &json!({"do": "think", "messages": m, "code": code, "max": gen.max_tokens, "heat": gen.temperature, "top": gen.top_p, "repeat": gen.repeat_penalty, "later": gen.background}))?;
        r["text"].as_str().map(String::from).ok_or_else(|| anyhow::anyhow!("no answer"))
    }

    /// Another PC asks this one to think. Only its brain is lent: no memories, files or orders are involved.
    fn home_lend_out(&self, line: &mut Line, q: &Value, p: &Peer) -> anyhow::Result<()> {
        let lend = self.home_lend();
        if lend != "little" && lend != "full" {
            return line.send(&json!({"error": "not_lent"}));
        }
        if self.playing() {
            return line.send(&json!({"error": "busy"}));
        }
        let messages: Vec<Msg> = q["messages"].as_array().into_iter().flatten().map(|m| Msg {
            role: match m[0].as_str() { Some("system") => "system", Some("assistant") => "assistant", _ => "user" }, content: m[1].as_str().unwrap_or("").into() }).collect();
        let little = lend == "little";
        let num = |k: &str, or: f64, lo: f64, hi: f64| q[k].as_f64().unwrap_or(or).clamp(lo, hi) as f32;
        // a little: a quarter of the processor, and at once out of the way when somebody asks something here. Half of it for a
        // PC that needs its own for a game, unless somebody works on this one.
        let gaming = self.home.info(&p.id).is_some_and(|i| i.gaming) && !crate::calm::working();
        let threads = if little { some_of(std::thread::available_parallelism().map_or(1, |n| n.get()), if gaming { 2 } else { 4 }) } else { 0 };
        let gen = Gen { max_tokens: q["max"].as_u64().unwrap_or(200).min(1500) as u32, temperature: num("heat", 0.6, 0.0, 2.0), top_p: num("top", 0.9, 0.05, 1.0),
                        repeat_penalty: num("repeat", 1.1, 0.5, 2.0), background: little || q["later"] == true, threads };
        let coder = if q["code"] == true { self.home_coder() } else { None };
        let brain = self.brain.clone();
        self.home_work(line, "home-think", move || match brain.lend(&messages, &gen, coder.as_deref()) { Ok(text) => json!({"text": text}), Err(e) => json!({"error": e}) })
    }
    /// Something that takes a while, for another PC: it is told again and again that the work goes on.
    fn home_work(&self, line: &mut Line, name: &str, work: impl FnOnce() -> Value + Send + 'static) -> anyhow::Result<()> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new().name(name.into()).spawn(move || { let _ = tx.send(work()); })?;
        loop {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(answer) => return line.send(&answer),
                Err(mpsc::RecvTimeoutError::Timeout) => line.alive()?,
                Err(_) => return line.send(&json!({"error": "it stopped by itself"})),
            }
        }
    }

    /// On a small PC the brain leaves the memory while another PC thinks for it, and comes back when that one goes.
    fn home_rest(&self) {
        let h = &self.home;
        let full = self.home_thinkers().iter().any(|p| h.info(&p.id).is_some_and(|i| i.lend == "full"));
        let since = { let mut s = h.steady.lock(); *s = if full { s.or(Some(now())) } else { None }; *s };
        if full {
            let small = self.specs["pc"]["ram_gb"].as_f64().is_some_and(|gb| gb < SMALL);
            if small && since.is_some_and(|t| now() - t > 60.0) && !self.brain.coding() && self.brain.rest() {
                h.resting.store(true, Ordering::SeqCst);
                println!("[home] the brain of this PC sleeps: another PC thinks for it");
            }
        } else if !self.playing() && h.resting.swap(false, Ordering::SeqCst) {
            let brain = self.brain.clone();
            std::thread::Builder::new().name("brain-load".into()).spawn(move || brain.wake()).ok();
        }
    }

    // ------------------------------------------------------------------ one house

    /// Reminders: they ring on the PC where they were made, and on the others only if that one is off.
    pub(super) fn home_rings_elsewhere(&self, r: &Value) -> bool {
        if self.home_port() == 0 || !self.prefs.get_bool("home_sync") {
            return false;
        }
        let uid = sync::reminder_uid(r["text"].as_str().unwrap_or(""), r["due"].as_f64().unwrap_or(0.0));
        self.store.made_on(&uid).is_some_and(|id| id != self.home.my_id() && self.home.info(&id).is_some_and(|i| self.home_shares(&i)))
    }
    /// Just started, and the linked PCs weren't asked yet: a reminder may have rung there meanwhile.
    pub(super) fn home_settling(&self) -> bool {
        self.home_on() && !self.home.met.load(Ordering::SeqCst) && self.born.elapsed().as_secs() < 20 && !self.home.saved.lock().pcs.is_empty()
    }

    /// Several PCs heard "Ultron": the one that heard it loudest answers.
    pub(super) fn home_mine(&self, audio: &[f32]) -> bool {
        let level = (audio.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / audio.len().max(1) as f64).sqrt();
        self.home_loudest(level)
    }
    fn home_loudest(&self, level: f64) -> bool {
        let others: Vec<Peer> = if self.home_port() == 0 { vec![] } else { self.home.peers().into_iter().filter(|p| self.home.info(&p.id).is_some()).collect() };
        *self.home.heard.lock() = (now(), level);
        let Some(me) = self.me.upgrade().filter(|_| !others.is_empty()) else { return true };
        std::thread::sleep(Duration::from_millis(250)); // the others are still hearing the end of it
        let (tx, rx) = mpsc::channel();
        let my_id = self.home.my_id();
        for p in others {
            let (me, tx) = (me.clone(), tx.clone());
            std::thread::spawn(move || { let _ = tx.send((me.home.ask(&p, &json!({"do": "heard"})).ok().and_then(|r| r["level"].as_f64()).unwrap_or(0.0), p.id)); });
        }
        drop(tx);
        let end = std::time::Instant::now() + Duration::from_millis(600);
        while let Ok((theirs, id)) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            if theirs > level || theirs == level && id > my_id {
                return false;
            }
        }
        true
    }

    fn home_announced(&self, text: &str, lang: &str) {
        self.store.add_message("ultron", text, "system", Some("announcement"), lang);
        self.push_event(json!({"type": "announce", "text": text, "lang": lang}));
    }
    /// "Announce that dinner is ready": every linked PC says it.
    fn home_announce(&self, text: &str, lang: &'static str) -> String {
        let on: Vec<Peer> = self.home.peers().into_iter().filter(|p| self.home.info(&p.id).is_some()).collect();
        let q = json!({"do": "announce", "text": text, "lang": lang});
        let said = std::thread::scope(|s| {
            let t: Vec<_> = on.iter().map(|p| { let q = &q; s.spawn(move || self.home.ask(p, q).is_ok()) }).collect();
            t.into_iter().map(|t| t.join().unwrap_or(false)).filter(|ok| *ok).count()
        });
        match said {
            0 => t(lang, "No other PC is on, sir.", "Aucun autre PC n'est allumé, monsieur.").into(),
            1 => t(lang, "Announced on the other PC, sir.", "C'est annoncé sur l'autre PC, monsieur.").into(),
            n => ts(lang, format!("Announced on {n} PCs, sir."), format!("C'est annoncé sur {n} PC, monsieur.")),
        }
    }

    // ------------------------------------------------------------------ devices

    fn home_states(&self) {
        let (http, all) = (self.home.http(), self.home.devices());
        let got: Vec<(String, State)> = std::thread::scope(|s| {
            let t: Vec<_> = all.iter().take(60).map(|d| { let http = &http; s.spawn(move || (d.id.clone(), devices::state(&**http, d).unwrap_or_default())) }).collect();
            t.into_iter().filter_map(|t| t.join().ok()).collect()
        });
        *self.home.states.lock() = got.into_iter().collect();
    }
    /// The same order to several devices at once. Those that didn't do it, and why.
    fn home_act(&self, d: &[&Device], what: &Do) -> Vec<(String, &'static str)> {
        let http = self.home.http();
        let done: Vec<Result<(), &'static str>> = std::thread::scope(|s| {
            let t: Vec<_> = d.iter().map(|d| { let http = &http; s.spawn(move || devices::act(&**http, d, what)) }).collect();
            t.into_iter().map(|t| t.join().unwrap_or(Err("refused"))).collect()
        });
        let mut st = self.home.states.lock();
        d.iter().zip(done).filter_map(|(d, r)| match r {
            Ok(()) => {
                let s = st.entry(d.id.clone()).or_default();
                s.online = true;
                match what { Do::On | Do::Color(..) => s.on = true, Do::Off => s.on = false, Do::Toggle => s.on = !s.on, Do::Level(l) => { s.on = *l > 0; s.level = Some(*l) } }
                None
            }
            Err(e) => Some((d.name.clone(), e)),
        }).collect()
    }

    /// "Turn on the living room light", "annonce que le dîner est prêt", "is the kitchen light on?"
    pub(super) fn home_reply(&self, text: &str, lang: &'static str) -> Option<(String, &'static str)> {
        static SAY: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        static LIST: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let on = self.home_on();
        if on {
            let say = SAY.get_or_init(|| regex::Regex::new(r"(?is)^\s*(?:announce|broadcast|tell (?:everyone|everybody|the (?:whole )?house)|annonce[rz]?|pr[ée]viens (?:tout le monde|la maison)|dis [àa] (?:tout le monde|toute la maison))(?: that| que? | qu['’]|\s*:)?\s*(.{2,300})$").unwrap());
            if let Some(m) = say.captures(text) {
                return Some((self.home_announce(m[1].trim(), lang), "announcement"));
            }
            let list = LIST.get_or_init(|| regex::Regex::new(r"^(?:(?:what|which) (?:home )?(?:devices|pcs|computers|lights) (?:are|do) .*(?:connected|linked|home|on|have)|(?:quels|quelles) (?:appareils|pc|ordinateurs|lampes|lumieres) .*(?:connecte|lie|allume)e?s?|(?:list|liste) (?:my |mes |les )?(?:devices|appareils))$").unwrap());
            if list.is_match(&devices::plain(text)) {
                return Some((self.home_list(lang), "home"));
            }
        }
        let all = if on { self.home.devices() } else { vec![] };
        if let Some((target, _)) = devices::question(text).filter(|_| on) {
            if let Choice::These(v) = devices::choose(&all, &target) {
                let http = self.home.http();
                let said: Vec<String> = v.iter().take(8).map(|d| match devices::state(&*http, d) {
                    None => ts(lang, format!("{} doesn't answer", d.name), format!("{} ne répond pas", d.name)),
                    Some(s) => ts(lang, format!("{} is {}", d.name, if s.on { "on" } else { "off" }), format!("{} : {}", d.name, if s.on { "allumé" } else { "éteint" })),
                }).collect();
                return Some((ts(lang, format!("{}, sir.", said.join(", ")), format!("{}, monsieur.", said.join(", "))), "home"));
            }
        }
        let (what, target) = devices::order(text)?;
        let v = match devices::choose(&all, &target) {
            Choice::Other => return None,
            Choice::These(v) => v,
            Choice::Which(v) => {
                let names: Vec<&str> = v.iter().take(6).map(|d| d.name.as_str()).collect();
                return Some((ts(lang, format!("Which one, sir: {}? You can also say \"all the lights\".", names.join(", ")),
                                format!("Laquelle, monsieur : {} ? Vous pouvez aussi dire « toutes les lumières ».", names.join(", "))), "home"));
            }
            Choice::Unknown => return Some((if all.is_empty() {
                t(lang, "No light or plug is connected to me yet, sir. Open Home, the button with the house, and allow the ones I may use.",
                  "Aucune lampe ni prise ne m'est encore connectée, monsieur. Ouvrez Home, le bouton avec la maison, et autorisez celles que je peux utiliser.").into()
            } else {
                t(lang, "I don't know a device with that name, sir. You can see and rename them in Home.", "Je ne connais pas d'appareil de ce nom, monsieur. Vous pouvez les voir et les renommer dans Home.").into()
            }, "home")),
        };
        let bad = self.home_act(&v, &what);
        let good = v.len() - bad.len();
        let blinds = v.iter().all(|d| d.kind == "blind");
        let name = if v.len() == 1 { v[0].name.clone() } else { ts(lang, format!("{good} devices"), format!("{good} appareils")) };
        let be = if v.len() == 1 { "is" } else { "are" };
        let mut said = if good == 0 { String::new() } else { match &what {
            Do::On => ts(lang, format!("{name} {be} {}, sir.", if blinds { "opening" } else { "on" }), format!("C'est {}, monsieur : {name}.", if blinds { "ouvert" } else { "allumé" })),
            Do::Off => ts(lang, format!("{name} {be} {}, sir.", if blinds { "closing" } else { "off" }), format!("C'est {}, monsieur : {name}.", if blinds { "fermé" } else { "éteint" })),
            Do::Level(l) => ts(lang, format!("{name} {be} at {l}%, sir."), format!("C'est réglé à {l} %, monsieur : {name}.")),
            Do::Color(c, _) => ts(lang, format!("{name} {be} {c} now, sir."), format!("C'est fait, monsieur : {name} en {c}.")),
            Do::Toggle => ts(lang, "Done, sir.".into(), "C'est fait, monsieur.".into()),
        }};
        if !bad.is_empty() {
            let list = |w: &[&str]| bad.iter().filter(|b| w.contains(&b.1)).map(|b| b.0.as_str()).collect::<Vec<_>>().join(", ");
            let (cant, off, lost) = (list(&["cant"]), list(&["no_answer"]), list(&["password", "refused"]));
            for (who, en, fr) in [(cant, "can't do that", "ne sait pas faire cela"), (off, "doesn't answer", "ne répond pas"), (lost, "refused the order", "a refusé l'ordre")] {
                if !who.is_empty() { said += &ts(lang, format!(" {who} {en}, sir."), format!(" {who} {fr}, monsieur.")) }
            }
        }
        self.store.log("system", &format!("Home: {}", v.iter().take(4).map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")));
        Some((said.trim().to_string(), "home"))
    }

    fn home_list(&self, lang: &str) -> String {
        let pcs: Vec<String> = self.home.peers().into_iter().filter(|p| self.home.info(&p.id).is_some()).map(|p| p.name).collect();
        let d: Vec<String> = self.home.devices().iter().take(12).map(|d| d.name.clone()).collect();
        let none = t(lang, "none", "aucun");
        let j = |v: Vec<String>| if v.is_empty() { none.into() } else { v.join(", ") };
        ts(lang, format!("Linked PCs that are on: {}. Devices I may use: {}, sir.", j(pcs.clone()), j(d.clone())), format!("PC liés et allumés : {}. Appareils que je peux utiliser : {}, monsieur.", j(pcs), j(d)))
    }

    // ------------------------------------------------------------------ the Home window

    /// The dashboard's calls (see `call` in ultron.rs). None: not one of these.
    pub(super) fn home_call(&self, method: &str, args: &[Value]) -> Option<Value> {
        let s = |i: usize| args.get(i).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let r = match method {
            "home_get" => { *self.home.looked.lock() = now(); ok() }
            _ if !self.home_on() => err("off"),
            "home_code" => match link::new_code() {
                Ok(code) => { *self.home.code.lock() = Some(Code { code, until: now() + CODE_LASTS, tries: 0 }); ok() }
                Err(_) => err("failed"),
            },
            "home_code_stop" => { *self.home.code.lock() = None; ok() }
            "home_link" => self.home_link(&s(0), &s(1)),
            "home_unlink" => {
                if let Some(p) = self.home.peers().into_iter().find(|p| p.id == s(0)) {
                    let _ = self.home.ask(&p, &json!({"do": "bye"}));
                    self.home_drop(&p.id);
                }
                ok()
            }
            "home_add" => self.home_add(&s(0)),
            "home_allow" => {
                let seen = self.home.seen.lock().values().find(|d| d.id == s(0)).cloned();
                match seen.ok_or("no_answer").and_then(|d| devices::join(&*self.home.http(), &d, &s(1)).map(|v| (d, v))) {
                    Ok((d, mut new)) => {
                        let n = new.len();
                        self.home.change(|sv| {
                            for x in new.iter_mut() {
                                // allowed again: it keeps the name the owner gave it
                                if let Some(o) = sv.devices.iter().find(|o| o.id == x.id) { x.name = o.name.clone() }
                            }
                            sv.devices.retain(|o| !o.id.starts_with(&format!("{}/", d.id)));
                            sv.devices.extend(new);
                        });
                        self.store.log("system", &format!("{} allowed", d.name));
                        json!({"ok": true, "added": n})
                    }
                    Err(e) => err(e),
                }
            }
            "home_forget" => { self.home.change(|sv| sv.devices.retain(|d| d.id != s(0))); ok() }
            "home_name" => {
                let name = s(1);
                if !name.is_empty() { self.home.change(|sv| if let Some(d) = sv.devices.iter_mut().find(|d| d.id == s(0)) { d.name = clean(&name) }) }
                ok()
            }
            "home_do" => {
                let all = self.home.devices();
                let what = match args.get(1) { Some(Value::Bool(true)) => Do::On, Some(Value::Bool(false)) => Do::Off, Some(v) => Do::Level(v.as_f64().unwrap_or(100.0).clamp(0.0, 100.0) as u8), None => Do::Toggle };
                match all.iter().find(|d| d.id == s(0)).map(|d| self.home_act(&[d], &what)) {
                    Some(bad) if bad.is_empty() => ok(),
                    Some(bad) => err(bad[0].1),
                    None => err("no_answer"),
                }
            }
            _ => self.watch_call(method, &s(0))?,
        };
        let mut r = r;
        r["home"] = self.home_view();
        Some(r)
    }

    fn home_link(&self, id: &str, code: &str) -> Value {
        let code: String = code.chars().filter(char::is_ascii_digit).collect();
        let Some((_, at)) = self.home.near.lock().get(id).cloned() else { return err("no_answer") };
        if code.len() != 6 {
            return err("wrong_code");
        }
        let run = || -> anyhow::Result<()> {
            let mut line = Line::call(at, &self.home.keys()?, None)?;
            anyhow::ensure!(link::id_of(&line.peer) == id, "no_answer");
            let name = line.pair(&code, &pc_name())?;
            self.home_linked(&line.peer.clone(), &name, Some(at));
            Ok(())
        };
        match run() {
            Ok(()) => { self.home_hello(); ok() }
            Err(e) => { let e = e.to_string(); err(if ["wrong_code", "no_code"].contains(&e.as_str()) { &e } else { "no_answer" }) }
        }
    }

    /// An address the owner typed: another Ultron, or a device.
    fn home_add(&self, text: &str) -> Value {
        let Some(a) = devices::address(text, PORT) else { return err("bad_address") };
        if let Ok(line) = self.home.keys().and_then(|k| Line::call(a, &k, None)) {
            let id = link::id_of(&line.peer);
            if id == self.home.my_id() { return err("same_pc") }
            self.home.near.lock().entry(id).or_insert((format!("PC {}", a.ip()), a));
            return ok();
        }
        let ports = if a.port() == PORT { vec![80, 8123] } else { vec![a.port()] };
        for port in ports {
            if let Some(d) = devices::probe(&*self.home.http(), (a.ip(), port).into()) {
                self.home.seen.lock().insert(format!("typed {}", d.id), d);
                return ok();
            }
        }
        err("no_answer")
    }

    /// For the state the dashboard reads every second: short.
    pub(super) fn home_state(&self) -> Value {
        let on = self.home_port() != 0;
        let pcs: Vec<Value> = if on { self.home.peers().iter().map(|p| json!({"name": p.name, "on": self.home.info(&p.id).is_some()})).collect() } else { vec![] };
        let thinker = self.home_thinkers().first().map(|p| p.name.clone());
        json!({"on": on, "pcs": pcs, "helped": self.brain.helped(), "thinker": thinker, "away": if self.playing() || self.home.resting.load(Ordering::SeqCst) { thinker.clone() } else { None }, "play": self.play_view()})
    }

    fn home_view(&self) -> Value {
        let h = &self.home;
        let first = self.home_thinkers().first().map(|p| p.id.clone());
        let peers = h.peers();
        let pcs: Vec<Value> = peers.iter().map(|p| {
            let i = h.info(&p.id);
            json!({"id": p.id, "name": p.name, "on": i.is_some(), "lend": i.as_ref().map(|i| i.lend.clone()), "ready": i.as_ref().is_some_and(|i| i.ready), "cores": i.as_ref().map(|i| i.cores),
                   "shares": i.as_ref().is_some_and(|i| self.home_shares(i)), "cloud": i.as_ref().is_some_and(|i| i.cloud), "thinks": first.as_ref() == Some(&p.id), "gaming": i.as_ref().is_some_and(|i| i.gaming)})
        }).collect();
        let near: Vec<Value> = h.near.lock().iter().filter(|(id, _)| peers.iter().all(|p| p.id != **id)).map(|(id, n)| json!({"id": id, "name": n.0})).collect();
        let (dev, st) = (h.devices(), h.states.lock().clone());
        let devices: Vec<Value> = dev.iter().map(|d| json!({"id": d.id, "name": d.name, "kind": d.kind, "dims": d.dims, "state": st.get(&d.id)})).collect();
        let mut seen: Vec<Value> = h.seen.lock().values().map(|d| {
            let used = dev.iter().any(|x| x.id.starts_with(&format!("{}/", d.id)) && x.addr == d.addr);
            json!({"id": d.id, "name": d.name, "what": d.what, "can": d.can, "used": used, "maker": d.maker})
        }).collect();
        seen.dedup_by(|a, b| a["id"] == b["id"]);
        seen.sort_by_key(|d| (d["can"] != true, d["name"].as_str().unwrap_or("").to_lowercase()));
        let code = h.code.lock().as_ref().filter(|c| now() < c.until && c.tries < TRIES).map(|c| json!({"code": c.code, "left": (c.until - now()).round()}));
        json!({"on": self.home_on(), "name": pc_name(), "problem": *h.problem.lock(), "code": code, "play": self.play_view(), "pcs": pcs, "near": near, "devices": devices, "seen": seen, "watch": self.watch_view(),
               "settings": {"home_on": self.home_on(), "home_sync": self.prefs.get_bool("home_sync"), "home_think": self.prefs.get_bool("home_think"), "home_lend": self.home_lend()}})
    }
}
