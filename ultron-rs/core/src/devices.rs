//! Home devices, like Alexa but without anybody's cloud: lights, plugs, fans and blinds that answer on the home network.
//! Philips Hue, Shelly, WLED, Tasmota, and everything a Home Assistant knows. Nothing here talks to a device by itself:
//! home.rs only calls it for the devices the owner allowed (or the one being allowed right now).
use crate::link::at_home;
use crate::net::{parse, Http, Offline, Req};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::OnceLock;
use std::time::Duration;

/// A device the owner allowed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    /// hue | shelly1 | shelly | wled | tasmota | ha
    pub maker: String,
    pub name: String,
    /// light | plug | fan | blind
    pub kind: String,
    /// "192.168.1.20:80"
    pub addr: String,
    /// which one, in a device that has several
    pub part: String,
    /// the key the device gave to Ultron (Hue, Home Assistant)
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub dims: bool,
    #[serde(default)]
    pub colors: bool,
}

/// Something that was seen on the network.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Seen {
    pub id: String,
    pub maker: String,
    pub name: String,
    pub addr: String,
    /// what it is, for the owner
    pub what: String,
    /// can Ultron control it?
    pub can: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    On,
    Off,
    Toggle,
    /// percent
    Level(u8),
    /// its name (as said) and red, green, blue
    Color(String, [u8; 3]),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct State {
    pub online: bool,
    pub on: bool,
    pub level: Option<u8>,
}

/// The kinds of devices looked for (mDNS), and what they are.
pub const LOOK_FOR: &[(&str, &str, &str)] = &[
    ("_hue._tcp.local.", "hue", "Philips Hue bridge"), ("_shelly._tcp.local.", "shelly", "Shelly"), ("_wled._tcp.local.", "wled", "WLED lights"),
    ("_home-assistant._tcp.local.", "ha", "Home Assistant"), ("_http._tcp.local.", "", ""),
    ("_googlecast._tcp.local.", "cast", "Chromecast or Google speaker"), ("_sonos._tcp.local.", "sonos", "Sonos speaker"),
    ("_airplay._tcp.local.", "airplay", "AirPlay TV or speaker"), ("_spotify-connect._tcp.local.", "spotify", "Spotify speaker"),
    ("_ipp._tcp.local.", "printer", "Printer"), ("_androidtvremote2._tcp.local.", "androidtv", "Android TV"),
    ("_matter._tcp.local.", "matter", "Matter device"),
];

/// What a found service is, from its kind, its name and its address. None: nothing worth showing.
pub fn seen(service: &str, name: &str, prop: &dyn Fn(&str) -> Option<String>, addr: SocketAddr) -> Option<Seen> {
    let (_, maker, what) = LOOK_FOR.iter().find(|l| l.0 == service)?;
    let low = name.to_lowercase();
    // small web pages: only the devices Ultron knows (older Shelly and Tasmota say nothing more precise)
    let (maker, what) = match *maker {
        "" if low.starts_with("shelly") => ("shelly", "Shelly"),
        "" if low.contains("tasmota") => ("tasmota", "Tasmota"),
        "" => return None,
        m => (m, *what),
    };
    let id = match maker {
        "hue" => prop("bridgeid").unwrap_or(low),
        _ => low,
    };
    let name = if maker == "cast" { prop("fn").unwrap_or_else(|| name.into()) } else { name.into() };
    Some(Seen { id: format!("{maker}-{}", id.to_lowercase()), maker: maker.into(), name: name.chars().take(60).collect(), addr: addr.to_string(), what: what.into(),
                can: ["hue", "shelly", "wled", "tasmota", "ha"].contains(&maker) })
}

/// Reaches devices at home, and nothing else: no proxy, no redirect, no other address.
pub struct LanHttp;
impl Http for LanHttp {
    fn request(&self, req: &Req) -> Result<(u16, Value), Offline> {
        let off = |e: &dyn std::fmt::Display| Offline(e.to_string());
        let url = url::Url::parse(&req.url).map_err(|e| off(&e))?;
        let ip: Option<IpAddr> = match url.host() { Some(url::Host::Ipv4(a)) => Some(a.into()), Some(url::Host::Ipv6(a)) => Some(a.into()), _ => None };
        if !ip.is_some_and(|ip| at_home(&ip)) {
            return Err(Offline("not an address at home".into()));
        }
        // a Hue bridge signs its own certificate: nobody else could vouch for an address like 192.168.1.20
        let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs_f64(req.timeout.clamp(0.5, 10.0))).connect_timeout(Duration::from_secs(2))
            .no_proxy().redirect(reqwest::redirect::Policy::none()).tls_danger_accept_invalid_certs(true).build().map_err(|e| off(&e))?;
        let method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|e| off(&e))?;
        let mut b = client.request(method, url).query(&req.params);
        for (k, v) in &req.headers {
            b = b.header(k, v);
        }
        if let Some(body) = &req.body {
            b = b.json(body);
        }
        let r = b.send().map_err(|e| off(&e.without_url()))?;
        let status = r.status().as_u16();
        let mut raw = vec![];
        std::io::Read::read_to_end(&mut std::io::Read::take(r, 8 << 20), &mut raw).map_err(|e| off(&e))?;
        Ok((status, parse(&raw)))
    }
}

