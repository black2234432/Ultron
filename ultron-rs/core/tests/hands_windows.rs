//! On a real Windows desktop: Ultron reads Notepad, types in it, asks before a delete, and sees the result.
//! The "AI" here is a script, so this tests the hands, not the thinking.
#![cfg(windows)]
use std::cell::RefCell;
use std::time::Duration;
use ultron_core::brain::Msg;
use ultron_core::hands::{End, Hands, Helpers};

/// The number of the first line of the screen that has one of `words`.
fn find(screen: &str, words: &[&str]) -> Option<usize> {
    screen.lines().find(|l| l.starts_with('[') && words.iter().any(|w| l.contains(w)))
        .and_then(|l| l[1..].split(']').next()?.parse().ok())
}

#[test]
fn types_in_the_real_notepad() {
    let mut notepad = std::process::Command::new("notepad.exe").spawn().unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let hands = Hands::new();
    assert!(hands.available() && hands.take());
    let seen = RefCell::new(vec![]);
    let think = |m: &[Msg]| -> Result<String, String> {
        let screen = m[1].content.split("--- SCREEN").nth(1).unwrap().to_string();
        println!("--- step {}\n{}", seen.borrow().len() + 1, screen.chars().take(1500).collect::<String>());
        let n = find(&screen, &["] edit", "] document"]);
        seen.borrow_mut().push(screen);
        Ok(match (seen.borrow().len(), n) {
            (_, None) => r#"{"do":"fail","say":"no text field"}"#.to_string(),
            (1, Some(n)) => format!(r#"{{"do":"type","n":{n},"text":"Bonjour é ✓\nline two"}}"#),
            (2, _) => r#"{"do":"keys","keys":"ctrl+a"}"#.into(),
            (3, _) => r#"{"do":"keys","keys":"delete"}"#.into(),
            (4, Some(n)) => format!(r#"{{"do":"type","n":{n},"text":"second try","replace":true}}"#),
            _ => r#"{"do":"done","say":"Written, sir."}"#.into(),
        })
    };
    let end = std::thread::scope(|s| {
        // the owner says yes in the chat while the question is on screen: the box must close by itself
        s.spawn(|| {
            for _ in 0..600 {
                if hands.asking() {
                    std::thread::sleep(Duration::from_millis(700));
                    hands.answer(true);
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        hands.run(&"write in notepad".into(), "en", &Helpers { think: &think, open: &|_| None, web: &|_| {}, question: &|q| println!("asked: {q}"), locked: &|| false })
    });
    // and he sees what the owner does (show.rs)
    let watched = ultron_core::show::try_watch(&mut |l| println!("{l}"));
    let _ = notepad.kill();
    let _ = notepad.wait();
    assert_eq!(end, End::Done("Written, sir.".into()));
    assert_eq!(watched, Ok(()));
    let seen = seen.borrow();
    assert!(seen[0].contains("notepad.exe"), "{}", seen[0]);
    assert!(seen[1].contains("Bonjour é ✓") && seen[1].contains("line two"), "{}", seen[1]);
    assert!(!seen[3].contains("Bonjour"), "the delete was allowed but didn't happen: {}", seen[3]);
    assert!(seen[4].contains("second try"), "{}", seen[4]);
}
