//! Wayland lets no program press keys or take pictures of the screen by itself: it goes through the desktop's "portal", which
//! asks the owner. (With X11 none of this is used: hands_linux.rs, linux.rs.)
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use zbus::blocking::{connection::Builder, Connection, MessageIterator};
use zbus::zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Value};

const TO: &str = "org.freedesktop.portal.Desktop";
const AT: &str = "/org/freedesktop/portal/desktop";
type Options<'a> = HashMap<&'a str, Value<'a>>;
type Answer = HashMap<String, OwnedValue>;

/// One question to the portal; the answer comes later, as a signal, once the owner has decided.
fn ask<B: serde::Serialize + DynamicType>(c: &Connection, iface: &str, method: &str, token: &str, body: &B) -> Result<Answer, String> {
    let me = c.unique_name().ok_or("no session bus")?.trim_start_matches(':').replace('.', "_");
    let path = format!("{AT}/request/{me}/{token}");
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("org.freedesktop.portal.Request").and_then(|r| r.member("Response"))
        .and_then(|r| r.path(path)).map_err(|e| e.to_string())?.build();
    let mut answers = MessageIterator::for_match_rule(rule, c, None).map_err(|e| e.to_string())?;
    c.call_method(Some(TO), AT, Some(iface), method, body).map_err(|e| format!("this desktop doesn't offer it ({e})"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(answers.next()));
    let m = rx.recv_timeout(Duration::from_secs(90)).ok().flatten().ok_or("no answer")?.map_err(|e| e.to_string())?;
    let (code, answer): (u32, Answer) = m.body().deserialize().map_err(|e| e.to_string())?;
    if code == 0 { Ok(answer) } else { Err("it wasn't allowed".into()) }
}

fn token() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("ultron{}_{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

fn connect() -> Result<Connection, String> {
    Builder::session().and_then(|b| b.method_timeout(Duration::from_secs(10)).build()).map_err(|e| e.to_string())
}

/// The whole screen into `file`.
pub fn screenshot(file: &Path) -> bool {
    let take = || -> Result<(), String> {
        let (c, t) = (connect()?, token());
        let options: Options = [("handle_token", Value::from(t.as_str())), ("interactive", Value::from(false))].into();
        let mut a = ask(&c, "org.freedesktop.portal.Screenshot", "Screenshot", &t, &("", options))?;
        let uri = String::try_from(a.remove("uri").ok_or("no picture")?).map_err(|e| e.to_string())?;
        let made = url::Url::parse(&uri).ok().and_then(|u| u.to_file_path().ok()).ok_or("no file")?;
        std::fs::copy(&made, file).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(made);
        Ok(())
    };
    take().map_err(|e| eprintln!("[screenshot] {e}")).is_ok()
}

/// The keyboard, allowed by the owner in the desktop's own window.
pub struct Keyboard {
    c: Connection,
    session: OwnedObjectPath,
}

const REMOTE: &str = "org.freedesktop.portal.RemoteDesktop";

impl Keyboard {
    pub fn open() -> Result<Self, String> {
        let c = connect()?;
        let (t, s) = (token(), token());
        let mut a = ask(&c, REMOTE, "CreateSession", &t, &(Options::from([("handle_token", Value::from(t.as_str())), ("session_handle_token", Value::from(s.as_str()))]),))?;
        let handle = String::try_from(a.remove("session_handle").ok_or("no session")?).map_err(|e| e.to_string())?;
        let session = OwnedObjectPath::try_from(handle).map_err(|e| e.to_string())?;
        let path = ObjectPath::from(&session);
        let t = token();
        ask(&c, REMOTE, "SelectDevices", &t, &(&path, Options::from([("handle_token", Value::from(t.as_str())), ("types", Value::from(1u32))])))?;
        let t = token();
        ask(&c, REMOTE, "Start", &t, &(&path, "", Options::from([("handle_token", Value::from(t.as_str()))])))?;
        Ok(Self { c, session })
    }
    /// `sym`: X11's number for the key.
    pub fn key(&self, sym: u32, down: bool) -> Result<(), String> {
        self.c.call_method(Some(TO), AT, Some(REMOTE), "NotifyKeyboardKeysym", &(ObjectPath::from(&self.session), Options::new(), sym as i32, down as u32))
            .map(drop).map_err(|e| e.to_string())
    }
}
impl Drop for Keyboard {
    fn drop(&mut self) {
        let _ = self.c.call_method(Some(TO), ObjectPath::from(&self.session), Some("org.freedesktop.portal.Session"), "Close", &());
    }
}
