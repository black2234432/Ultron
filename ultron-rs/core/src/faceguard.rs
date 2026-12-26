//! Face ID at the door: when Ultron asks for the owner's face, what a yes or a no does, and learning the face.
//! How a face is judged: faceid.rs. The voice comes second: once open, it only says who is talking.
use super::*;
use crate::faceid::{Job, No, Owner, Parts, Step, TRIES};

#[derive(Default)]
pub(super) struct FaceGuard {
    parts: RwLock<Option<Arc<Parts>>>,
    owner: Mutex<Option<Owner>>,
    job: Mutex<Option<Arc<Job>>>,
    /// when the owner last did something with Ultron
    used: Mutex<f64>,
    /// "Ultron, ..." heard while he was closed: done once the face is known (when, what)
    then: Mutex<Option<(f64, String)>>,
}

impl FaceGuard {
    pub(super) fn new(root: &Path) -> Self { Self { owner: Mutex::new(Owner::load(root)), used: Mutex::new(now()), ..Default::default() } }
}

/// The dashboard asks these all the time: they don't show that someone is there.
const ASKED_ALWAYS: &[&str] = &["get_state", "voice_level", "listen_status", "face_check", "face_frame", "face_cancel", "ui_timing", "greeting",
    "expand", "collapse", "voiceid_status", "spotify_status", "phone_status", "calendar_status", "ai_status", "say", "stop_speaking"];

/// Seconds since the last key or click on this PC.
#[cfg(windows)]
fn pc_idle() -> Option<f64> { Some(crate::hands_win::idle_seconds()) }
#[cfg(not(windows))]
fn pc_idle() -> Option<f64> { None }

impl Ultron {
    /// The camera and the models (the desktop app).
    pub fn set_face_parts(&self, parts: Parts) { *self.face.parts.write() = Some(Arc::new(parts)) }

    /// Face ID was set up. (Still on if the file with the face is gone: the PIN opens then.)
    pub(super) fn face_on(&self) -> bool { self.prefs.get_bool("faceid") && self.has_pin() }

    fn face_fails(&self) -> i64 { self.store.get_setting("face_fails").and_then(|v| v.parse().ok()).unwrap_or(0) }
    pub(super) fn face_forgive(&self) { if self.face_fails() > 0 { self.store.set_setting("face_fails", "0"); } }

    /// Only the PIN opens: too many unknown voices, or faces.
    fn pin_only(&self) -> bool { self.strikes_lock() || self.face_fails() >= TRIES || self.face.owner.lock().is_none() }

    fn face_ready(&self) -> bool { self.face.parts.read().as_ref().is_some_and(|p| (p.installed)()) }

    /// Closed, and the face can open: the app starts with the camera.
    pub fn face_needed(&self) -> bool { self.live.lock().locked && self.face_on() && !self.pin_only() && self.face_ready() }

    /// Closed for the people in front of the PC. Waiting for the owner's face isn't that: long work goes on, and the
    /// owner's own phone still gets answers.
    pub(super) fn barred(&self) -> bool { let l = self.live.lock(); l.locked && l.lock_reason.as_deref() != Some("face") }

    pub(super) fn face_lock(&self) {
        let mut l = self.live.lock();
        if !l.locked { l.locked = true; l.lock_reason = Some("face".into()); }
    }

    pub(super) fn face_clock(&self) -> parking_lot::MutexGuard<'_, f64> { self.face.used.lock() }
    pub(super) fn face_used(&self, method: &str) {
        if !ASKED_ALWAYS.contains(&method) { *self.face.used.lock() = now(); }
    }

    /// Nobody used Ultron for a while (Settings): the face again.
    pub(super) fn face_idle(&self) {
        if !self.face_on() || self.live.lock().locked { return }
        let Some(minutes) = self.prefs.get_str("face_again").and_then(|m| m.parse::<f64>().ok()) else { return };
        // reading the dashboard counts
        if self.mode() == "full" && pc_idle().is_some_and(|s| s < 30.0) { *self.face.used.lock() = now(); }
        if now() - *self.face.used.lock() > minutes * 60.0 { self.face_lock(); }
    }

    /// The dashboard shrank to the bar.
    pub(super) fn face_closed(&self) {
        if self.face_on() && self.prefs.get_str("face_again").as_deref() == Some("always") { self.face_lock(); }
    }

    /// "Ultron, ..." while closed: the camera opens, and what was said is done after the face.
    pub(super) fn face_first(&self, text: String) {
        if self.pin_only() || !self.face_ready() { return }
        *self.face.then.lock() = Some((now(), text));
        self.push_js("face", json!({}));
    }

