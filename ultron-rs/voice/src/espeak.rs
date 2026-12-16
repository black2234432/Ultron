//! Text to phonemes with espeak-ng, the way Piper does it (piper_tts/phonemize_espeak.py): clause by clause,
//! the clause's punctuation kept (Piper's voices use it for pauses and intonation), one list per sentence,
//! each phoneme split into Unicode code points (NFD).
use anyhow::{anyhow, bail, Context as _};
use espeak_rs_sys as sys;
use parking_lot::Mutex;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

mod data {
    include!(concat!(env!("OUT_DIR"), "/espeak_data.rs"));
}

/// espeak-ng is one global engine: one caller at a time.
static ESPEAK: Mutex<()> = Mutex::new(());
static STARTED: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// Writes the built-in espeak-ng data to `<dir>/espeak-ng-data` (again if this program carries a different one).
pub fn unpack(dir: &Path) -> anyhow::Result<PathBuf> {
    let root = dir.join("espeak-ng-data");
    if data::FILES.is_empty() {
        if root.join("phondata").exists() {
            return Ok(dir.to_path_buf());
        }
        bail!("espeak-ng-data is missing in {}", dir.display());
    }
    let stamp: usize = data::FILES.iter().map(|(_, b)| b.len()).sum();
    let stamp = format!("{} files, {stamp} bytes", data::FILES.len());
    let stamp_file = root.join("ultron.txt");
    if std::fs::read_to_string(&stamp_file).ok().as_deref() != Some(stamp.as_str()) {
        for (name, bytes) in data::FILES {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).with_context(|| format!("couldn't create {}", root.display()))?;
            std::fs::write(&path, bytes).with_context(|| format!("couldn't write {}", path.display()))?;
        }
        std::fs::write(&stamp_file, &stamp)?;
    }
    Ok(dir.to_path_buf())
}

/// Starts espeak-ng once, with its data in `<dir>/espeak-ng-data`.
pub fn start(dir: &Path) -> anyhow::Result<()> {
    let started = STARTED.get_or_init(|| {
        let _lock = ESPEAK.lock();
        let dir = unpack(dir).map_err(|e| format!("{e:#}"))?;
        let path = CString::new(dir.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let rate = unsafe {
            sys::espeak_Initialize(
                sys::espeak_AUDIO_OUTPUT_AUDIO_OUTPUT_SYNCHRONOUS,
                0,
                path.as_ptr(),
                sys::espeakINITIALIZE_DONT_EXIT as i32,
            )
        };
        if rate <= 0 {
            return Err(format!("espeak-ng didn't start (data in {})", dir.display()));
        }
        Ok(dir)
    });
    started.as_ref().map(|_| ()).map_err(|e| anyhow!("{e}"))
}

/// Drops "(en)"-style language-switch marks espeak puts around foreign words.
fn strip_switches(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Phonemes for each sentence of `text`, with the espeak voice `voice` ("en-gb-x-rp", "fr", ...).
pub fn phonemize(voice: &str, text: &str) -> anyhow::Result<Vec<Vec<String>>> {
    STARTED.get().context("espeak-ng isn't started")?.as_ref().map_err(|e| anyhow!("{e}"))?;
    let _lock = ESPEAK.lock();
    let name = CString::new(voice)?;
    if unsafe { sys::espeak_SetVoiceByName(name.as_ptr()) } != sys::espeak_ERROR_EE_OK {
        bail!("espeak-ng has no voice {voice:?}");
    }
    let mut sentences: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in text.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        let c_line = CString::new(line.replace('\0', " "))?;
        let base = c_line.as_ptr();
        let bytes = c_line.as_bytes();
        let mut ptr: *const c_char = base;
        let mut done = 0usize; // bytes of `line` espeak has read
        while !ptr.is_null() {
            let res = unsafe {
                sys::espeak_TextToPhonemes(
                    &mut ptr as *mut *const c_char as *mut *const c_void,
                    sys::espeakCHARS_UTF8 as i32,
                    sys::espeakPHONEMES_IPA as i32,
                )
            };
            if res.is_null() {
                break;
            }
            let phonemes = unsafe { CStr::from_ptr(res) }.to_string_lossy().into_owned();
            // what espeak just read tells which punctuation ended the clause
            let upto = if ptr.is_null() { bytes.len() } else { (ptr as usize - base as usize).min(bytes.len()) };
            let clause = String::from_utf8_lossy(&bytes[done.min(upto)..upto]).into_owned();
            done = upto;
            // espeak reads one word ahead of the clause it returns: leave that out
            let clause = if ptr.is_null() { clause.as_str() } else { clause.trim_end_matches(|c: char| !c.is_whitespace()) };
            let clause = clause.trim_end();
            // "..." is a pause inside the sentence for espeak: no punctuation kept, no new sentence (as in Piper)
            let ellipsis = clause.ends_with("..") || clause.ends_with('…');
            let term = clause.chars().last().filter(|c| !ellipsis && ".?!,:;".contains(*c));
            let end_of_sentence = matches!(term, Some('.' | '?' | '!')) || ptr.is_null();
            let mut p = strip_switches(&phonemes);
            if let Some(t) = term {
                p.push(t);
            }
            if !end_of_sentence {
                p.push(' ');
            }
            current.extend(p.nfd().map(|c| c.to_string()));
            if end_of_sentence {
                sentences.push(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            sentences.push(std::mem::take(&mut current));
        }
    }
    sentences.retain(|s| !s.is_empty());
    Ok(sentences)
}
