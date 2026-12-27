//! The PIN code as a row of slots, after React Bits' CodeSlots: each digit lands with a small spring and the caret
//! glides to the next slot; a wrong code shakes and drains away, the right one closes into a check mark.
//! A PIN has 4 to 8 digits, so the row starts with 4 slots and one more opens when they are full.
//! The real field stays: it lies unseen over the slots, so typing, pasting, arrows and selecting work as everywhere.
use crate::util::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::JsCast;

pub const LEAST: usize = 4;
pub const MOST: usize = 8;
/// ms: before the digits leave after a shake, between two digits, and for one to go
const HOLD: usize = 180;
const CASCADE: usize = 20;
const SETTLE: usize = 300;
/// ms: how long the check mark is shown
const ACCEPTED: u32 = 760;

thread_local! {
    /// for each row, a number that changes with everything that happens to it: a late step sees it is out of date
    static TURN: RefCell<HashMap<&'static str, u32>> = RefCell::default();
    static OPENING: RefCell<Option<&'static str>> = const { RefCell::new(None) };
}

fn turn(sel: &'static str) -> u32 {
    TURN.with(|t| { let mut t = t.borrow_mut(); let n = t.entry(sel).or_default(); *n += 1; *n })
}
fn is_turn(sel: &'static str, n: u32) -> bool {
    TURN.with(|t| t.borrow().get(sel) == Some(&n))
}

/// How many slots to show for so many digits.
fn shown(digits: usize) -> usize {
    (digits + 1).clamp(LEAST, MOST)
}
fn digits_of(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).take(MOST).collect()
}
/// The slot under a click, `x` px from the left edge of a row `width` px wide.
fn slot_at(x: f64, width: f64, digits: usize) -> usize {
    ((x / width.max(1.0) * shown(digits) as f64).max(0.0) as usize).min(digits)
}

fn row(sel: &str) -> Option<web_sys::Element> {
    q(sel)?.closest(".cs").ok().flatten()
}

/// Dresses the field `sel` as slots.
pub fn init(sel: &'static str) {
    let field = el(sel);
    let Ok(cs) = doc().create_element("div") else { return };
    let given = field.class_name();
    cs.set_class_name(&format!("cs {given}"));
    cs.set_inner_html(&format!("<div class=\"cs-row\"><div class=\"cs-cells\" aria-hidden=\"true\">{}</div><span class=\"cs-caret\" aria-hidden=\"true\"><i></i></span>\
        <span class=\"cs-wash\" aria-hidden=\"true\"><svg viewBox=\"0 0 24 24\"><path d=\"M5 12.5l4.6 4.7L19 7.5\"/></svg></span></div><span class=\"cs-sr\" aria-live=\"polite\"></span>",
        (0..MOST).map(|i| format!("<span class=\"cs-slot\" style=\"--i:{i}\"><u></u><b>•</b></span>")).collect::<String>()));
    if let Some(parent) = field.parent_node() {
        let _ = parent.insert_before(&cs, Some(&field));
    }
    field.set_class_name("cs-field");
    let _ = field.set_attribute("maxlength", &MOST.to_string());
    if let Ok(Some(r)) = cs.query_selector(".cs-row") {
        let _ = r.append_child(&field);
    }
    on(sel, "input", move |_| {
        let f = input(sel);
        let (was, now) = (f.value(), digits_of(&f.value()));
        if was != now {
            f.set_value(&now);
        }
        draw(sel);
    });
    for kind in ["keyup", "focus", "blur", "select"] {
        on(sel, kind, move |_| if !busy(sel) { draw(sel) });
    }
    on(sel, "pointerdown", move |e| {
        e.prevent_default();
        let Some(m) = e.dyn_ref::<web_sys::MouseEvent>() else { return };
        let (f, r) = (input(sel), el(sel).get_bounding_client_rect());
        let _ = f.focus();
        let at = slot_at(m.client_x() as f64 - r.left(), r.width(), value(sel).len()) as u32;
        let _ = f.set_selection_range(at, at);
        draw(sel);
    });
    draw(sel);
}

/// In the middle of "wrong" or "right": nothing but a new digit may change the picture.
fn busy(sel: &str) -> bool {
    row(sel).is_some_and(|r| has(&r, "bad") || has(&r, "yes"))
}

pub fn value(sel: &str) -> String {
    digits_of(&input(sel).value())
}