/// "192.168.1.20", "192.168.1.20:8123", "http://homeassistant.local:8123/": its address, if it is at home.
pub fn address(text: &str, port: u16) -> Option<SocketAddr> {
    let t = text.trim().trim_start_matches("http://").trim_start_matches("https://").split('/').next()?;
    let found: Vec<SocketAddr> = match t.parse::<SocketAddr>() {
        Ok(a) => vec![a],
        Err(_) => match t.parse::<IpAddr>() {
            Ok(ip) => vec![(ip, port).into()],
            Err(_) if t.contains(':') => t.to_socket_addrs().ok()?.collect(),
            Err(_) if !t.is_empty() => (t, port).to_socket_addrs().ok()?.collect(),
            _ => return None,
        },
    };
    found.into_iter().filter(|a| at_home(&a.ip())).min_by_key(|a| a.is_ipv6())
}

type Body = Result<Value, &'static str>;

fn ask(http: &dyn Http, req: Req) -> Body {
    match http.request(&req.timeout(4.0)) {
        Ok((200..=299, v)) => Ok(v),
        Ok((401 | 403, _)) => Err("password"),
        Ok(_) => Err("refused"),
        Err(_) => Err("no_answer"),
    }
}
fn get(http: &dyn Http, addr: &str, path: &str, params: &[(&str, String)]) -> Body {
    let mut r = Req::new("GET", format!("http://{addr}{path}"));
    for (k, v) in params {
        r = r.param(k, v);
    }
    ask(http, r)
}
fn with(method: &str, url: String, body: Value) -> Req {
    let mut r = Req::new(method, url);
    r.body = Some(body);
    r
}

/// The Hue bridge: encrypted first; older ones only speak plainly.
fn hue(http: &dyn Http, addr: &str, method: &str, path: &str, body: Option<Value>) -> Body {
    let host = addr.rsplit_once(':').map_or(addr, |a| a.0);
    let make = |base: String| { let mut r = Req::new(method, format!("{base}/api{path}")); r.body = body.clone(); r };
    let v = match ask(http, make(format!("https://{host}"))) {
        Err("no_answer") => ask(http, make(format!("http://{host}")))?,
        r => r?,
    };
    match v["data"][0]["error"]["type"].as_i64() {
        Some(101) => Err("press_button"),
        Some(1) => Err("password"),
        Some(_) => Err("refused"),
        None => Ok(v),
    }
}
fn ha(http: &dyn Http, d: (&str, &str), method: &str, path: &str, body: Option<Value>) -> Body {
    let mut r = Req::new(method, format!("http://{}/api{path}", d.0)).header("Authorization", format!("Bearer {}", d.1));
    r.body = body;
    ask(http, r)
}

/// What answers at this address, when the owner typed one.
pub fn probe(http: &dyn Http, addr: SocketAddr) -> Option<Seen> {
    let a = addr.to_string();
    let found = |maker: &str, id: String, name: String, what: &str| Some(Seen { id: format!("{maker}-{}", id.to_lowercase()), maker: maker.into(), name, addr: a.clone(), what: what.into(), can: true });
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    if let Ok(v) = get(http, &a, "/shelly", &[]) {
        if v["gen"].is_number() || v["type"].is_string() {
            let id = if v["id"].is_string() { s(&v["id"]) } else { s(&v["mac"]) };
            return found("shelly", id.clone(), if s(&v["name"]).is_empty() { format!("Shelly {id}") } else { s(&v["name"]) }, "Shelly");
        }
    }
    if let Ok(v) = get(http, &a, "/json/info", &[]) {
        if v["leds"].is_object() {
            return found("wled", s(&v["mac"]), s(&v["name"]), "WLED lights");
        }
    }
    if let Ok(v) = get(http, &a, "/cm", &[("cmnd", "Status".into())]) {
        if v["Status"].is_object() || v["WARNING"].is_string() {
            return found("tasmota", a.clone(), s(&v["Status"]["DeviceName"]), "Tasmota");
        }
    }
    if let Ok(v) = get(http, &a, "/api/config", &[]) {
        if v["bridgeid"].is_string() {
            return found("hue", s(&v["bridgeid"]), s(&v["name"]), "Philips Hue bridge");
        }
    }
    if get(http, &a, "/api/", &[]) == Err("password") {
        return found("ha", a.clone(), "Home Assistant".into(), "Home Assistant");
    }
    None
}

