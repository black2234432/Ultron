//! The Mac: volume, media keys, screenshots, closing apps (pc.rs), and what the training mode looks at (platform.rs).
use crate::pc::{running_processes, Os};
use crate::platform::{answer_of, home};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_audio::{
    kAudioDevicePropertyMute, kAudioDevicePropertyVolumeScalar, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, AudioObjectGetPropertyData, AudioObjectPropertyAddress, AudioObjectSetPropertyData,
};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{CGEvent, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_foundation::NSPoint;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::ptr::NonNull;

pub struct MacOs;

/// May Ultron press keys and read windows? `ask`: macOS shows its own window about it if not.
pub fn trusted(ask: bool) -> bool {
    // SAFETY: a complete dictionary with the one key this call knows
    unsafe {
        let options = CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(ask)]);
        AXIsProcessTrustedWithOptions(Some(options.as_opaque()))
    }
}

// ------------------------------------------------------------------------------------------------- the sound

/// "The volume" of the device as the Mac's own keys move it (all its channels together).
const WHOLE_VOLUME: u32 = u32::from_be_bytes(*b"vmvc");

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {}

fn sound<T: Copy + Default>(object: u32, selector: u32, scope: u32, element: u32) -> Option<T> {
    let at = AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: element };
    let (mut out, mut size) = (T::default(), size_of::<T>() as u32);
    // SAFETY: `size` is the size of `out`, and both outlive the call
    let r = unsafe { AudioObjectGetPropertyData(object, NonNull::from(&at), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::from(&mut out).cast()) };
    (r == 0 && size as usize == size_of::<T>()).then_some(out)
}
fn set_sound<T: Copy>(object: u32, selector: u32, element: u32, value: T) -> bool {
    let at = AudioObjectPropertyAddress { mSelector: selector, mScope: kAudioObjectPropertyScopeOutput, mElement: element };
    // SAFETY: as above
    unsafe { AudioObjectSetPropertyData(object, NonNull::from(&at), 0, std::ptr::null(), size_of::<T>() as u32, NonNull::from(&value).cast()) == 0 }
}
fn speakers() -> Result<u32, String> {
    sound::<u32>(kAudioObjectSystemObject as u32, kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain)
        .filter(|d| *d != 0).ok_or("this Mac has no speakers".into())
}

// ------------------------------------------------------------------------------------------------- PC control

/// Presses one of the keys with ▶ and ⏭ on them.
fn media(key: isize) -> bool {
    [(0xA, 0xA00), (0xB, 0xB00)].iter().all(|(state, flags)| {
        let e = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::SystemDefined, NSPoint::new(0.0, 0.0), NSEventModifierFlags(*flags), 0.0, 0, None, 8, key << 16 | state << 8, -1);
        let Some(e) = e.and_then(|e| e.CGEvent()) else { return false };
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
        true
    })
}

impl Os for MacOs {
    fn real(&self) -> bool { true }

    fn press(&self, vk: u8) -> bool {
        let key = match vk { 0xB3 => 16, 0xB0 => 17, 0xB1 => 18, _ => return false };
        trusted(true) && media(key)
    }

    fn volume_get(&self) -> Result<(f32, bool), String> {
        let d = speakers()?;
        let get = |s, e| sound::<f32>(d, s, kAudioObjectPropertyScopeOutput, e);
        let v = get(WHOLE_VOLUME, 0).or_else(|| get(kAudioDevicePropertyVolumeScalar, 0)).or_else(|| get(kAudioDevicePropertyVolumeScalar, 1)).ok_or("these speakers have their own volume button")?;
        Ok((v, sound::<u32>(d, kAudioDevicePropertyMute, kAudioObjectPropertyScopeOutput, 0) == Some(1)))
    }
    fn volume_set(&self, scalar: f32) -> Result<(), String> {
        let d = speakers()?;
        let _ = self.volume_mute(false);
        let set = |s, e| set_sound(d, s, e, scalar);
        let both = || { let (l, r) = (set(kAudioDevicePropertyVolumeScalar, 1), set(kAudioDevicePropertyVolumeScalar, 2)); l || r };
        if set(WHOLE_VOLUME, 0) || set(kAudioDevicePropertyVolumeScalar, 0) || both() { Ok(()) } else { Err("these speakers have their own volume button".into()) }
    }
    fn volume_mute(&self, on: bool) -> Result<(), String> {
        if set_sound(speakers()?, kAudioDevicePropertyMute, 0, on as u32) { Ok(()) } else { Err("these speakers can't be muted".into()) }
    }

    fn lock_workstation(&self) -> bool {
        // what the Mac's own "Lock Screen" does; macOS has no public call for it
        // SAFETY: a system library that stays loaded; the function takes nothing and gives an int
        let locked = unsafe {
            let lib = libc::dlopen(c"/System/Library/PrivateFrameworks/login.framework/Versions/Current/login".as_ptr(), libc::RTLD_LAZY);
            let f = if lib.is_null() { std::ptr::null_mut() } else { libc::dlsym(lib, c"SACLockScreenImmediate".as_ptr()) };
            !f.is_null() && std::mem::transmute::<*mut libc::c_void, extern "C" fn() -> i32>(f)() == 0
        };
        locked || answer_of("/usr/bin/pmset", &["displaysleepnow"]).is_some()
    }

