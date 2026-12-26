//! The sound of a video from its words, on this PC's processor: the words are read by the encoder of FLAN-T5, MeanAudio
//! imagines the sound in one step, and BigVGAN turns it into a wave. Used through core/src/sound.rs.
use crate::onnx::lean;
use crate::sculptor::{e, noise};
use anyhow::{bail, Context as _};
use ort::value::{DynValue, Tensor};
use std::collections::HashMap;
use std::path::Path;
use ultron_core::sculptor::Stop;
use ultron_core::sound::{RATE, SOUND, STEPS};

const LONG: usize = 77;
/// Samples for one of the model's steps.
const EACH: usize = 512;
/// Steps that two sounds share when one isn't long enough.
const SHARED: usize = 32;

/// `seconds` of the sound of these words, -1 to 1.
pub fn make(dir: &Path, words: &str, seconds: f32, seed: u64, threads: usize, stop: &Stop) -> anyhow::Result<Vec<f32>> {
    let check = || if stop.now() { bail!("cancelled") } else { Ok(()) };
    let open = |n: usize| lean(&dir.join(format!("{SOUND}.{n}.onnx")), threads);
    let ids = tokens(&std::fs::read_to_string(dir.join(format!("{SOUND}.words")))?, words)?;
    let mask: Vec<f32> = (0..LONG).map(|i| (i < ids.len()) as u8 as f32).collect();
    let ids: Vec<i64> = (0..LONG).map(|i| ids.get(i).copied().unwrap_or(0)).collect();
    let (mut read, whole) = {
        let mut s = open(0)?;
        let out = s.run(ort::inputs!["ids" => Tensor::from_array(([1usize, LONG], ids)).map_err(e)?, "mask" => Tensor::from_array(([1usize, LONG], mask)).map_err(e)?]).map_err(e)?;
        let get = |n: &str| anyhow::Ok(out.get(n).context("no answer")?.try_extract_tensor::<f32>().map_err(e)?.1.to_vec());
        (get("words")?, get("whole")?)
    };
    check()?;
    let need = ((seconds.max(0.5) * RATE as f32) as usize).div_ceil(EACH);
    let mut small = vec![];
    {
        let mut s = open(1)?;
        let (mut have, mut n) = (0, 0);
        while have < need {
            check()?;
            let x = noise(seed.wrapping_add(n * 7919), STEPS * 20);
            let t = |shape: Vec<usize>, v: Vec<f32>| anyhow::Ok(Tensor::from_array((shape, v)).map_err(e)?.into_dyn());
            let give: Vec<(&str, DynValue)> = vec![("x", t(vec![1, STEPS, 20], x)?), ("words", t(vec![1, LONG, 1024], read.clone())?), ("whole", t(vec![1, 512], whole.clone())?)];
            let out = s.run(give).map_err(e)?;
            small.push(out.get("z").context("no answer")?.try_extract_tensor::<f32>().map_err(e)?.1.to_vec());
            have += if n == 0 { STEPS } else { STEPS - SHARED };
            n += 1;
        }
        read.clear();
    }
    let mut s = open(2)?;
    let (mut wave, mut left): (Vec<f32>, usize) = (vec![], need);
    for (n, z) in small.into_iter().enumerate() {
        check()?;
        let steps = (left + if n > 0 { SHARED } else { 0 }).clamp(SHARED, STEPS);
        let out = s.run(ort::inputs!["z" => Tensor::from_array(([1usize, steps, 20], z[..steps * 20].to_vec())).map_err(e)?]).map_err(e)?;
        let part = out.get("sound").context("no answer")?.try_extract_tensor::<f32>().map_err(e)?.1;
        join(&mut wave, part, if n > 0 { SHARED * EACH } else { 0 });
        left = need.saturating_sub(wave.len() / EACH);
    }
    wave.truncate((seconds * RATE as f32) as usize);
    if wave.iter().any(|v| !v.is_finite()) { bail!("the sound didn't come out") }
    even(&mut wave);
    Ok(wave)
}

/// The next part, faded into the end of the one before (as loud all along).
fn join(wave: &mut Vec<f32>, part: &[f32], shared: usize) {
    let shared = shared.min(wave.len()).min(part.len());
    let at = wave.len() - shared;
    for (i, p) in part[..shared].iter().enumerate() {
        let a = (i as f32 + 0.5) / shared as f32 * std::f32::consts::FRAC_PI_2;
        wave[at + i] = wave[at + i] * a.cos() + p * a.sin();
    }
    wave.extend(&part[shared..]);
}

