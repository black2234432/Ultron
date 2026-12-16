//! The real sound device opens, plays the queue to the end, and clear() stops it.
//! Needs a sound device: set ULTRON_TEST_SPEAKERS=1 (skipped otherwise). The callback itself is tested in
//! speakers.rs (a device like ALSA's "null" plays faster than real time, so timing isn't checked here).
use std::time::{Duration, Instant};
use ultron_core::voice::{Player, OUT_SR};
use ultron_voice::speakers::Speakers;

#[test]
fn speakers_play_and_stop() {
    if std::env::var_os("ULTRON_TEST_SPEAKERS").is_none() {
        eprintln!("ULTRON_TEST_SPEAKERS not set: skipped");
        return;
    }
    let sp = Speakers::new().expect("speakers");
    let tone: Vec<f32> = (0..OUT_SR as usize).map(|i| 0.5 * (i as f32 * 440.0 * std::f32::consts::TAU / OUT_SR as f32).sin()).collect();
    let t = Instant::now();
    sp.push(tone.clone());
    assert!(sp.busy());
    while sp.busy() {
        assert!(t.elapsed() < Duration::from_secs(5), "one second of sound never finished");
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("[speakers] 1.0 s of sound played in {:.2} s", t.elapsed().as_secs_f32());
    sp.push(tone);
    std::thread::sleep(Duration::from_millis(200));
    sp.clear();
    assert!(!sp.busy());
    assert_eq!(sp.level(), 0.0);
}
