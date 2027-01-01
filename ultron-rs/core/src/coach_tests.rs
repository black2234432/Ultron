use super::*;
use chrono::TimeZone;

fn owner() -> Profile { Profile { sex: "m".into(), age: 25.0, cm: 178.0, kg: 78.0, goal: "lose".into(), ..Default::default() } }
fn kcal(text: &str, lang: &str) -> f64 {
    let (f, u) = read_foods(text, lang, &[]);
    assert!(u.is_empty() && !f.is_empty(), "{text}: {f:?} {u:?}");
    f.iter().map(|e| e.has[0]).sum()
}

#[test]
fn the_lists_are_right() {
    for f in FOODS.iter() {
        // the calories agree with what they are made of (fibre and alcohol aside)
        let made = f.per[1] * 4.0 + f.per[2] * 4.0 + f.per[3] * 9.0;
        assert!((made - f.per[0]).abs() <= (f.per[0] * 0.18).max(8.0), "{}: {} kcal, made of {made:.0}", f.en, f.per[0]);
        for n in &f.names { assert!(!n.is_empty(), "{}", f.en) }
    }
    let mut seen = std::collections::HashMap::new();
    for f in FOODS.iter() { for n in &f.names { if let Some(o) = seen.insert(n.clone(), f.en) { assert_eq!(o, f.en, "{n:?} twice") } } }
    // everybody finds something at every meal
    for (diet, avoid) in [("all", ""), ("vegetarian", ""), ("vegan", ""), ("all", "nuts, milk"), ("all", "gluten"), ("vegetarian", "eggs"), ("vegan", "gluten, nuts")] {
        let p = Profile { diet: diet.into(), avoid: avoid.into(), ..owner() };
        for c in ['b', 'l', 's', 'd'] { assert!(idea(&p, c, 500.0, false, &[], "en").is_some(), "{diet} without {avoid}: {c}") }
    }
}

#[test]
fn foods_are_read() {
    for (t, lang, least, most) in [("2 eggs and a slice of bread", "en", 230.0, 270.0), ("deux oeufs et du pain", "fr", 300.0, 330.0), ("150 g of chicken with rice", "en", 470.0, 490.0), ("200g de riz", "fr", 255.0, 265.0),
        ("a bowl of harira, three dates and a glass of milk", "en", 380.0, 420.0), ("un tajine de poulet avec du pain", "fr", 580.0, 620.0), ("half a pizza", "en", 510.0, 530.0), ("2 slices of pizza", "en", 560.0, 580.0),
        ("un café au lait et un pain au chocolat", "fr", 390.0, 420.0), ("une pomme, une banane", "fr", 180.0, 195.0), ("thé à la menthe", "fr", 40.0, 55.0), ("a can of coke", "en", 130.0, 145.0), ("1,5 l de lait", "fr", 700.0, 730.0),
        ("une pomme de terre", "fr", 170.0, 180.0), ("grilled chicken and fries", "en", 700.0, 725.0), ("a glass of water", "en", 0.0, 0.0)] {
        let n = kcal(t, lang);
        assert!((least..=most).contains(&n), "{t}: {n}");
    }
    let (f, u) = read_foods("eggs and a quiche lorraine", "en", &[]);
    assert!(f.len() == 1 && u == ["quiche lorraine"], "{f:?} {u:?}");
    assert_eq!(read_foods("an apple pie", "en", &[]).1, ["apple pie"], "not an apple");
    let own = vec![(words("quiche lorraine"), "quiche lorraine".to_string(), 410.0)];
    assert_eq!(read_foods("2 quiche lorraine", "en", &own).0[0].has[0], 820.0);
    assert_eq!(read_foods("a glass of water", "en", &[]).0[0].water, 250.0);
}

