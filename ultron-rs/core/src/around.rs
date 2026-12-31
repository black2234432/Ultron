//! What is around Ultron, and what he changes because of it: a laptop on its battery, little free memory, no network, a loud room
//! or a quiet night, and the size of the screen. Everything is asked from the system itself; nothing is sent anywhere.
use super::Ultron;
use parking_lot::Mutex;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Power {
    pub plugged: bool,
    pub percent: u32,
}

/// One look around.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// None: no battery
    pub power: Option<Power>,
    pub free_gb: f64,
    /// false: no cable, no Wi-Fi, nothing
    pub network: bool,
}

impl Look {
    /// Now. For tests: `ULTRON_AROUND="battery=15 free=0.5 offline"` instead of what the system says (`plugged=80`: on the mains).
    pub fn now() -> Self {
        let told = std::env::var("ULTRON_AROUND").unwrap_or_default();
        let of = |k: &str| told.split_whitespace().find_map(|w| w.strip_prefix(k)?.strip_prefix('=')?.parse::<f64>().ok());
        let free = || sysinfo::System::new().map_or(99.0, |mut s| { s.refresh_memory(); s.available_memory() as f64 / 1024f64.powi(3) });
        Self {
            power: match (of("battery"), of("plugged")) {
                (Some(p), _) => Some(Power { plugged: false, percent: p as u32 }),
                (_, Some(p)) => Some(Power { plugged: true, percent: p as u32 }),
                _ => crate::platform::power(),
            },
            free_gb: of("free").unwrap_or_else(free),
            network: !told.split_whitespace().any(|w| w == "offline") && crate::platform::network(),
        }
    }
}

/// From here a battery is nearly empty: the owner is told once.
const LOW: u32 = 20;
/// Free memory in GB: below the first there is too little, above the second enough again.
const TIGHT: (f64, f64) = (0.7, 1.4);

#[derive(Default)]
struct Now {
    looked: f64,
    look: Option<Look>,
    tight: bool,
    told: bool,
    /// how loud the room was when he last listened, and when that was
    noise: Option<(f32, f64)>,
}
#[derive(Default)]
pub struct Around(Mutex<Now>);

/// How loud he speaks: 1 is as set. `usual`: this room through this microphone on other days (no two microphones are alike).
pub fn loudness(noise: Option<f32>, usual: Option<f32>, hour: u32) -> f32 {
    let over = |times: f32| matches!((noise, usual), (Some(n), Some(u)) if n > 0.006 && n > u * times);
    if over(3.0) { 1.6 } else if (hour >= 22 || hour < 7) && !over(1.6) { 0.55 } else { 1.0 }
}

/// How much bigger or smaller the dashboard is drawn on a screen of this size (in points). It is made for 1280x700 to 2200x1200.
pub fn zoom(w: f64, h: f64) -> f64 {
    if w < 1.0 || h < 1.0 { return 1.0 }
    // (upright, the columns go under the conversation: style.css)
    let (least, best) = if h > w { ((860.0, 1380.0), (1080.0, 1500.0)) } else { ((1280.0, 700.0), (1920.0, 1080.0)) };
    let fit = (w / least.0).min(h / least.1);
    let grow = (w / best.0).min(h / best.1) * 0.9;
    let z = if fit < 1.0 { fit.max(0.55) } else if grow > 1.1 { grow.min(3.0).min(fit) } else { 1.0 };
    (z * 100.0 + 1e-6).floor() / 100.0 // (down: it has to fit)
}

impl Ultron {
    /// Every 20 seconds.
    pub(super) fn around_tick(&self) {
        {
            let mut n = self.around.0.lock();
            if super::now() - n.looked < 19.0 { return }
            n.looked = super::now();
        }
        if self.prefs.get_bool("adapt") { self.adapt(Look::now()) }
    }