/// The owner said yes: gets the key if one is needed, and finds what it can do. `secret`: a Home Assistant token.
/// Errors: press_button, token, password, no_answer, refused, nothing.
pub fn join(http: &dyn Http, s: &Seen, secret: &str) -> Result<Vec<Device>, &'static str> {
    let make = |maker: &str, part: String, name: String, kind: &str, key: &str, dims: bool, colors: bool| Device {
        id: format!("{}/{part}", s.id), maker: maker.into(), name: name.trim().chars().take(60).collect(), kind: kind.into(), addr: s.addr.clone(), part, key: key.into(), dims, colors };
    let text = |v: &Value, or: &str| v.as_str().filter(|t| !t.trim().is_empty()).unwrap_or(or).to_string();
    // "Desk", or "Desk 1" and "Desk 2"
    let numbered = |name: &str, i: usize, n: usize| if n > 1 { format!("{name} {}", i + 1) } else { name.to_string() };
    let out: Vec<Device> = match s.maker.as_str() {
        "hue" => {
            let v = hue(http, &s.addr, "POST", "", Some(json!({"devicetype": "ultron#home"})))?;
            let key = v["data"][0]["success"]["username"].as_str().ok_or("refused")?.to_string();
            let v = hue(http, &s.addr, "GET", &format!("/{key}/lights"), None)?;
            v.as_object().into_iter().flatten().map(|(i, l)| {
                let st = &l["state"];
                let plug = l["type"].as_str().is_some_and(|t| t.contains("plug"));
                make("hue", i.clone(), text(&l["name"], "Light"), if plug { "plug" } else { "light" }, &key, st["bri"].is_number(), st["hue"].is_number())
            }).collect()
        }
        "shelly" => {
            let v = get(http, &s.addr, "/shelly", &[])?;
            if v["auth"] == true || v["auth_en"] == true {
                return Err("password");
            }
            if v["gen"].as_i64().unwrap_or(1) >= 2 {
                let st = get(http, &s.addr, "/rpc/Shelly.GetStatus", &[])?;
                let name = text(&v["name"], &s.name);
                let mut parts: Vec<&String> = st.as_object().ok_or("refused")?.keys().filter(|k| ["switch:", "light:", "cover:"].iter().any(|p| k.starts_with(p))).collect();
                parts.sort();
                parts.iter().enumerate().map(|(i, k)| make("shelly", k.to_string(), numbered(&name, i, parts.len()),
                    match k.split(':').next() { Some("light") => "light", Some("cover") => "blind", _ => "plug" }, "", !k.starts_with("switch"), false)).collect()
            } else {
                let st = get(http, &s.addr, "/status", &[])?;
                let name = get(http, &s.addr, "/settings", &[]).map(|v| text(&v["name"], &s.name)).unwrap_or(s.name.clone());
                // a bulb also shows a relay of its own on some models: its light is what counts
                let what = if st["lights"].as_array().is_some_and(|l| !l.is_empty()) { "light" } else { "relay" };
                let n = st[format!("{what}s")].as_array().map_or(0, Vec::len);
                (0..n).map(|i| make("shelly1", format!("{what}/{i}"), numbered(&name, i, n), if what == "light" { "light" } else { "plug" }, "", what == "light", false)).collect()
            }
        }
        "wled" => {
            let v = get(http, &s.addr, "/json/info", &[])?;
            vec![make("wled", "0".into(), text(&v["name"], &s.name), "light", "", true, true)]
        }
        "tasmota" => {
            let v = get(http, &s.addr, "/cm", &[("cmnd", "Status".into())])?;
            if v["WARNING"].is_string() {
                return Err("password");
            }
            let st = get(http, &s.addr, "/cm", &[("cmnd", "State".into())])?;
            let powers: Vec<String> = st.as_object().ok_or("refused")?.keys().filter(|k| k.starts_with("POWER")).cloned().collect();
            let names = v["Status"]["FriendlyName"].as_array().cloned().unwrap_or_default();
            let light = st["Dimmer"].is_number();
            powers.iter().enumerate().map(|(i, p)| make("tasmota", p.clone(), text(names.get(i).unwrap_or(&Value::Null), &numbered(&text(&v["Status"]["DeviceName"], &s.name), i, powers.len())),
                if light { "light" } else { "plug" }, "", light, st["Color"].is_string())).collect()
        }
        "ha" => {
            if secret.trim().is_empty() {
                return Err("token");
            }
            let key = secret.trim();
            let v = ha(http, (&s.addr, key), "GET", "/states", None).map_err(|e| if e == "password" { "token" } else { e })?;
            v["data"].as_array().ok_or("refused")?.iter().filter_map(|e| {
                let id = e["entity_id"].as_str()?;
                // locks, alarms and the like are left out on purpose: a misheard word must not open the door
                let kind = match id.split('.').next()? { "light" => "light", "switch" | "input_boolean" => "plug", "fan" => "fan", "cover" => "blind", _ => return None };
                if e["attributes"]["device_class"].as_str().is_some_and(|c| ["garage", "gate", "door"].contains(&c)) {
                    return None;
                }
                let modes: Vec<&str> = e["attributes"]["supported_color_modes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                Some(make("ha", id.into(), text(&e["attributes"]["friendly_name"], id), kind, key, kind == "blind" || kind == "fan" || modes.iter().any(|m| *m != "onoff"),
                          modes.iter().any(|m| ["hs", "xy", "rgb", "rgbw", "rgbww"].contains(m))))
            }).collect()
        }
        _ => return Err("refused"),
    };
    if out.is_empty() { Err("nothing") } else { Ok(out) }
}

