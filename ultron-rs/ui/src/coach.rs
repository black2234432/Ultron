//! The Coach window (the button with the heart): steps, calories, what was eaten, and an idea for the next meal.
//! Everything it shows comes from `coach_get` (ultron-rs/core/src/coaching.rs).
use crate::app::{app, call, state};
use crate::learn::{put, sure};
use crate::util::*;
use serde_json::{json, Value};
use wasm_bindgen::JsCast;

/// 12345 -> "12,345"
fn big(n: f64) -> String {
    let s = format!("{:.0}", n.max(0.0));
    s.chars().enumerate().fold(String::new(), |mut o, (i, c)| {
        if i > 0 && (s.len() - i) % 3 == 0 { o.push(',') }
        o.push(c);
        o
    })
}
fn bar(sel: &str, n: f64, of: f64) {
    set_style(sel, "--at", &format!("{:.0}%", if of > 0.0 { (n / of * 100.0).clamp(0.0, 100.0) } else { 0.0 }));
}

fn render(v: &Value) {
    if !v.is_object() {
        return;
    }
    let (p, known) = (v.at("profile"), v.on("known"));
    let eaten: Vec<f64> = v.list("eaten").iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
    let (kcal, protein) = (eaten.first().copied().unwrap_or(0.0), eaten.get(1).copied().unwrap_or(0.0));
    let goal = p.num("steps");
    let steps = v.at("steps").as_f64();
    set_text("#ccSteps", &steps.map_or("–".into(), big));
    bar("#ccStepsBar", steps.unwrap_or(0.0), goal);
    let row = v.num("row");
    set_text("#ccStepsNote", &match steps {
        None => "Home › My watches, or type \"I walked 6000 steps\"".into(),
        Some(s) if s >= goal => if row > 1.0 { format!("Goal reached, {} days in a row", js_num(row)) } else { "Goal reached".into() },
        Some(s) => format!("{} to go", big(goal - s)),
    });
    set_text("#ccBurned", &v.at("burned").as_f64().map_or("–".into(), big));
    set_text("#ccBurnedNote", &if !known { "Fill in \"About you\"".into() } else {
        v.at("moved").as_f64().map_or("calories at rest so far".into(), |m| format!("calories, {} of them {}", big(m), if v.on("felt") { "counted by your watch" } else { "by moving" }))
    });
    let target = v.at("target").as_f64();
    set_text("#ccEaten", &big(kcal));
    bar("#ccEatenBar", kcal, target.unwrap_or(0.0));
    set_text("#ccEatenNote", &target.map_or("calories".into(), |t| if t - kcal >= 50.0 { format!("calories, {} left of {}", big(t - kcal), big(t)) } else { format!("calories of about {}", big(t)) }));
    let need = v.num("protein");
    set_text("#ccProtein", &format!("{} g", big(protein)));
    bar("#ccProteinBar", protein, need);
    set_text("#ccProteinNote", &if known { format!("of about {} g", big(need)) } else { String::new() });
    set_text("#ccWater", &format!("{:.2} L", v.num("water") / 1000.0).replace("0 L", " L"));

    let foods = v.list("foods");
    put("#ccFoods", if foods.is_empty() { "<p class=\"lr-none\">Nothing yet. Write it above, or just tell me: \"Ultron, I ate a tagine\".</p>".into() } else {
        foods.iter().rev().map(|f| format!("<div class=\"lr-row\" data-id=\"{}\"><span><b>{}</b><small>{} · {} kcal</small></span><button class=\"lr-x\" type=\"button\" title=\"Remove\">✕</button></div>",
            js_num(f.num("id")), esc(&f.str("name")), hhmm(f.num("ts")), big(f.num("kcal")))).collect()
    });
    let idea = v.at("idea");
    toggle(&el("#cchCard"), "cc-has", idea.is_object());
    put("#ccIdea", if idea.is_object() { format!("<b>{}</b><small>{}</small><small>About {} calories, {} g of protein</small>", esc(&idea.str("name")), esc(&idea.str("parts")), big(idea.num("kcal")), big(idea.num("protein"))) }
        else { "<small>I choose a meal for this hour, in a size that fits what's left of your day, without what you never eat.</small>".into() });
    set_text("#ccNext", if idea.is_object() { "Another" } else { "Give me an idea" });

    let week = v.list("week");
    let top = week.iter().map(|d| d.num("steps")).fold(goal, f64::max).max(1.0);
    put("#ccWeek", week.iter().map(|d| {
        let (n, name) = (d.num("steps"), d.str("day"));
        let day = js_sys::Date::new(&format!("{name}T12:00:00").into()).get_day() as usize;
        format!("<div class=\"{}\" title=\"{name}: {} steps\"><span>{}</span><i style=\"--at:{:.0}%\"></i><span>{}</span></div>", if n >= goal { "good" } else { "" }, big(n),
            if n >= 1000.0 { format!("{:.1}k", n / 1000.0) } else if n > 0.0 { big(n) } else { String::new() }, n / top * 100.0, ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"][day % 7])
    }).collect());

    set_text("#ccWhy", match v.str("why").as_str() {
        "young" => "Under 18 I don't make you lose or gain weight: you're still growing.",
        "care" => "I keep your weight steady. Talk to your doctor before any diet.",
        "thin" => "You're already light for your height, so I don't make you lose weight.",
        _ => "",
    });
    for i in all("#cch [data-me]") {
        if doc().active_element().as_ref() == Some(&i) { continue }
        let val = p.at(&data(&i, "me").unwrap_or_default());
        if let Some(s) = i.dyn_ref::<web_sys::HtmlSelectElement>() { s.set_value(&js_string(val)); continue }
        let i = i.unchecked_ref::<web_sys::HtmlInputElement>();
        if i.type_() == "checkbox" { i.set_checked(truthy(val)) } else { i.set_value(&val.as_f64().map_or_else(|| val.as_str().unwrap_or("").into(), |n| if n == 0.0 { String::new() } else { js_num(n) })) }
    }
}

async fn act(method: &'static str, args: Vec<Value>) -> Value {
    let r = call(method, args).await;
    set_text("#ccErr", match r.str("error").as_str() { "" => "", "range" => "THAT NUMBER LOOKS WRONG", "no_meal" => "NO MEAL FITS WHAT YOU NEVER EAT", _ => "THAT DIDN'T WORK" });
    render(r.at("coach"));
    r
}
async fn refresh() {
    if !body_has("cch-open") {
        return;
    }
    render(call("coach_get", vec![]).await.at("coach"));
    clear_timeout(app().coach_timer.get());
    app().coach_timer.set(timeout(5000, || spawn(refresh())));
}
pub fn close() {
    body_remove(&["cch-open"]);
    clear_timeout(app().coach_timer.get());
}

pub fn bind() {
    on("#btnCoach", "click", |_| {
        if !state().on("locked") {
            set_text("#ccErr", "");
            set_text("#ccSaid", "");
            body_add(&["cch-open"]);
            spawn(refresh());
        }
    });
    on("#ccClose", "click", |_| close());
    on("#cch", "click", |e| if target(&e).is_some_and(|t| t.id() == "cch") { close() });
    on("#ccDrink", "click", |_| spawn(async { act("coach_water", vec![json!(250)]).await; }));
    on("#ccNext", "click", |_| spawn(async { act("coach_idea", vec![]).await; }));
    on("#ccAte", "click", |_| spawn(async { act("coach_eat", vec![]).await; }));
    on("#ccWipe", "click", |_| if sure(&el("#ccWipe"), "Forget it all?") { spawn(async { act("coach_wipe", vec![]).await; }) });
    on("#ccFoods", "click", |e| {
        let Some(id) = closest(&e, ".lr-x").and_then(|b| b.closest(".lr-row").ok().flatten()).and_then(|r| data(&r, "id")) else { return };
        spawn(async move { act("coach_remove", vec![json!(id.parse::<i64>().unwrap_or(0))]).await; });
    });
    on_each("#cch [data-me]", "change", |i, _| {
        let key = data(&i, "me").unwrap_or_default();
        let value = if let Some(s) = i.dyn_ref::<web_sys::HtmlSelectElement>() { json!(s.value()) } else {
            let i = i.unchecked_ref::<web_sys::HtmlInputElement>();
            match i.type_().as_str() { "checkbox" => json!(i.checked()), "number" => json!(i.value().parse::<f64>().unwrap_or(0.0)), _ => json!(i.value()) }
        };
        spawn(async move { act("coach_profile", vec![json!({key: value})]).await; });
    });
    on("#cch", "keydown", |e| {
        e.stop_propagation();
        let key = e.unchecked_ref::<web_sys::KeyboardEvent>().key();
        if key == "Escape" { close() }
        if key != "Enter" { return }
        let Some(i) = target(&e).filter(|t| t.tag_name() == "INPUT") else { return };
        if i.id() != "ccFood" { let _ = i.unchecked_ref::<web_sys::HtmlElement>().blur(); return }
        let text = input("#ccFood").value().trim().to_string();
        if text.is_empty() { return }
        e.prevent_default();
        input("#ccFood").set_value("");
        spawn(async move { set_text("#ccSaid", &act("coach_food", vec![json!(text)]).await.str("said")); });
    });
}
