//! What the chat shows while Ultron thinks, after React Bits' LatticeLoader: nine dots with a light running around them
//! and a stopwatch; then the dots become a check mark ("Done in 1.2s"), a cross ("Failed after") or a square ("Stopped after").
use crate::util::*;
use std::cell::Cell;
use std::rc::Rc;
use web_sys::Element;

/// The place of each dot in the round (the middle one stays dark), the length of a round, and a step in ms.
const ORBIT: [Option<u32>; 9] = [Some(0), Some(1), Some(2), Some(7), None, Some(3), Some(6), Some(5), Some(4)];
const LOOP: u32 = 8;
const STEP: u32 = 108;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    Done,
    Failed,
    Stopped,
}

impl End {
    /// its name for the styles, its words, and its dots
    fn look(self) -> (&'static str, &'static str, &'static [usize]) {
        match self {
            End::Done => ("done", "Done in", &[2, 3, 5, 7]),
            End::Failed => ("failed", "Failed after", &[0, 2, 4, 6, 8]),
            End::Stopped => ("stopped", "Stopped after", &[0, 1, 3, 4]),
        }
    }
}

/// Tenths of a second, as shown: "1.2s", "2m 5.0s".
fn clock(tenths: u64) -> String {
    let s = |t: u64| format!("{}.{}s", t / 10, t % 10);
    if tenths < 600 { s(tenths) } else { format!("{}m {}", tenths / 600, s(tenths % 600)) }
}

/// When each dot lights up. Below zero: the round is already going when it appears.
fn delay(unit: u32) -> i32 {
    (unit * STEP) as i32 - (LOOP * STEP * 2) as i32
}

pub struct Loader {
    root: Element,
    since: f64,
    going: Rc<Cell<bool>>,
}

impl Loader {
    pub fn start() -> Self {
        let root = doc().create_element("div").expect("a div");
        root.set_class_name("ll typing"); // "typing": new messages go above it
        let _ = root.set_attribute("role", "status");
        let run: String = ORBIT.iter().map(|u| match u {
            Some(u) => format!("<i style=\"animation-delay:{}ms\"></i>", delay(*u)),
            None => "<i class=\"hole\"></i>".into(),
        }).collect();
        root.set_inner_html(&format!("<span class=\"ll-grid\" aria-hidden=\"true\" style=\"--ll-cycle:{}ms\"><span class=\"ll-run\">{run}</span><span class=\"ll-mark\">{}</span></span>\
            <span class=\"ll-label\"><span class=\"on\">Thinking</span><span></span></span><span class=\"ll-time\" aria-hidden=\"true\">0.0s</span>", LOOP * STEP, "<i></i>".repeat(9)));
        let me = Loader { root, since: perf_now(), going: Rc::new(Cell::new(true)) };
        let (root, since, going) = (me.root.clone(), me.since, me.going.clone());
        spawn(async move {
            while going.get() {
                paint(&root, since);
                sleep(100).await;
            }
        });
        me
    }

    pub fn element(&self) -> &Element {
        &self.root
    }

    pub fn end(&self, how: End) {
        if !self.going.replace(false) {
            return;
        }
        paint(&self.root, self.since);
        let (class, words, dots) = how.look();
        for (i, dot) in all_in(&self.root, ".ll-mark i").iter().enumerate() {
            toggle(dot, "on", dots.contains(&i));
        }
        let labels = all_in(&self.root, ".ll-label span");
        if let [thinking, ended] = labels.as_slice() {
            ended.set_text_content(Some(words));
            toggle(thinking, "on", false);
            let _ = thinking.set_attribute("aria-hidden", "true");
            toggle(ended, "on", true);
        }
        toggle(&self.root, "typing", false);
        toggle(&self.root, class, true);
        toggle(&self.root, "end", true);
    }
}

fn paint(root: &Element, since: f64) {
    if let Ok(Some(t)) = root.query_selector(".ll-time") {
        t.set_text_content(Some(&clock(((perf_now() - since) / 100.0).max(0.0) as u64)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwatch() {
        assert_eq!([0, 9, 12, 599, 600, 1234].map(clock), ["0.0s", "0.9s", "1.2s", "59.9s", "1m 0.0s", "2m 3.4s"]);
    }

    #[test]
    fn the_light_goes_round_and_the_marks_fit() {
        let mut order: Vec<_> = ORBIT.iter().enumerate().filter_map(|(i, u)| u.map(|u| (u, i))).collect();
        order.sort();
        assert_eq!(order.iter().map(|o| o.1).collect::<Vec<_>>(), [0, 1, 2, 5, 8, 7, 6, 3]);
        assert!(ORBIT.iter().flatten().all(|u| delay(*u) < 0));
        for e in [End::Done, End::Failed, End::Stopped] {
            assert!(e.look().2.iter().all(|d| *d < 9));
        }
    }
}