/// One order to one device. Errors: no_answer, password, refused, cant (this device can't do that).
pub fn act(http: &dyn Http, d: &Device, what: &Do) -> Result<(), &'static str> {
    match what {
        Do::Level(_) if !d.dims => return Err("cant"),
        Do::Color(..) if !d.colors => return Err("cant"),
        Do::Level(0) if d.kind != "blind" => return act(http, d, &Do::Off),
        _ => {}
    }
    if *what == Do::Toggle && ["hue", "ha"].contains(&d.maker.as_str()) {
        let on = state(http, d).ok_or("no_answer")?.on;
        return act(http, d, &if on { Do::Off } else { Do::On });
    }
    let turn = match what { Do::Off => "off", Do::Toggle => "toggle", _ => "on" };
    let on = turn == "on";
    match d.maker.as_str() {
        "hue" => {
            let mut b = json!({"on": on});
            match what {
                Do::Level(p) => b["bri"] = json!((*p as u32 * 254 / 100).max(1)),
                Do::Color(_, rgb) => { let (h, s) = hue_sat(*rgb); b["hue"] = json!(h); b["sat"] = json!(s); }
                _ => {}
            }
            hue(http, &d.addr, "PUT", &format!("/{}/lights/{}/state", d.key, d.part), Some(b)).map(|_| ())
        }
        "shelly1" => {
            let mut p = vec![("turn", turn.to_string())];
            if let Do::Level(l) = what { p.push(("brightness", l.to_string())) }
            get(http, &d.addr, &format!("/{}", d.part), &p).map(|_| ())
        }
        "shelly" => {
            let (kind, i) = d.part.split_once(':').ok_or("refused")?;
            let mut p = vec![("id", i.to_string())];
            let call = match (kind, what) {
                ("cover", Do::Level(l)) => { p.push(("pos", l.to_string())); "Cover.GoToPosition" }
                ("cover", Do::Off) => "Cover.Close",
                ("cover", _) => "Cover.Open",
                ("light", Do::Toggle) => "Light.Toggle",
                (_, Do::Toggle) => "Switch.Toggle",
                _ => {
                    p.push(("on", on.to_string()));
                    if let Do::Level(l) = what { p.push(("brightness", l.to_string())) }
                    if kind == "light" { "Light.Set" } else { "Switch.Set" }
                }
            };
            get(http, &d.addr, &format!("/rpc/{call}"), &p).map(|_| ())
        }
        "wled" => {
            let mut b = json!({"on": if turn == "toggle" { json!("t") } else { json!(on) }});
            match what {
                Do::Level(p) => b["bri"] = json!((*p as u32 * 255 / 100).max(1)),
                Do::Color(_, c) => b["seg"] = json!([{"col": [c]}]),
                _ => {}
            }
            ask(http, with("POST", format!("http://{}/json/state", d.addr), b)).map(|_| ())
        }
        "tasmota" => {
            let cmd = match what {
                Do::Level(p) => format!("Dimmer {p}"),
                Do::Color(_, [r, g, b]) => format!("Color {r:02X}{g:02X}{b:02X}"),
                _ => format!("{} {turn}", d.part.replace("POWER", "Power")),
            };
            let v = get(http, &d.addr, "/cm", &[("cmnd", cmd)])?;
            if v["WARNING"].is_string() { Err("password") } else { Ok(()) }
        }
        "ha" => {
            let domain = d.part.split('.').next().unwrap_or("");
            let mut b = json!({"entity_id": d.part});
            let service = match (domain, what) {
                ("cover", Do::Level(p)) => { b["position"] = json!(p); "set_cover_position" }
                ("cover", Do::Off) => "close_cover",
                ("cover", _) => "open_cover",
                ("fan", Do::Level(p)) => { b["percentage"] = json!(p); "set_percentage" }
                (_, Do::Off) => "turn_off",
                _ => {
                    match what {
                        Do::Level(p) => b["brightness_pct"] = json!(p),
                        Do::Color(_, c) => b["rgb_color"] = json!(c),
                        _ => {}
                    }
                    "turn_on"
                }
            };
            ha(http, (&d.addr, &d.key), "POST", &format!("/services/{domain}/{service}"), Some(b)).map(|_| ())
        }
        _ => Err("refused"),
    }
}

/// Is it on? None: no answer.
pub fn state(http: &dyn Http, d: &Device) -> Option<State> {
    let pc = |v: &Value, top: f64| v.as_f64().map(|b| (b / top * 100.0).round().clamp(0.0, 100.0) as u8);
    let (on, level) = match d.maker.as_str() {
        "hue" => {
            let v = hue(http, &d.addr, "GET", &format!("/{}/lights/{}", d.key, d.part), None).ok()?;
            if v["state"]["reachable"] == false { return None }
            (v["state"]["on"] == true, pc(&v["state"]["bri"], 254.0))
        }
        "shelly1" => {
            let v = get(http, &d.addr, "/status", &[]).ok()?;
            let (what, i) = d.part.split_once('/')?;
            let p = &v[format!("{what}s")][i.parse::<usize>().ok()?];
            (p["ison"] == true, pc(&p["brightness"], 100.0))
        }
        "shelly" => {
            let v = get(http, &d.addr, "/rpc/Shelly.GetStatus", &[]).ok()?;
            let p = &v[&d.part];
            (p["output"] == true || p["state"] == "open" || p["state"] == "opening", pc(&p["brightness"], 100.0).or(pc(&p["current_pos"], 100.0)))
        }
        "wled" => {
            let v = get(http, &d.addr, "/json/state", &[]).ok()?;
            (v["on"] == true, pc(&v["bri"], 255.0))
        }
        "tasmota" => {
            let v = get(http, &d.addr, "/cm", &[("cmnd", "State".into())]).ok()?;
            (v[&d.part] == "ON", pc(&v["Dimmer"], 100.0))
        }
        _ => {
            let v = ha(http, (&d.addr, &d.key), "GET", &format!("/states/{}", d.part), None).ok()?;
            let st = v["state"].as_str()?;
            if st == "unavailable" { return None }
            (st == "on" || st == "open", pc(&v["attributes"]["brightness"], 255.0).or(pc(&v["attributes"]["current_position"], 100.0)))
        }
    };
    Some(State { online: true, on, level })
}