/// Shows what is in the field now.
fn draw(sel: &'static str) {
    turn(sel);
    let Some(cs) = row(sel) else { return };
    let n = value(sel).len();
    let at = input(sel).selection_start().ok().flatten().map_or(n, |a| a as usize).min(n);
    let editing = is_focused(sel);
    for c in ["bad", "yes"] {
        toggle(&cs, c, false);
    }
    toggle(&cs, "edit", editing);
    // the caret stands in an empty slot; on a digit, the slot itself lights up
    toggle(&cs, "type", editing && at == n && n < MOST);
    style(&cs, "--at", &at.min(MOST - 1).to_string());
    style(&cs, "--n", &shown(n).to_string());
    for (i, s) in all_in(&cs, ".cs-slot").iter().enumerate() {
        toggle(s, "in", i < n);
        toggle(s, "cur", editing && i == at);
        toggle(s, "off", i >= shown(n));
        if let Ok(Some(b)) = s.query_selector("b") {
            style(&b, "transition-delay", "");
        }
    }
    say(&cs, &format!("{n} digits entered"));
}

fn say(cs: &web_sys::Element, text: &str) {
    if let Ok(Some(s)) = cs.query_selector(".cs-sr") {
        s.set_text_content(Some(text));
    }
}

/// A key of the pad on the screen: at the caret, as if typed.
pub fn key(sel: &'static str, k: &str) {
    if OPENING.with(|o| o.borrow().is_some()) {
        return;
    }
    let f = input(sel);
    let mut v = value(sel);
    let n = v.len();
    let at = f.selection_start().ok().flatten().map_or(n, |a| a as usize).min(n);
    let to = f.selection_end().ok().flatten().map_or(at, |a| a as usize).clamp(at, n);
    let at = if k == "del" {
        let from = if to > at { at } else { at.saturating_sub(1) };
        v.replace_range(from..to, "");
        from
    } else if k.len() == 1 && digits_of(k) == k && (n < MOST || to > at) {
        v.replace_range(at..to, k);
        at + 1
    } else {
        return;
    };
    f.set_value(&v);
    let _ = f.set_selection_range(at as u32, at as u32);
    draw(sel);
}

/// Empties it; the digits leave one after the other, the last one first.
pub fn clear(sel: &'static str) {
    if !busy(sel) {
        leave(sel, 0);
    }
}

/// The wrong code: a shake, then it empties.
pub fn fail(sel: &'static str) {
    leave(sel, HOLD);
}

fn leave(sel: &'static str, hold: usize) {
    let n = value(sel).len();
    input(sel).set_value("");
    let Some(cs) = row(sel) else { return };
    if n == 0 && hold == 0 {
        return draw(sel);
    }
    draw(sel); // stops what was going on
    let me = turn(sel);
    toggle(&cs, "type", false);
    let slots = all_in(&cs, ".cs-slot");
    for (i, s) in slots.iter().enumerate() {
        toggle(s, "off", i >= shown(n));
        toggle(s, "cur", false);
        toggle(s, "in", false);
        if let Ok(Some(b)) = s.query_selector("b") {
            style(&b, "transition-delay", &format!("{}ms", if i < n { hold + (n - 1 - i) * CASCADE } else { 0 }));
        }
    }
    style(&cs, "--n", &shown(n).to_string());
    if hold > 0 {
        replay(&cs, "bad");
        say(&cs, "Code rejected. Try again.");
    }
    let total = if n == 0 { SETTLE } else { hold + (n - 1) * CASCADE + SETTLE };
    timeout(total as i32, move || {
        if is_turn(sel, me) {
            draw(sel);
        }
    });
}

/// The right code: the slots close into one, with a check mark. Comes back when it has been seen.
pub async fn accept(sel: &'static str) {
    let Some(cs) = row(sel) else { return };
    let me = turn(sel);
    OPENING.with(|o| *o.borrow_mut() = Some(sel));
    for c in ["edit", "type"] {
        toggle(&cs, c, false);
    }
    toggle(&cs, "yes", true);
    say(&cs, "Code accepted");
    sleep(if crate::hud::still() { 250 } else { ACCEPTED }).await;
    OPENING.with(|o| *o.borrow_mut() = None);
    input(sel).set_value("");
    if is_turn(sel, me) {
        draw(sel);
    }
}

/// The check mark is being shown: the lock stays a moment longer.
pub fn opening() -> bool {
    OPENING.with(|o| o.borrow().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_more_when_they_are_full() {
        assert_eq!((0..=8).map(shown).collect::<Vec<_>>(), [4, 4, 4, 4, 5, 6, 7, 8, 8]);
        assert_eq!(digits_of(" 12-34 a5678 90"), "12345678");
    }

    #[test]
    fn a_click_finds_its_slot_but_not_past_the_digits() {
        assert_eq!((slot_at(10.0, 200.0, 3), slot_at(70.0, 200.0, 3), slot_at(199.0, 200.0, 3)), (0, 1, 3));
        assert_eq!((slot_at(199.0, 200.0, 0), slot_at(-5.0, 200.0, 3), slot_at(5.0, 0.0, 2)), (0, 0, 2));
    }
}