    /// Changes what has to be changed for these surroundings.
    pub fn adapt(&self, look: Look) {
        let (before, tight, low) = {
            let mut n = self.around.0.lock();
            n.tight = look.free_gb < if n.tight { TIGHT.1 } else { TIGHT.0 };
            let draining = look.power.filter(|p| !p.plugged);
            let low = draining.filter(|p| p.percent <= LOW && !n.told);
            if low.is_some() { n.told = true } else if draining.is_none() { n.told = false }
            crate::calm::set_saving(draining.is_some());
            (n.look.replace(look.clone()), n.tight, low)
        };
        if let Some(p) = low {
            self.store.add_message("ultron", &format!("The battery is at {} %, sir. I'm saving power: half the processor, fewer pictures a second, and I rest sooner.", p.percent), "system", None, "en");
        }
        if let Some(c) = self.brain.clouds() { c.set_network(look.network) }
        if before.is_none_or(|b| b.network) != look.network {
            println!("[around] {}", if look.network { "the network is back" } else { "no network: this PC answers" });
            // the brain here has to answer now: it wakes up before he is asked
            if !look.network { self.brain.rouse_soon(); }
        }
        if !self.teacher.studying() {
            let little = look.power.is_some_and(|p| !p.plugged && p.percent <= LOW);
            if tight { self.brain.doze_soon(60); } else if little { self.brain.doze_soon(180); }
            if tight || little { self.listener.doze(std::time::Duration::from_secs(120)); }
        }
    }
    /// The setting was turned off: as if nothing was around him.
    pub(super) fn adapt_changed(&self) {
        let on = self.prefs.get_bool("adapt");
        *self.around.0.lock() = Now::default();
        if !on {
            crate::calm::set_saving(false);
            if let Some(c) = self.brain.clouds() { c.set_network(true) }
        }
    }

    /// Before he speaks: louder in a loud room, softer at night.
    pub(super) fn set_loudness(&self, hour: u32) {
        let on = self.prefs.get_bool("adapt");
        if let Some(n) = self.listener.take_noise().filter(|_| on) {
            let mut all = self.rooms();
            all.push(n);
            let from = all.len().saturating_sub(21);
            self.prefs.mark("rooms", json!(all[from..]));
            self.around.0.lock().noise = Some((n, super::now()));
        }
        let noise = self.around.0.lock().noise.filter(|(_, at)| super::now() - at < 600.0).map(|n| n.0);
        // (without the last one: it is what he compares)
        let mut usual = self.rooms();
        if noise.is_some() { usual.pop(); }
        usual.sort_by(f32::total_cmp);
        let usual = (usual.len() >= 3).then(|| usual[usual.len() / 2]);
        self.voice.set_loudness(if on { loudness(noise, usual, hour) } else { 1.0 });
    }
    fn rooms(&self) -> Vec<f32> {
        self.prefs.get("rooms").as_array().map(|a| a.iter().filter_map(|v| v.as_f64().map(|v| v as f32)).collect()).unwrap_or_default()
    }

    /// For the dashboard.
    pub(super) fn around_view(&self) -> Value {
        let n = self.around.0.lock();
        let Some(l) = n.look.as_ref().filter(|_| self.prefs.get_bool("adapt")) else { return json!({}) };
        let battery = l.power.filter(|p| !p.plugged).map(|p| p.percent);
        json!({"battery": battery, "low": battery.is_some_and(|p| p <= LOW), "tight": n.tight, "offline": !l.network})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn louder_in_noise_softer_at_night() {
        assert_eq!(loudness(None, None, 15), 1.0);
        assert_eq!(loudness(Some(0.03), None, 15), 1.0); // this microphone may just be a loud one
        assert_eq!(loudness(Some(0.03), Some(0.004), 15), 1.6);
        assert_eq!(loudness(Some(0.004), Some(0.001), 15), 1.0); // still nearly silent
        assert_eq!(loudness(Some(0.004), Some(0.004), 23), 0.55);
        assert_eq!((loudness(None, None, 3), loudness(None, None, 7)), (0.55, 1.0));
        assert_eq!(loudness(Some(0.03), Some(0.004), 23), 1.6); // a party
    }

    #[test]
    fn every_screen() {
        // the owner's laptop and the usual ones: as before
        for (w, h) in [(1366.0, 768.0), (1280.0, 720.0), (1536.0, 864.0), (1920.0, 1080.0), (1920.0, 1200.0), (2560.0, 1080.0)] { assert_eq!(zoom(w, h), 1.0, "{w}x{h}") }
        for (w, h) in [(800.0, 600.0), (911.0, 512.0), (1024.0, 600.0), (3840.0, 2160.0), (2560.0, 1440.0), (800.0, 1280.0), (1080.0, 1920.0), (1440.0, 2560.0)] {
            let z = zoom(w, h);
            let (cw, ch) = (w / z, h / z);
            if h > w { assert!((750.0..1250.0).contains(&cw) && ch >= 1090.0, "{w}x{h}: {z}") } else { assert!((1270.0..2200.0).contains(&cw) && ch >= 690.0, "{w}x{h}: {z}") }
        }
        assert_eq!((zoom(0.0, 0.0), zoom(320.0, 240.0), zoom(20000.0, 9000.0)), (1.0, 0.55, 3.0));
    }
}