fn hue_sat([r, g, b]: [u8; 3]) -> (u16, u8) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let c = hi - lo;
    let h = if c == 0.0 { 0.0 } else if hi == r { ((g - b) / c).rem_euclid(6.0) } else if hi == g { (b - r) / c + 2.0 } else { (r - g) / c + 4.0 };
    ((h / 6.0 * 65535.0) as u16, if hi == 0.0 { 0 } else { (c / hi * 254.0) as u8 })
}

// ------------------------------------------------------------------ what the owner said

const COLORS: &[(&str, &str, [u8; 3])] = &[
    ("red", "rouge", [255, 0, 0]), ("green", "vert", [0, 255, 0]), ("blue", "bleu", [0, 0, 255]), ("yellow", "jaune", [255, 200, 0]),
    ("orange", "orange", [255, 110, 0]), ("purple", "violet", [150, 0, 255]), ("pink", "rose", [255, 60, 140]), ("cyan", "cyan", [0, 255, 255]),
    ("turquoise", "turquoise", [0, 230, 180]), ("white", "blanc", [255, 255, 255]), ("warm white", "blanc chaud", [255, 170, 90]),
];

/// Lower case, without accents or the polite words around the order.
pub fn plain(text: &str) -> String {
    let mut s: String = text.to_lowercase().chars().map(|c| match c {
        'à' | 'â' | 'ä' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'î' | 'ï' => 'i', 'ô' | 'ö' => 'o', 'ù' | 'û' | 'ü' => 'u', 'ç' => 'c',
        '’' | '\'' | '-' | '.' | '!' | '?' | ',' | ';' | ':' | '"' | '«' | '»' => ' ', c => c }).collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    static POLITE: OnceLock<Regex> = OnceLock::new();
    let re = POLITE.get_or_init(|| Regex::new(r"^(?:(?:hey|ok|please|ultron|(?:can|could|would|will) you|i want you to|s il (?:te|vous) plait|(?:peux|pourrais|veux) tu|(?:pouvez|pourriez) vous|est ce que tu peux) )+|(?: (?:please|sir|now|right now|for me|s il (?:te|vous) plait|stp|svp|monsieur|maintenant|tout de suite))+$").unwrap());
    re.replace_all(&s, "").into_owned()
}

/// "turn on the living room light" -> (On, "the living room light"). Only the shape: whether there is such a device
/// is for `choose` to say ("turn on Spotify" has the same shape).
pub fn order(text: &str) -> Option<(Do, String)> {
    static RE: OnceLock<Vec<Regex>> = OnceLock::new();
    let re = RE.get_or_init(|| [
        r"^(?:turn|switch|put) (on|off) (.+)$", r"^(?:turn|switch|put) (.+) (on|off)$",
        r"^(allume|allumer|eteins|eteindre|eteint|active|desactive|ouvre|ouvrir|ferme|fermer|open|close|toggle|bascule) (.+)$",
        r"^(?:set|dim|put|turn|bring|brighten|lower|raise|mets|mettre|regle|regler|passe|baisse|monte|tamise|descends) (.+?) (?:up to|down to|to|at|a|sur) (\d{1,3}) ?(?:%|percent|pour ?cent)$",
        r"^(?:set|turn|make|change|put|mets|mettre|passe|change|colore|allume) (.+?) (?:to |in |into |en )?(COLOR)$",
        r"^(dim|tamise) (.+)$",
    ].iter().map(|r| {
        let mut names: Vec<String> = COLORS.iter().flat_map(|c| [c.0.to_string(), format!("{}e?s?", c.1)]).collect();
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        Regex::new(&r.replace("COLOR", &names.join("|"))).unwrap()
    }).collect());
    let s = plain(text);
    // one order at a time, and not a question or a story
    if s.len() > 90 || s.contains(" and then ") || s.contains(" et puis ") {
        return None;
    }
    let c = |i: usize| re[i].captures(&s);
    if let Some(m) = c(3) {
        return Some((Do::Level(m[2].parse::<u8>().ok()?.min(100)), m[1].into()));
    }
    if let Some(m) = c(4) {
        let said = &m[2];
        let col = COLORS.iter().find(|k| said == k.0 || said.trim_end_matches('s') == k.1 || said.trim_end_matches('s').trim_end_matches('e') == k.1 || said == k.1)
            .or_else(|| (said.starts_with("blanche")).then(|| &COLORS[9]))?;
        return Some((Do::Color(said.into(), col.2), m[1].into()));
    }
    let word = |w: &str| if ["on", "allume", "allumer", "active", "ouvre", "ouvrir", "open"].contains(&w) { Do::On } else if ["toggle", "bascule"].contains(&w) { Do::Toggle } else { Do::Off };
    if let Some(m) = c(0) {
        return Some((word(&m[1]), m[2].into()));
    }
    if let Some(m) = c(1) {
        return Some((word(&m[2]), m[1].into()));
    }
    if let Some(m) = c(2) {
        let opens = ["ouvre", "ouvrir", "ferme", "fermer", "open", "close"].contains(&&m[1]);
        return Some((word(&m[1]), if opens { format!("blind? {}", &m[2]) } else { m[2].into() }));
    }
    c(5).map(|m| (Do::Level(30), m[2].into()))
}

