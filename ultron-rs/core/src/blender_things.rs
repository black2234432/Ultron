//! Ready-made models with the right proportions, so that "make a table in Blender" needs no AI, and the small brain on
//! this PC only has to choose and place them. In metres, standing on the floor (z = 0), the front towards -Y.
use serde_json::{json, Value};

/// (its name, what the owner may say, its main colour)
const THINGS: &[(&str, &str, &str)] = &[
    ("table", "desk|bureau", "#8a5a2b"), ("chair", "chaise", "#8a5a2b"), ("stool", "tabouret", "#8a5a2b"), ("bench", "banc", "#8a5a2b"),
    ("bed", "lit", "#4a6fa8"), ("sofa", "couch|canapé", "#7a3a3a"), ("shelf", "bookshelf|bookcase|étagère|bibliothèque", "#8a5a2b"),
    ("lamp", "lampe|lampadaire", "#303030"), ("house", "maison|home|cabin|cabane", "#e8d8b0"), ("castle", "château", "#9a9a94"),
    ("tree", "arbre", "#2f7d32"), ("pine", "sapin|fir", "#1f5a30"), ("snowman", "bonhomme de neige", "#f4f7fa"), ("car", "voiture|automobile", "#c01818"),
    ("rocket", "fusée|spaceship", "#e8e8ec"), ("robot", "android", "#8a94a0"), ("sword", "épée", "#c8ccd4"), ("mug", "cup|tasse", "#d8d8d8"), ("stairs", "staircase|escalier", "#a09a90"),
];

pub fn names() -> String {
    THINGS.iter().map(|t| t.0).collect::<Vec<_>>().join("|")
}
pub fn named(w: &str) -> Option<&'static str> {
    let find = |w: &str| THINGS.iter().find(|t| t.0 == w || t.1.split('|').any(|n| n == w)).map(|t| t.0);
    let w = w.trim().to_lowercase();
    find(&w).or_else(|| find(w.strip_suffix('s')?))
}

/// The word for a part, as it is named in the models ("toit" -> "roof").
pub fn part(w: &str) -> Option<&'static str> {
    Some(match w.strip_suffix('s').filter(|w| w.len() > 2).unwrap_or(w) {
        "roof" | "toit" => "roof", "door" | "porte" => "door", "window" | "fenêtre" => "window", "wall" | "mur" => "wall", "chimney" | "cheminée" => "chimney",
        "leg" | "pied" | "patte" => "leg", "seat" | "assise" => "seat", "top" | "plateau" => "top", "wheel" | "roue" => "wheel", "trunk" | "tronc" => "trunk",
        "leave" | "leaf" | "feuille" | "feuillage" => "leaves", "hat" | "chapeau" => "hat", "nose" | "nez" => "nose", "eye" | "oeil" | "yeux" => "eye",
        "blade" | "lame" => "blade", "handle" | "poignée" => "handle", "pillow" | "oreiller" => "pillow", "back" | "dossier" => "back", "fin" | "aileron" => "fin", "shade" | "abat-jour" => "shade",
        _ => return None,
    })
}

struct Parts(Vec<Value>);
impl Parts {
    fn put(&mut self, shape: &str, name: &str, at: [f64; 3], size: [f64; 3], color: &str) -> &mut Value {
        self.0.push(json!({"do": "add", "shape": shape, "name": name, "at": at, "size": size, "color": color}));
        self.0.last_mut().unwrap()
    }
    fn legs(&mut self, x: f64, y: f64, h: f64, w: f64, color: &str) {
        for (i, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
            self.put("cube", &format!("Leg {}", i + 1), [sx * x, sy * y, h / 2.0], [w, w, h], color);
        }
    }
    /// A roof with a ridge along X.
    fn roof(&mut self, w: f64, d: f64, z: f64, h: f64, color: &str) {
        let (x, y) = (w / 2.0, d / 2.0);
        self.0.push(json!({"do": "add", "shape": "mesh", "name": "Roof", "at": [0, 0, z], "color": color,
            "points": [[-x, -y, 0], [x, -y, 0], [x, y, 0], [-x, y, 0], [-x, 0, h], [x, 0, h]], "faces": [[0, 1, 5, 4], [2, 3, 4, 5], [0, 4, 3], [1, 2, 5], [0, 3, 2, 1]]}));
    }
}