#[test]
fn what_is_said() {
    use Said::*;
    let eat = |s: &str| matches!(read(s), Some(Ate(..)));
    for s in ["I ate 2 eggs", "I just had a coffee", "for lunch I had couscous", "j'ai mangé un tajine ce midi", "J’ai bu un café", "ce matin j'ai pris un croissant", "I've eaten a pizza for dinner"] { assert!(eat(s), "{s}: {:?}", read(s)) }
    assert_eq!(read("j'ai mangé un tajine hier soir"), Some(Ate("un tajine".into(), true, true)));
    assert_eq!(read("I walked 8,432 steps today"), Some(Steps(8432.0)));
    assert_eq!(read("j'ai fait 10k pas"), Some(Steps(10000.0)));
    assert_eq!(read("my step goal is 9000"), Some(Goal(9000.0)));
    assert_eq!(read("mon objectif est de 12 000 pas"), Some(Goal(12000.0)));
    assert_eq!(read("je pèse 77,5 kg"), Some(Weight(77.5)));
    assert!(matches!(read("I weigh 170 pounds"), Some(Weight(x)) if (x - 77.1).abs() < 0.1));
    assert!(matches!(read("I ran for 30 minutes"), Some(Did(s, m)) if s.en == "running" && m == 30.0));
    assert!(matches!(read("j'ai fait 1h30 de vélo"), Some(Did(s, m)) if s.en == "cycling" && m == 90.0));
    assert!(matches!(read("je me suis entraîné 20 minutes"), Some(Did(s, m)) if s.en == "training" && m == 20.0));
    assert_eq!(read("j'ai brûlé 300 calories"), Some(Burned(300.0)));
    assert_eq!(read("a quiche is 410 calories"), Some(Worth("quiche".into(), 410.0)));
    for (s, w) in [("what should I eat?", Eat), ("qu'est-ce que je peux manger ce soir ?", Eat), ("J'ai faim", Eat), ("something else", Another), ("je l'ai mangé", EatIt), ("I ate it", EatIt), ("plan my meals for today", Plan), ("fais-moi un menu", Plan),
        ("give me a workout", Train), ("propose-moi une séance de sport", Train), ("how many steps have I done?", HowSteps), ("combien de pas j'ai fait ?", HowSteps), ("how many calories have I burned", HowCalories), ("combien de calories il me reste ?", HowCalories),
        ("how is my day going?", HowDay), ("mon bilan", HowDay), ("bilan de la semaine", HowWeek), ("undo my last meal", Undo), ("efface le dernier repas", Undo), ("am I eating enough protein?", Ask), ("est-ce que je mange assez de protéines ?", Ask)] {
        assert_eq!(read(s), Some(w), "{s}");
    }
    // other talk is left alone
    for s in ["what's the weather?", "play some music", "open Spotify", "set a 5 minute timer", "remind me to buy milk", "remind me to eat at 8", "turn on the lights", "how tall is the Eiffel Tower?", "why are there tides?", "what are the steps to install Blender?",
        "delete the last message", "search the web for healthy recipes", "undo", "I worked for 30 minutes", "quel temps fait-il ?", "ouvre Steam", "this step is hard", "the weight of the sun", "walk me through this code"] {
        assert_eq!(read(s), None, "{s}");
    }
}

#[test]
fn numbers_from_a_watch() {
    for (s, whole, n) in [("8432", true, 8432.0), ("8 432", true, 8432.0), ("8,432 count", true, 8432.0), ("8.432", true, 8432.0), ("8\u{202f}432 pas", true, 8432.0), ("8432.5", true, 8432.5), ("412.713", false, 412.713), ("412,7 kcal", false, 412.7),
        ("1,204.55 kcal", false, 1204.55), ("1.204,5", false, 1204.5), ("1,204", false, 1204.0), ("12,345,678", true, 12345678.0), ("120\n80\n\n4", true, 204.0), ("0", true, 0.0)] {
        assert!((watch_number(s, whole).unwrap() - n).abs() < 0.001, "{s}: {:?}", watch_number(s, whole));
    }
    assert!(watch_number("no data", true).is_none() && watch_number("", true).is_none());
}