/// "is the kitchen light on?" -> ("the kitchen light", on)
pub fn question(text: &str) -> Option<(String, bool)> {
    static RE: OnceLock<[Regex; 2]> = OnceLock::new();
    let re = RE.get_or_init(|| [Regex::new(r"^(?:is|are) (.+) (on|off)$").unwrap(), Regex::new(r"^(?:est ce que )?(.+?) (?:est|sont)(?: elles?| ils?)? (?:encore |bien )?(allume|eteint)e?s?$").unwrap()]);
    let s = plain(text);
    re.iter().find_map(|r| r.captures(&s)).map(|m| (m[1].into(), &m[2] == "on" || &m[2] == "allume"))
}

/// The words that say which device, the same in English and French: "la lampe du salon" = "living room light".
fn words(text: &str) -> (Vec<String>, bool) {
    let mut s = format!(" {} ", plain(text));
    for (a, b) in [(" living room ", " salon "), (" sitting room ", " salon "), (" lounge ", " salon "), (" dining room ", " salle#manger "), (" salle a manger ", " salle#manger "),
                   (" salle de bains ", " bathroom "), (" salle de bain ", " bathroom "), (" bed room ", " bedroom ")] {
        s = s.replace(a, b);
    }
    let mut all = false;
    let out = s.split_whitespace().filter_map(|w| Some(match w {
        "all" | "every" | "everything" | "tout" | "toutes" | "tous" | "toute" => { all = true; return None }
        "the" | "my" | "our" | "of" | "in" | "a" | "la" | "le" | "les" | "l" | "du" | "de" | "des" | "d" | "dans" | "mon" | "ma" | "mes" | "au" | "s" | "is" | "are" => return None,
        "lights" | "lamps" | "lumieres" | "lampes" | "bulbs" | "ampoules" => { all = true; "#light" }
        "light" | "lamp" | "lumiere" | "lampe" | "bulb" | "ampoule" => "#light",
        "plugs" | "prises" => { all = true; "#plug" }
        "plug" | "socket" | "outlet" | "prise" => "#plug",
        "blinds" | "blind" | "shutters" | "shutter" | "curtains" | "curtain" | "volets" | "volet" | "stores" | "store" | "rideaux" | "rideau" => "#blind",
        "fan" | "ventilateur" => "#fan",
        "kitchen" => "cuisine", "bedroom" => "chambre", "office" | "desk" => "bureau", "bathroom" => "bain", "hallway" | "hall" | "corridor" => "couloir",
        "entrance" => "entree", "basement" | "cellar" => "cave", "garden" => "jardin", "everywhere" | "partout" => { all = true; return None }
        "bed" => "lit", "table" => "table", "tv" | "television" | "tele" => "tv",
        w => w.trim_end_matches('s'),
    }.to_string())).collect();
    (out, all)
}