/// As loud as other videos, never cut off at the top, and no click at the start and the end.
fn even(w: &mut [f32]) {
    if w.is_empty() { return }
    let top = w.iter().fold(0f32, |m, v| m.max(v.abs()));
    let loud = (w.iter().map(|v| v * v).sum::<f32>() / w.len() as f32).sqrt();
    // silence stays silence
    let by = if loud > 1e-3 { (0.12 / loud).min(0.95 / top).min(8.0) } else { 1.0 };
    let (n, fade) = (w.len(), (RATE as usize / 100).min(w.len() / 4).max(1));
    for (i, v) in w.iter_mut().enumerate() {
        *v *= by * (i.min(n - 1 - i) as f32 / fade as f32).min(1.0);
    }
}

/// Words -> numbers, as FLAN-T5 reads them: the likeliest way to cut the text into pieces it knows. `list`: "score piece" on each line.
fn tokens(list: &str, words: &str) -> anyhow::Result<Vec<i64>> {
    let mut known: HashMap<&str, (i64, f64)> = HashMap::new();
    let (mut longest, mut worst) = (0, 0f64);
    for (i, l) in list.lines().enumerate() {
        let (score, piece) = l.split_once(' ').context("the list of words is damaged")?;
        let score: f64 = score.parse()?;
        if i > 2 { known.insert(piece, (i as i64, score)); }
        longest = longest.max(piece.chars().count());
        worst = worst.min(score);
    }
    if known.is_empty() { bail!("the list of words is damaged") }
    use unicode_normalization::UnicodeNormalization as _;
    let text: String = words.nfkc().collect::<String>().split_whitespace().map(|w| format!("▁{w}")).collect();
    let at: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
    let n = at.len() - 1;
    // best[i]: (score, where the last piece starts, which piece) for the first i letters
    let mut best: Vec<(f64, usize, i64)> = vec![(f64::NEG_INFINITY, 0, 2); n + 1];
    best[0].0 = 0.0;
    for end in 1..=n {
        for start in end.saturating_sub(longest)..end {
            let (id, score) = match known.get(&text[at[start]..at[end]]) {
                Some(k) => *k,
                None if start + 1 == end => (2, worst - 10.0),
                None => continue,
            };
            if best[start].0 + score > best[end].0 { best[end] = (best[start].0 + score, start, id) }
        }
    }
    let (mut ids, mut i) = (vec![], n);
    while i > 0 {
        // unknown letters next to each other are one unknown word
        if !(best[i].2 == 2 && ids.last() == Some(&2)) { ids.push(best[i].2) }
        i = best[i].1;
    }
    ids.reverse();
    ids.truncate(LONG - 1);
    ids.push(1);
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_cut_as_the_model_learned() {
        let list = "0 <pad>\n0 </s>\n0 <unk>\n-2 ▁\n-3 ▁rain\n-9 ▁ra\n-9 in\n-4 s\n-5 ing\n-12 r\n-12 a\n-12 i\n-12 n\n";
        assert_eq!(tokens(list, " rains  raining").unwrap(), [4, 7, 4, 8, 1]);
        assert_eq!(tokens(list, "rain €€").unwrap(), [4, 3, 2, 1]);
        assert_eq!(tokens(list, &"rain ".repeat(200)).unwrap().len(), LONG);
        // the real list, against the original program's answers (made with it, not in the repository)
        if let (Ok(l), Ok(a)) = (std::env::var("ULTRON_TEST_WORDS"), std::env::var("ULTRON_TEST_TOKENS")) {
            let (l, a): (String, Vec<(String, Vec<i64>)>) = (std::fs::read_to_string(l).unwrap(), serde_json::from_str(&std::fs::read_to_string(a).unwrap()).unwrap());
            let wrong: Vec<_> = a.iter().filter(|(w, ids)| &tokens(&l, w).unwrap() != ids).collect();
            assert!(wrong.is_empty(), "{} of {}: {:?}", wrong.len(), a.len(), wrong[0]);
        }
    }

    #[test]
    fn parts_join_without_a_jump() {
        let mut w = vec![0.5; 1000];
        join(&mut w, &[0.5; 1000], 200);
        assert_eq!(w.len(), 1800);
        assert!(w.windows(2).all(|p| (p[0] - p[1]).abs() < 0.01) && w[900] < 0.72);
        even(&mut w);
        assert!(w[0] == 0.0 && w[1799] == 0.0 && w.iter().all(|v| v.abs() <= 0.95));
        let mut quiet = vec![1e-5; 100];
        even(&mut quiet);
        assert!(quiet.iter().all(|v| *v <= 1e-5));
    }
}