#[test]
fn careful_with_the_body() {
    let p = owner();
    assert!((p.rest() - 1772.5).abs() < 0.1);
    let day = p.target(Some(400.0), true);
    let same = Profile { goal: "keep".into(), ..p.clone() }.target(Some(400.0), true);
    assert!(same - day <= 500.0 && same > day && day >= p.rest() - 5.0, "{day} {same}");
    // no diet for the young, the thin, the ill
    for (q, why) in [(Profile { age: 15.0, ..p.clone() }, "young"), (Profile { care: true, ..p.clone() }, "care"), (Profile { kg: 60.0, ..p.clone() }, "thin")] { assert_eq!(q.aim(), ("keep", why)) }
    for kg in [45.0, 60.0, 90.0, 150.0] { for sex in ["m", "f", ""] { for age in [18.0, 40.0, 80.0] {
        let q = Profile { kg, sex: sex.into(), age, ..p.clone() };
        for a in [None, Some(0.0), Some(900.0)] { assert!(q.target(a, true) >= q.rest().max(1200.0) - 5.0 || q.aim().0 == "keep", "{q:?}") }
    } } }
    // a big lunch doesn't forbid dinner
    assert!(room(-300.0, 2200.0, 'd') > 400.0);
    assert!((9000.0..11000.0).contains(&(400.0 / p.steps_kcal(1.0))) || (200.0..320.0).contains(&p.steps_kcal(10_000.0)), "{}", p.steps_kcal(10_000.0));
}

#[test]
fn the_notebook() {
    let d = tempfile::tempdir().unwrap();
    let c = Coach::open(d.path()).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 5, 20).unwrap();
    let k = key(today);
    assert!(c.target(&c.profile(), today).is_none());
    assert!(c.set_profile(&owner()) && !c.set_profile(&Profile { cm: 20.0, ..owner() }));
    c.ate(&k, 1.0, &read_foods("2 eggs and bread", "en", &[]).0);
    c.ate(&k, 2.0, &read_foods("a banana and a glass of water", "en", &[]).0);
    let day = c.day(&k);
    assert!(day.meals == 2 && day.water == 250.0 && (400.0..450.0).contains(&day.eaten[0]), "{day:?}");
    assert_eq!(c.undo(&k).as_deref(), Some("banana"));
    assert_eq!(c.undo(&k).as_deref(), Some("2 eggs, bread"));
    assert!(c.undo(&k).is_none());
    // a run is in the steps already, the watch knows best
    c.trained(&k, "running", 200.0, true);
    c.trained(&k, "tennis", 100.0, false);
    let p = owner();
    assert_eq!(c.day(&k).moved(&p), Some((300.0, false)));
    c.counted(&k, Some(10_000.0), None);
    assert!((c.day(&k).moved(&p).unwrap().0 - p.steps_kcal(10_000.0).max(200.0) - 100.0).abs() < 0.1);
    c.counted(&k, None, Some(420.0));
    assert_eq!(c.day(&k).moved(&p), Some((420.0, true)));
    for i in 1..4 { c.counted(&key(today - Duration::days(i)), Some(9000.0), None) }
    assert_eq!((c.row(today, 8000.0), c.row(today, 9500.0), c.week(today).len()), (4, 1, 7));
    c.wipe();
    assert!(c.day(&k).steps.is_none() && !c.profile().known());
}

#[test]
fn ideas_change_and_fit() {
    let p = owner();
    let mut lately = vec![];
    for _ in 0..6 {
        let i = idea(&p, 'd', 700.0, true, &lately, "fr").unwrap();
        assert!(!lately.contains(&i.id) && (450.0..850.0).contains(&i.kcal), "{i:?}");
        lately.insert(0, i.id);
        println!("{i:?}");
    }
    let at = |h| Local.with_ymd_and_hms(2026, 5, 20, h, 0, 0).unwrap();
    assert_eq!([8, 13, 16, 20, 1].map(|h| slot(&at(h))), ['b', 'l', 's', 'd', 'd']);
}