#[derive(Debug, PartialEq)]
pub enum Choice<'a> {
    These(Vec<&'a Device>),
    /// several could be meant
    Which(Vec<&'a Device>),
    /// it is about a light or a plug, but there is none like that
    Unknown,
    /// not about a home device
    Other,
}

pub fn choose<'a>(devices: &'a [Device], target: &str) -> Choice<'a> {
    let blinds = target.strip_prefix("blind? ");
    let (want, all) = words(blinds.unwrap_or(target));
    let about = want.iter().any(|w| w.starts_with('#'));
    if want.is_empty() {
        // "turn everything off": not the blinds
        let v: Vec<&Device> = devices.iter().filter(|d| d.kind != "blind").collect();
        return if all && !v.is_empty() && blinds.is_none() { Choice::These(v) } else { Choice::Other };
    }
    let fits = |d: &&Device| blinds.is_none() || d.kind == "blind";
    let names: Vec<(&Device, Vec<String>)> = devices.iter().filter(fits).map(|d| (d, words(&d.name).0)).collect();
    let exact: Vec<&Device> = names.iter().filter(|(_, n)| { let (mut a, mut b) = (n.clone(), want.clone()); a.sort(); b.sort(); a == b }).map(|x| x.0).collect();
    if !exact.is_empty() && !all {
        return Choice::These(exact);
    }
    let some: Vec<&Device> = names.iter().filter(|(d, n)| want.iter().all(|w| n.contains(w) || *w == format!("#{}", d.kind))).map(|x| x.0).collect();
    match some.len() {
        0 if about && (blinds.is_none() || want.iter().any(|w| w == "#blind")) => Choice::Unknown,
        0 => Choice::Other,
        // "turn on the light", with five of them and no room said
        2.. if !all && want.len() == 1 && about => Choice::Which(some),
        _ => Choice::These(some),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use parking_lot::Mutex;

    /// Answers like the real devices' documentation says they do, and remembers what was asked.
    #[derive(Default)]
    pub struct House(pub Mutex<Vec<String>>, pub Mutex<bool>);
    impl Http for House {
        fn request(&self, r: &Req) -> Result<(u16, Value), Offline> {
            let q: Vec<String> = r.params.iter().map(|(k, v)| format!("{k}={v}")).collect();
            let line = format!("{} {}{}{}{}", r.method, r.url, if q.is_empty() { "" } else { "?" }, q.join("&"), r.body.as_ref().map(|b| format!(" {b}")).unwrap_or_default());
            self.0.lock().push(line.clone());
            let ok = |v: Value| Ok((200, if v.is_array() { json!({"data": v}) } else { v }));
            let u = r.url.split_once("//").unwrap().1;
            let (host, path) = u.split_once('/').unwrap();
            match (host, path) {
                ("10.0.0.2", _) if r.url.starts_with("https") => Err(Offline("old bridge".into())),
                ("10.0.0.2", "api") => ok(if *self.1.lock() { json!([{"success": {"username": "KEY"}}]) } else { json!([{"error": {"type": 101}}]) }),
                ("10.0.0.2", "api/KEY/lights") => ok(json!({"1": {"name": "Living room lamp", "type": "Extended color light", "state": {"on": true, "bri": 127, "hue": 1, "reachable": true}},
                                                            "2": {"name": "Bedroom", "type": "Dimmable light", "state": {"on": false, "bri": 1}}})),
                ("10.0.0.2", "api/KEY/lights/1") => ok(json!({"state": {"on": true, "bri": 127, "reachable": true}})),
                ("10.0.0.2", _) => ok(json!([{"success": {}}])),
                ("10.0.0.3:80", "shelly") => ok(json!({"gen": 2, "id": "shellyplus2pm-1", "name": "Office", "auth_en": false})),
                ("10.0.0.3:80", "rpc/Shelly.GetStatus") => ok(json!({"switch:0": {"output": true}, "cover:0": {"state": "closed", "current_pos": 0}, "wifi": {}})),
                ("10.0.0.3:80", _) => ok(json!({})),
                ("10.0.0.4:80", "shelly") => ok(json!({"type": "SHSW-1", "mac": "AA", "auth": false})),
                ("10.0.0.4:80", "status") => ok(json!({"relays": [{"ison": false}]})),
                ("10.0.0.4:80", "settings") => ok(json!({"name": "Heater plug"})),
                ("10.0.0.4:80", "relay/0") => ok(json!({"ison": true})),
                ("10.0.0.5:80", "json/info") => ok(json!({"name": "TV strip", "mac": "bb", "leds": {"count": 60}})),
                ("10.0.0.5:80", _) if path.starts_with("json") => ok(json!({"on": true, "bri": 128})),
                ("10.0.0.6:80", "cm") => ok(match r.p("cmnd") {
                    Some("Status") => json!({"Status": {"DeviceName": "Tasmota", "FriendlyName": ["Kitchen light"]}}),
                    _ => json!({"POWER": "ON", "Dimmer": 40, "Color": "FF0000"}),
                }),
                ("10.0.0.7:8123", _) if r.headers.iter().all(|h| h.1 != "Bearer TOKEN") => Ok((401, json!({}))),
                ("10.0.0.7:8123", "api/states") => ok(json!([
                    {"entity_id": "light.hall", "state": "on", "attributes": {"friendly_name": "Couloir", "supported_color_modes": ["brightness"]}},
                    {"entity_id": "cover.salon", "state": "open", "attributes": {"friendly_name": "Volet du salon"}},
                    {"entity_id": "lock.door", "state": "locked", "attributes": {"friendly_name": "Front door"}},
                    {"entity_id": "cover.garage", "state": "closed", "attributes": {"friendly_name": "Garage", "device_class": "garage"}}])),
                ("10.0.0.7:8123", _) => ok(json!([])),
                _ => Ok((404, json!({}))),
            }
        }
    }
    pub fn house() -> Vec<Seen> {
        [("hue", "10.0.0.2:443"), ("shelly", "10.0.0.3:80"), ("shelly", "10.0.0.4:80"), ("wled", "10.0.0.5:80"), ("tasmota", "10.0.0.6:80"), ("ha", "10.0.0.7:8123")]
            .iter().map(|(m, a)| Seen { id: format!("{m}-{a}"), maker: m.to_string(), name: "x".into(), addr: a.to_string(), what: String::new(), can: true }).collect()
    }

    #[test]
    fn joins_and_controls_each_kind() {
        let h = House::default();
        let s = house();
        assert_eq!(join(&h, &s[0], ""), Err("press_button"));
        *h.1.lock() = true;
        assert_eq!(join(&h, &s[5], ""), Err("token"));
        assert_eq!(join(&h, &s[5], "wrong"), Err("token"));
        let all: Vec<Device> = s.iter().flat_map(|s| join(&h, s, "TOKEN").unwrap()).collect();
        let names: Vec<String> = all.iter().map(|d| format!("{} ({})", d.name, d.kind)).collect();
        assert_eq!(names, ["Living room lamp (light)", "Bedroom (light)", "Office 1 (blind)", "Office 2 (plug)", "Heater plug (plug)", "TV strip (light)", "Kitchen light (light)",
                           "Couloir (light)", "Volet du salon (blind)"]);
        // the last request of each order
        let last = |d: usize, o: Do| { let r = act(&h, &all[d], &o); (r, h.0.lock().last().cloned().unwrap()) };
        let red = || Do::Color("red".into(), [255, 0, 0]);
        for (d, o, want) in [
            (0, Do::Level(50), r#"PUT http://10.0.0.2/api/KEY/lights/1/state {"on":true,"bri":127}"#),
            (0, red(), r#"PUT http://10.0.0.2/api/KEY/lights/1/state {"on":true,"hue":0,"sat":254}"#),
            (0, Do::Toggle, r#"PUT http://10.0.0.2/api/KEY/lights/1/state {"on":false}"#),
            (2, Do::On, "GET http://10.0.0.3:80/rpc/Cover.Open?id=0"), (2, Do::Level(0), "GET http://10.0.0.3:80/rpc/Cover.GoToPosition?id=0&pos=0"),
            (3, Do::Off, "GET http://10.0.0.3:80/rpc/Switch.Set?id=0&on=false"),
            (4, Do::On, "GET http://10.0.0.4:80/relay/0?turn=on"),
            (5, red(), r#"POST http://10.0.0.5:80/json/state {"on":true,"seg":[{"col":[[255,0,0]]}]}"#),
            (6, Do::Off, "GET http://10.0.0.6:80/cm?cmnd=Power off"), (6, red(), "GET http://10.0.0.6:80/cm?cmnd=Color FF0000"),
            (7, Do::Level(20), r#"POST http://10.0.0.7:8123/api/services/light/turn_on {"entity_id":"light.hall","brightness_pct":20}"#),
            (8, Do::Off, r#"POST http://10.0.0.7:8123/api/services/cover/close_cover {"entity_id":"cover.salon"}"#),
        ] {
            let (r, line) = last(d, o);
            assert_eq!(r, Ok(()));
            // (the order of the fields doesn't matter)
            let split = |s: &str| s.split_once(" {").map(|(a, b)| (a.to_string(), serde_json::from_str::<Value>(&format!("{{{b}")).unwrap())).unwrap_or((s.into(), Value::Null));
            assert_eq!(split(&line), split(want));
        }
        assert_eq!(act(&h, &all[3], &Do::Level(20)), Err("cant"));
        assert_eq!(state(&h, &all[0]), Some(State { online: true, on: true, level: Some(50) }));
        assert_eq!(state(&h, &all[6]), Some(State { online: true, on: true, level: Some(40) }));
        // found by its address
        assert_eq!(probe(&h, "10.0.0.5:80".parse().unwrap()).unwrap().maker, "wled");
        assert_eq!(probe(&h, "10.0.0.7:8123".parse().unwrap()).unwrap().maker, "ha");
        assert!(probe(&h, "10.0.0.99:80".parse().unwrap()).is_none());
    }

    #[test]
    fn never_outside() {
        for u in ["http://example.com/", "http://8.8.8.8/", "http://localhost/"] {
            assert!(LanHttp.request(&Req::new("GET", u)).is_err());
        }
        assert_eq!(address("192.168.1.20", 80), Some("192.168.1.20:80".parse().unwrap()));
        assert_eq!(address("http://192.168.1.20:8123/lovelace", 80), Some("192.168.1.20:8123".parse().unwrap()));
        assert_eq!((address("8.8.8.8", 80), address("", 80)), (None, None));
    }

    #[test]
    fn understands_orders() {
        for (t, d, target) in [
            ("Turn on the living room light", Do::On, "the living room light"), ("Ultron, please switch the bedroom lamp off.", Do::Off, "the bedroom lamp"),
            ("Allume la lumière du salon, s'il te plaît", Do::On, "la lumiere du salon"), ("Peux-tu éteindre toutes les lampes ?", Do::Off, "toutes les lampes"),
            ("Set the kitchen light to 40%", Do::Level(40), "the kitchen light"), ("Mets la lampe du bureau à 20 pour cent", Do::Level(20), "la lampe du bureau"),
            ("baisse la lumière de la chambre à 10 %", Do::Level(10), "la lumiere de la chambre"), ("dim the lights", Do::Level(30), "the lights"),
            ("Make the TV strip blue", Do::Color("blue".into(), [0, 0, 255]), "the tv strip"), ("mets les lampes en verte", Do::Color("verte".into(), [0, 255, 0]), "les lampes"),
            ("Close the blinds", Do::Off, "blind? the blinds"), ("ouvre le volet du salon", Do::On, "blind? le volet du salon"),
        ] {
            assert_eq!(order(t), Some((d, target.to_string())), "{t}");
        }
        for t in ["What is a light year?", "Remind me to turn off the oven", "set a timer to 40", "tell me about lamps"] {
            assert_eq!(order(t), None, "{t}");
        }
        assert_eq!(question("Is the living room lamp on?"), Some(("the living room lamp".into(), true)));
        assert_eq!(question("est-ce que la lampe du salon est éteinte ?"), Some(("la lampe du salon".into(), false)));
    }

    #[test]
    fn finds_the_device_that_was_meant() {
        let d = |name: &str, kind: &str| Device { id: name.into(), maker: "wled".into(), name: name.into(), kind: kind.into(), addr: String::new(), part: String::new(), key: String::new(), dims: true, colors: true };
        let all = [d("Living room lamp", "light"), d("Bedroom", "light"), d("Chambre 2", "light"), d("Heater plug", "plug"), d("Volet du salon", "blind")];
        let these = |t: &str| match choose(&all, t) { Choice::These(v) => v.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join("+"), c => format!("{c:?}").split('(').next().unwrap().to_string() };
        for (t, want) in [
            ("the living room light", "Living room lamp"), ("la lampe du salon", "Living room lamp"), ("the bedroom", "Bedroom"), ("the bedroom lights", "Bedroom+Chambre 2"),
            ("the lights", "Living room lamp+Bedroom+Chambre 2"), ("the light", "Which"), ("everything", "Living room lamp+Bedroom+Chambre 2+Heater plug"), ("the heater", "Heater plug"),
            ("blind? the blinds", "Volet du salon"), ("blind? spotify", "Other"), ("blind? the bedroom", "Other"), ("spotify", "Other"), ("the kitchen light", "Unknown"), ("wifi", "Other"),
            ("blind? the lights", "Other"),
        ] {
            assert_eq!(these(t), want, "{t}");
        }
    }
}
