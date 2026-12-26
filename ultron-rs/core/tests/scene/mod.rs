//! A made-up camera with someone in front of it, for the tests.
use parking_lot::Mutex;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ultron_core::faceid::{made_up, Camera, Eyes, Frame, Look, Parts};
use ultron_core::Ultron;

/// Who is in front of the camera (None: nobody), and which way Ultron asked them to turn.
#[derive(Clone, Default)]
pub struct Scene { pub who: Option<usize>, pub way: Option<String> }
struct Cam;
impl Camera for Cam {
    fn next(&mut self) -> anyhow::Result<Frame> { std::thread::sleep(Duration::from_millis(3)); Ok(Frame { w: 4, h: 4, rgb: vec![128; 48] }) }
}
struct See(Arc<Mutex<Scene>>);
impl Eyes for See {
    fn look(&mut self, _: &Frame) -> anyhow::Result<Option<Look>> {
        let s = self.0.lock().clone();
        let (l, u) = match s.way.as_deref() { Some("left") => (32.0, 0.0), Some("right") => (-32.0, 0.0), Some("up") => (0.0, 34.0), _ => (0.0, 0.0) };
        Ok(s.who.map(|n| made_up::look(l, u, n)))
    }
}

/// Ultron looks at this scene.
pub fn install(u: &Ultron, scene: &Arc<Mutex<Scene>>) {
    let s = scene.clone();
    u.set_face_parts(Parts {
        cameras: Box::new(|| vec!["Webcam".into()]),
        open: Box::new(|n| if n.is_empty() || n == "Webcam" { Ok(Box::new(Cam)) } else { anyhow::bail!("no camera {n}") }),
        eyes: Box::new(move || Ok(Box::new(See(s.clone())))),
        jpeg: Box::new(|_| vec![1, 2, 3]),
        installed: Box::new(|| true),
    });
}

/// The owner, or someone else, does what the dashboard says until it is over.
pub fn follow(u: &Ultron, scene: &Arc<Mutex<Scene>>) -> Value {
    let t = Instant::now();
    loop {
        let v = u.call("face_frame", &[]).unwrap();
        if v["stage"] != "look" { scene.lock().way = None; return v }
        scene.lock().way = v["way"].as_str().map(String::from);
        assert!(t.elapsed() < Duration::from_secs(20), "{v}");
        std::thread::sleep(Duration::from_millis(4));
    }
}