    fn screenshot(&self, path: &Path) -> bool {
        // without the owner's yes, macOS gives a picture of the empty desktop: better none
        if !CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess() { return false }
        answer_of("/usr/sbin/screencapture", &["-x", "-t", "png", &path.to_string_lossy()]).is_some() && path.metadata().is_ok_and(|m| m.len() > 0)
    }

    fn running(&self) -> Option<Vec<String>> { running_processes() }

    fn taskkill(&self, name: &str) -> bool {
        let mine: Vec<_> = NSWorkspace::sharedWorkspace().runningApplications().iter()
            .filter(|a| called(a).is_some_and(|(n, p)| n.eq_ignore_ascii_case(name) || Path::new(&p).file_stem().is_some_and(|s| s.eq_ignore_ascii_case(name)))).collect();
        mine.iter().filter(|a| a.terminate()).count() > 0
    }
}

// ------------------------------------------------------------------------------------------------- what the training mode looks at

pub fn idle_seconds() -> f64 {
    // "any input at all" has no name in the library: all bits set
    CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::CombinedSessionState, CGEventType(!0))
}

/// An app's name, and its place (/Applications/Safari.app).
pub fn called(a: &NSRunningApplication) -> Option<(String, String)> {
    let path = a.bundleURL().or_else(|| a.executableURL())?.path()?.to_string();
    let name = a.localizedName().map(|n| n.to_string()).unwrap_or_else(|| Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().into_owned());
    Some((name, path))
}

/// The app the owner is using: (name, place). Its title and what is in it are not read.
pub fn front_app() -> Option<(String, String)> {
    called(&*NSWorkspace::sharedWorkspace().frontmostApplication()?)
}

/// The Mac doesn't go to sleep while he studies (the screen may turn off).
pub fn keep_awake(on: bool) {
    static HELD: Mutex<Option<Child>> = Mutex::new(None);
    let mut held = HELD.lock();
    if let Some(mut c) = held.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    // (ends with Ultron, whatever happens to him)
    if on { *held = std::process::Command::new("/usr/bin/caffeinate").args(["-i", "-w", &std::process::id().to_string()]).spawn().ok(); }
}

/// The laptop's battery. None: there is none.
pub fn power() -> Option<crate::ultron::around::Power> {
    battery(&answer_of("/usr/bin/pmset", &["-g", "batt"])?)
}
fn battery(said: &str) -> Option<crate::ultron::around::Power> {
    let percent = said[..said.find('%')?].rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    Some(crate::ultron::around::Power { plugged: !said.contains("'Battery Power'"), percent })
}

/// Is there a way out of this Mac at all?
pub fn network() -> bool {
    ["-inet", "-inet6"].iter().any(|k| answer_of("/sbin/route", &["-n", "get", k, "default"]).is_some_and(|t| t.contains("interface:")))
}

// ------------------------------------------------------------------------------------------------- opening things

/// Opens a web page, a link ("spotify:"), a file, a folder, or an app by its name.
pub fn open(target: &str) -> bool {
    if target.starts_with('/') || target.contains(':') { return answer_of("/usr/bin/open", &[target]).is_some() }
    target.split('|').any(|name| answer_of("/usr/bin/open", &["-a", name.trim()]).is_some())
}

/// Every app of the Applications folders: (name, place).
pub fn apps() -> Vec<(String, PathBuf)> {
    fn look(dir: &Path, deep: bool, out: &mut Vec<(String, PathBuf)>) {
        for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()) {
            if p.extension().is_some_and(|x| x == "app") {
                out.push((p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p));
            } else if deep && p.is_dir() {
                look(&p, false, out);
            }
        }
    }
    let mut out = vec![];
    for d in [PathBuf::from("/Applications"), "/System/Applications".into(), home().join("Applications")] { look(&d, true, &mut out) }
    out.push(("Finder".into(), "/System/Library/CoreServices/Finder.app".into()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_battery() {
        let of = |t: &str| battery(t).map(|p| (p.plugged, p.percent));
        assert_eq!(of("Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1234567)\t34%; discharging; 2:10 remaining present: true"), Some((false, 34)));
        assert_eq!(of("Now drawing from 'AC Power'\n -InternalBattery-0 (id=1234567)\t12%; charging; 2:10 remaining present: true"), Some((true, 12)));
        assert_eq!(of("Now drawing from 'AC Power'\n"), None); // a Mac mini
    }
    #[test]
    fn the_apps_folder() {
        let a = apps();
        assert!(a.iter().any(|(n, _)| n == "TextEdit") && a.iter().any(|(n, _)| n == "Terminal"), "{a:?}");
    }
}
