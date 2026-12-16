//! espeak-ng from Rust gives Piper the same phonemes as Piper's own Python phonemizer (golden/phonemes.json).
use serde_json::Value;
use ultron_voice::espeak;

#[test]
fn phonemes_match_piper() {
    let dir = tempfile::tempdir().unwrap();
    espeak::start(dir.path()).expect("espeak-ng starts");
    assert!(dir.path().join("espeak-ng-data").join("en_dict").exists(), "its data was unpacked");
    let cases: Vec<Value> = serde_json::from_str(include_str!("golden/phonemes.json")).unwrap();
    let mut wrong = Vec::new();
    for c in &cases {
        let (voice, text) = (c["voice"].as_str().unwrap(), c["text"].as_str().unwrap());
        let want: Vec<String> = c["sentences"].as_array().unwrap().iter()
            .map(|s| s.as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect()).collect();
        let got: Vec<String> = espeak::phonemize(voice, text).unwrap().iter().map(|s| s.concat()).collect();
        // Piper's Python package carries a newer espeak-ng dictionary that adds "ʲ" when spelling letters
        // ("PIN", "pm": pˌiːʲˌaɪˈɛn); the rest must be identical
        let plain = |v: &[String]| v.iter().map(|s| s.replace('ʲ', "")).collect::<Vec<_>>();
        if plain(&got) != plain(&want) {
            wrong.push(format!("{voice} {text:?}\n  python: {want:?}\n  rust:   {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    assert!(espeak::phonemize("xx-nope", "hi").is_err());
}