/// The parts of a ready-made model.
pub fn parts(thing: &str, color: Option<&str>) -> Option<Vec<Value>> {
    let c = color.unwrap_or(THINGS.iter().find(|t| t.0 == thing)?.2);
    let (dark, wood, glass) = ("#202020", "#6b431f", "#9fc8e8");
    let mut p = Parts(vec![]);
    match thing {
        "table" => {
            p.put("cube", "Top", [0.0, 0.0, 0.73], [1.4, 0.8, 0.05], c);
            p.legs(0.63, 0.33, 0.705, 0.07, c);
        }
        "chair" => {
            p.put("cube", "Seat", [0.0, 0.0, 0.45], [0.45, 0.45, 0.05], c);
            p.legs(0.195, 0.195, 0.425, 0.045, c);
            for (i, x) in [-0.195, 0.195].into_iter().enumerate() {
                p.put("cube", &format!("Back post {}", i + 1), [x, 0.2, 0.7], [0.045, 0.045, 0.5], c);
            }
            for (i, z) in [0.62, 0.76, 0.9].into_iter().enumerate() {
                p.put("cube", &format!("Back {}", i + 1), [0.0, 0.2, z], [0.4, 0.025, 0.08], c);
            }
        }
        "stool" => {
            p.put("cylinder", "Seat", [0.0, 0.0, 0.62], [0.36, 0.36, 0.05], c);
            p.legs(0.11, 0.11, 0.6, 0.04, c);
        }
        "bench" => {
            for (i, y) in [-0.14, 0.0, 0.14].into_iter().enumerate() {
                p.put("cube", &format!("Seat {}", i + 1), [0.0, y, 0.45], [1.5, 0.12, 0.04], c);
            }
            p.legs(0.65, 0.15, 0.43, 0.07, c);
        }
        "bed" => {
            p.put("cube", "Frame", [0.0, 0.0, 0.2], [1.6, 2.05, 0.2], wood);
            p.legs(0.74, 0.96, 0.1, 0.08, wood);
            p.put("cube", "Mattress", [0.0, 0.0, 0.4], [1.5, 1.95, 0.2], "#f0f0f0");
            p.put("cube", "Blanket", [0.0, -0.3, 0.44], [1.56, 1.38, 0.16], c);
            for (i, x) in [-0.38, 0.38].into_iter().enumerate() {
                p.put("cube", &format!("Pillow {}", i + 1), [x, 0.7, 0.55], [0.6, 0.38, 0.12], "#ffffff");
            }
            p.put("cube", "Back", [0.0, 1.05, 0.55], [1.6, 0.06, 1.1], wood);
        }
        "sofa" => {
            p.put("cube", "Seat", [0.0, 0.0, 0.25], [1.9, 0.85, 0.3], c);
            p.put("cube", "Back", [0.0, 0.34, 0.6], [1.9, 0.18, 0.5], c);
            for (i, x) in [-0.94, 0.94].into_iter().enumerate() {
                p.put("cube", &format!("Arm {}", i + 1), [x, 0.0, 0.36], [0.18, 0.86, 0.52], c);
            }
            for (i, x) in [-0.42, 0.42].into_iter().enumerate() {
                p.put("cube", &format!("Pillow {}", i + 1), [x, -0.06, 0.46], [0.8, 0.66, 0.14], c);
            }
            p.legs(0.9, 0.36, 0.1, 0.06, dark);
        }
        "shelf" => {
            for (i, x) in [-0.44, 0.44].into_iter().enumerate() {
                p.put("cube", &format!("Side {}", i + 1), [x, 0.0, 0.9], [0.03, 0.3, 1.8], c);
            }
            p.put("cube", "Back", [0.0, 0.145, 0.9], [0.86, 0.01, 1.8], c);
            for i in 0..5 {
                p.put("cube", &format!("Board {}", i + 1), [0.0, 0.0, 0.05 + i as f64 * 0.433], [0.86, 0.29, 0.03], c);
            }
        }
        "lamp" => {
            p.put("cylinder", "Base", [0.0, 0.0, 0.02], [0.3, 0.3, 0.04], c);
            p.put("cylinder", "Pole", [0.0, 0.0, 0.72], [0.03, 0.03, 1.4], c);
            p.put("sphere", "Bulb", [0.0, 0.0, 1.45], [0.12, 0.12, 0.12], "#fff0c8")["glow"] = json!(12);
            p.put("cone", "Shade", [0.0, 0.0, 1.6], [0.44, 0.44, 0.3], "#f0e4c8");
        }
        "house" => {
            p.put("cube", "Walls", [0.0, 0.0, 1.5], [5.0, 4.0, 3.0], c);
            p.roof(5.7, 4.8, 3.0, 1.8, "#a03020");
            p.put("cube", "Door", [0.0, -2.0, 1.0], [0.95, 0.1, 2.0], wood);
            p.put("sphere", "Door handle", [0.35, -2.07, 1.0], [0.08, 0.08, 0.08], "#e0b040");
            for (i, x) in [-1.6, 1.6].into_iter().enumerate() {
                p.put("cube", &format!("Window frame {}", i + 1), [x, -2.0, 1.7], [1.1, 0.08, 1.1], "#ffffff");
                p.put("cube", &format!("Window {}", i + 1), [x, -2.03, 1.7], [0.95, 0.08, 0.95], glass)["rough"] = json!(0.1);
            }
            p.put("cube", "Chimney", [1.5, 0.9, 4.2], [0.5, 0.5, 1.6], "#7a4030");
        }
        "castle" => {
            p.put("cube", "Wall", [0.0, 0.0, 2.0], [8.0, 6.0, 4.0], c);
            for (i, (x, y)) in [(-4.0, -3.0), (4.0, -3.0), (4.0, 3.0), (-4.0, 3.0)].into_iter().enumerate() {
                p.put("cylinder", &format!("Tower {}", i + 1), [x, y, 3.0], [2.2, 2.2, 6.0], c);
                p.put("cone", &format!("Roof {}", i + 1), [x, y, 7.2], [2.7, 2.7, 2.4], "#7a2828");
            }
            for i in 0..5 {
                p.put("cube", &format!("Battlement {}", i + 1), [-2.4 + i as f64 * 1.2, -2.8, 4.3], [0.6, 0.4, 0.6], c);
            }
            p.put("cube", "Door", [0.0, -3.0, 1.25], [1.8, 0.2, 2.5], wood);
        }
        "tree" => {
            p.put("cylinder", "Trunk", [0.0, 0.0, 0.9], [0.35, 0.35, 1.8], wood);
            for (i, (x, y, z, s)) in [(0.0, 0.0, 2.7, 2.0), (-0.65, 0.15, 2.3, 1.4), (0.65, -0.1, 2.35, 1.45), (0.05, -0.55, 2.2, 1.3)].into_iter().enumerate() {
                p.put("sphere", &format!("Leaves {}", i + 1), [x, y, z], [s, s, s * 0.9], c)["rough"] = json!(0.9);
            }
        }
        "pine" => {
            p.put("cylinder", "Trunk", [0.0, 0.0, 0.35], [0.3, 0.3, 0.7], wood);
            for (i, (z, w)) in [(1.2, 1.9), (2.0, 1.5), (2.75, 1.05)].into_iter().enumerate() {
                p.put("cone", &format!("Leaves {}", i + 1), [0.0, 0.0, z], [w, w, 1.3], c)["rough"] = json!(0.9);
            }
        }
        "snowman" => {
            for (name, z, s) in [("Body", 0.5, 1.1), ("Chest", 1.25, 0.8), ("Head", 1.82, 0.55)] {
                p.put("sphere", name, [0.0, 0.0, z], [s, s, s], c)["rough"] = json!(0.8);
            }
            p.put("cone", "Nose", [0.0, -0.38, 1.82], [0.08, 0.08, 0.3], "#f07010")["rot"] = json!([90, 0, 0]);
            for (i, x) in [-0.1, 0.1].into_iter().enumerate() {
                p.put("sphere", &format!("Eye {}", i + 1), [x, -0.24, 1.92], [0.06, 0.06, 0.06], "#080808");
            }
            for (i, z) in [1.1, 1.28, 1.46].into_iter().enumerate() {
                p.put("sphere", &format!("Button {}", i + 1), [0.0, -0.39 + (z - 1.25f64).abs() * 0.3, z], [0.07, 0.07, 0.07], "#080808");
            }
            p.put("cylinder", "Hat brim", [0.0, 0.0, 2.05], [0.62, 0.62, 0.04], dark);
            p.put("cylinder", "Hat", [0.0, 0.0, 2.22], [0.4, 0.4, 0.34], dark);
            for (i, x) in [-0.62, 0.62].into_iter().enumerate() {
                p.put("cylinder", &format!("Arm {}", i + 1), [x, 0.0, 1.42], [0.04, 0.04, 0.65], wood)["rot"] = json!([0, if x < 0.0 { -60 } else { 60 }, 0]);
            }
        }
        "car" => {
            p.put("cube", "Body", [0.0, 0.0, 0.62], [4.2, 1.75, 0.55], c)["rough"] = json!(0.2);
            // the cabin is narrower at the top
            p.0.push(json!({"do": "add", "shape": "mesh", "name": "Windows", "at": [0.15, 0, 0.89], "color": "#18222c", "rough": 0.08,
                "points": [[-1.25, -0.8, 0], [1.2, -0.8, 0], [1.2, 0.8, 0], [-1.25, 0.8, 0], [-0.65, -0.66, 0.52], [0.75, -0.66, 0.52], [0.75, 0.66, 0.52], [-0.65, 0.66, 0.52]],
                "faces": [[0, 1, 2, 3], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]]}));
            p.put("cube", "Roof", [0.2, 0.0, 1.43], [1.45, 1.36, 0.06], c)["rough"] = json!(0.2);
            for (i, (x, y)) in [(-1.3, -0.82), (1.3, -0.82), (1.3, 0.82), (-1.3, 0.82)].into_iter().enumerate() {
                p.put("cylinder", &format!("Wheel {}", i + 1), [x, y, 0.34], [0.68, 0.68, 0.24], "#141414")["rot"] = json!([90, 0, 0]);
                p.put("cylinder", &format!("Rim {}", i + 1), [x, y, 0.34], [0.36, 0.36, 0.27], "#c8c8c8")["rot"] = json!([90, 0, 0]);
            }
            for (i, y) in [-0.62, 0.62].into_iter().enumerate() {
                p.put("cube", &format!("Headlight {}", i + 1), [-2.1, y, 0.68], [0.06, 0.32, 0.16], "#fff8e0")["glow"] = json!(3);
                p.put("cube", &format!("Tail light {}", i + 1), [2.1, y, 0.68], [0.06, 0.32, 0.14], "#d00808")["glow"] = json!(2);
            }
        }
        "rocket" => {
            p.put("cylinder", "Body", [0.0, 0.0, 2.2], [1.0, 1.0, 3.0], c)["rough"] = json!(0.3);
            p.put("cone", "Tip", [0.0, 0.0, 4.3], [1.0, 1.0, 1.2], "#c01818");
            p.put("cylinder", "Engine", [0.0, 0.0, 0.55], [0.6, 0.6, 0.4], dark);
            p.put("sphere", "Window", [0.0, -0.44, 2.9], [0.42, 0.2, 0.42], glass)["rough"] = json!(0.05);
            for (i, (x, y)) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)].into_iter().enumerate() {
                let q = |r: f64, z: f64, w: f64| json!([x * r - y * w, y * r + x * w, z]);
                p.0.push(json!({"do": "add", "shape": "mesh", "name": format!("Fin {}", i + 1), "at": [0, 0, 0], "color": "#c01818",
                    "points": [q(0.45, 0.8, -0.04), q(1.0, 0.0, -0.04), q(1.0, 0.7, -0.04), q(0.45, 1.8, -0.04), q(0.45, 0.8, 0.04), q(1.0, 0.0, 0.04), q(1.0, 0.7, 0.04), q(0.45, 1.8, 0.04)],
                    "faces": [[0, 1, 2, 3], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]]}));
            }
        }
        "robot" => {
            p.put("cube", "Body", [0.0, 0.0, 1.05], [0.7, 0.4, 0.8], c)["metal"] = json!(0.6);
            p.put("cylinder", "Neck", [0.0, 0.0, 1.5], [0.16, 0.16, 0.14], dark);
            p.put("cube", "Head", [0.0, 0.0, 1.76], [0.46, 0.4, 0.4], c)["metal"] = json!(0.6);
            for (i, x) in [-0.11, 0.11].into_iter().enumerate() {
                p.put("sphere", &format!("Eye {}", i + 1), [x, -0.2, 1.8], [0.1, 0.06, 0.1], "#ff2010")["glow"] = json!(8);
            }
            p.put("cylinder", "Antenna", [0.0, 0.0, 2.05], [0.03, 0.03, 0.2], dark);
            p.put("sphere", "Antenna tip", [0.0, 0.0, 2.17], [0.08, 0.08, 0.08], "#ff2010")["glow"] = json!(8);
            for (i, x) in [-1.0, 1.0].into_iter().enumerate() {
                let n = i + 1;
                p.put("sphere", &format!("Shoulder {n}"), [x * 0.42, 0.0, 1.34], [0.22, 0.22, 0.22], dark);
                p.put("cylinder", &format!("Arm {n}"), [x * 0.44, 0.0, 1.0], [0.14, 0.14, 0.6], c)["metal"] = json!(0.6);
                p.put("sphere", &format!("Hand {n}"), [x * 0.44, 0.0, 0.66], [0.18, 0.18, 0.18], dark);
                p.put("cylinder", &format!("Leg {n}"), [x * 0.19, 0.0, 0.37], [0.18, 0.18, 0.58], c)["metal"] = json!(0.6);
                p.put("cube", &format!("Foot {n}"), [x * 0.19, -0.05, 0.05], [0.24, 0.4, 0.1], dark);
            }
        }
        "sword" => {
            p.0.push(json!({"do": "add", "shape": "mesh", "name": "Blade", "at": [0, 0, 0.3], "color": c, "metal": 1, "rough": 0.2,
                "points": [[-0.03, 0, 0], [0, -0.008, 0], [0.03, 0, 0], [0, 0.008, 0], [-0.025, 0, 0.75], [0, -0.007, 0.75], [0.025, 0, 0.75], [0, 0.007, 0.75], [0, 0, 0.9]],
                "faces": [[0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7], [4, 5, 8], [5, 6, 8], [6, 7, 8], [7, 4, 8], [0, 3, 2, 1]]}));
            p.put("cube", "Guard", [0.0, 0.0, 0.29], [0.24, 0.04, 0.03], "#c89830")["metal"] = json!(1);
            p.put("cylinder", "Handle", [0.0, 0.0, 0.17], [0.035, 0.035, 0.22], "#3a2010");
            p.put("sphere", "Pommel", [0.0, 0.0, 0.04], [0.06, 0.06, 0.06], "#c89830")["metal"] = json!(1);
        }
        "mug" => {
            // a round wall with a floor: 32 sides, seen from the inside too
            let ring = |r: f64, z: f64| (0..32).map(move |i| { let a = i as f64 * std::f64::consts::TAU / 32.0; json!([r * a.cos(), r * a.sin(), z]) });
            let points: Vec<Value> = ring(0.04, 0.0).chain(ring(0.04, 0.1)).chain(ring(0.035, 0.1)).chain(ring(0.035, 0.006)).collect();
            let mut faces: Vec<Value> = (0..3).flat_map(|k| (0..32).map(move |i| { let j = (i + 1) % 32; json!([k * 32 + i, k * 32 + j, k * 32 + 32 + j, k * 32 + 32 + i]) })).collect();
            faces.push(json!((0..32).rev().collect::<Vec<_>>()));
            faces.push(json!((96..128).collect::<Vec<_>>()));
            p.0.push(json!({"do": "add", "shape": "mesh", "name": "Cup", "at": [0, 0, 0], "color": c, "rough": 0.3, "points": points, "faces": faces}));
            p.put("torus", "Handle", [0.045, 0.0, 0.052], [0.06, 0.066, 0.014], c)["rot"] = json!([90, 0, 0]);
            p.put("cylinder", "Coffee", [0.0, 0.0, 0.08], [0.069, 0.069, 0.004], "#2a1408")["rough"] = json!(0.1);
        }
        "stairs" => for i in 0..8 {
            let h = 0.18 * (i + 1) as f64;
            p.put("cube", &format!("Step {}", i + 1), [0.0, i as f64 * 0.28, h / 2.0], [1.2, 0.28, h], c);
        },
        _ => return None,
    }
    Some(p.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_accepted_and_stands_on_the_floor() {
        for (name, _, _) in THINGS {
            let all = parts(name, Some("#123456")).unwrap();
            assert_eq!(crate::blender::check(&all, "").unwrap().len(), all.len(), "{name}");
            assert!(all.iter().any(|a| a["color"] == "#123456"), "{name} has no main colour");
            let low = all.iter().map(|a| {
                let z = a["at"][2].as_f64().unwrap();
                match a["points"].as_array() {
                    Some(p) => z + p.iter().map(|p| p[2].as_f64().unwrap()).fold(9.0, f64::min),
                    // a wheel lies on its side: its Y is what stands
                    None => z - a["size"][if a["rot"][0] == 90 { 1 } else { 2 }].as_f64().unwrap() / 2.0,
                }
            }).fold(9.0, f64::min);
            assert!(low > -0.1 && low < 0.15, "{name} starts at {low}");
        }
        assert_eq!((named("maisons"), named("Couch"), named("music")), (Some("house"), Some("sofa"), None));
    }
}