    pub(super) fn face_state(&self) -> Value {
        let on = self.face_on();
        json!({"on": on, "learned": self.face.owner.lock().is_some(), "ready": self.face_ready(), "pin_only": on && self.pin_only()})
    }

    fn start_job(&self, owner: Option<Owner>) -> Value {
        let Some(parts) = self.face.parts.read().clone().filter(|p| (p.installed)()) else { return err("not_ready") };
        let mut j = self.face.job.lock();
        if let Some(old) = j.take() { old.stop(); }
        *j = Some(Job::start(parts, self.prefs.get_str("camera").unwrap_or_default(), owner));
        ok()
    }

    /// Before opening: does Ultron want the face? "open": no, come in. "pin", "not_ready": the PIN.
    fn face_check(&self) -> Value {
        self.face_idle();
        if !self.live.lock().locked { return err("open") }
        if !self.face_on() { return err("off") }
        if self.pin_only() { return err("pin") }
        let owner = self.face.owner.lock().clone();
        if owner.is_none() { return err("pin") }
        self.start_job(owner)
    }

    /// Learning the owner's face: only with the PIN, so that nobody else can put theirs.
    fn face_begin(&self, pin: &str) -> Value {
        if !self.has_pin() { return err("no_pin") }
        if !self.pin_ok(pin) { return err("wrong_pin") }
        self.start_job(None)
    }

    fn face_frame(&self) -> Value {
        let Some(job) = self.face.job.lock().clone() else { return err("none") };
        let (end, mut v) = job.status();
        v["learn"] = json!(job.learn);
        if v["stage"] == "error" { *self.face.job.lock() = None; }
        let Some(end) = end else { return v };
        *self.face.job.lock() = None;
        if job.taken.swap(true, Ordering::SeqCst) { return v }
        match (job.learn, end) {
            (true, Step::Yes) => {
                let saved = job.learned().ok_or_else(|| "nothing learned".to_string()).and_then(|o| o.save(&self.root).map(|_| o).map_err(|e| e.to_string()));
                match saved {
                    Ok(o) => {
                        *self.face.owner.lock() = Some(o);
                        self.prefs.mark("faceid", json!(true));
                        self.face_forgive();
                        self.face_used("");
                        self.store.log("security", "Face ID set up");
                    }
                    Err(e) => { v["stage"] = json!("error"); v["error"] = json!(e); }
                }
            }
            (true, _) => {}
            (false, Step::Yes) => {
                // an unknown voice may have closed Ultron meanwhile
                if self.strikes_lock() { v["stage"] = json!("error"); v["error"] = json!("PIN required"); return v }
                { let mut l = self.live.lock(); l.locked = false; l.lock_reason = None; l.strikes = 0; }
                self.face_forgive();
                self.face_used("");
                self.store.log("security", "Unlocked by face");
                if let Some((_, text)) = self.face.then.lock().take().filter(|t| now() - t.0 < 60.0) { v["then"] = json!({"text": text}); }
            }
            (false, Step::No(why)) => {
                self.face.then.lock().take_if(|_| why != No::Slow);
                if why != No::Nobody {
                    let n = self.face_fails() + 1;
                    self.store.set_setting("face_fails", &n.to_string());
                    self.store.log("security", &format!("Face ID: {} ({n}/{TRIES})", match why {
                        No::Stranger => "another face", No::Fake => "a photo or a screen", No::WrongWay => "not the movement asked for", _ => "too slow" }));
                }
                v["left"] = json!((TRIES - self.face_fails()).max(0));
            }
            _ => {}
        }
        v
    }

    fn face_forget(&self, pin: &str) -> Value {
        if !self.pin_ok(pin) { return err("wrong_pin") }
        if let Some(j) = self.face.job.lock().take() { j.stop(); }
        let f = crate::faceid::file(&self.root);
        if f.exists() && std::fs::remove_file(f).is_err() { return err("failed") }
        *self.face.owner.lock() = None;
        self.prefs.mark("faceid", json!(false));
        self.face_forgive();
        self.store.log("security", "Face ID deleted");
        ok()
    }

    pub(super) fn face_call(&self, method: &str, args: &[Value]) -> Option<Value> {
        Some(match method {
            "face_check" => self.face_check(),
            "face_frame" => self.face_frame(),
            "face_cancel" => { if let Some(j) = self.face.job.lock().take() { j.stop(); } ok() }
            "face_begin" => self.face_begin(&arg_str(args, 0)),
            "face_forget" => self.face_forget(&arg_str(args, 0)),
            "face_cameras" => json!(self.face.parts.read().as_ref().map(|p| (p.cameras)()).unwrap_or_default()),
            _ => return None,
        })
    }
}
