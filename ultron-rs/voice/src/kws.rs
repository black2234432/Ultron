//! The "Ultron" keyword spotter (models\wake\sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01), run the way
//! sherpa-onnx's KeywordSpotter runs it for the Python version: a streaming zipformer transducer fed 45 feature frames
//! every 32, a beam of 4 paths, and a keyword graph that boosts the keyword's tokens and fires when the keyword is
//! followed by silence and the model was sure enough of its sounds (the threshold).
use crate::fbank::Fbank;
use anyhow::{anyhow, bail, Context as _};
use ort::session::Session;
use ort::value::Tensor;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How the English model spells the sound "Ultron" (the BPE tokens of ULTRON and ALTRON), as guard.py.
pub const KEYWORDS: [&str; 2] = ["▁ UL T RO N", "▁A L T RO N"];
pub const DEFAULT_THRESHOLD: f32 = 0.15;
const BOOST: f32 = 2.0;
const MAX_PATHS: usize = 4;
const TRAILING_BLANKS: i32 = 1;

// ---------------------------------------------------------------------------------------------- keyword graph

struct Node {
    token: i64,
    token_score: f32,
    node_score: f32,
    output_score: f32,
    level: usize,
    threshold: f32,
    is_end: bool,
    next: HashMap<i64, usize>,
    fail: usize,
    output: Option<usize>,
}

/// sherpa-onnx's ContextGraph (an Aho-Corasick graph of the keywords' tokens), for the keyword spotter.
struct Graph {
    nodes: Vec<Node>,
}

const ROOT: usize = 0;

impl Graph {
    fn new(keywords: &[(Vec<i64>, f32, f32)]) -> Self {
        let root = Node { token: -1, token_score: 0.0, node_score: 0.0, output_score: 0.0, level: 0, threshold: 0.0,
                          is_end: false, next: HashMap::new(), fail: ROOT, output: None };
        let mut g = Graph { nodes: vec![root] };
        for (tokens, score, threshold) in keywords {
            let mut node = ROOT;
            for (j, &t) in tokens.iter().enumerate() {
                let last = j + 1 == tokens.len();
                let parent_score = g.nodes[node].node_score;
                match g.nodes[node].next.get(&t).copied() {
                    None => {
                        let n = Node { token: t, token_score: *score, node_score: parent_score + score,
                                       output_score: if last { parent_score + score } else { 0.0 }, level: j + 1,
                                       threshold: if last { *threshold } else { 0.0 }, is_end: last,
                                       next: HashMap::new(), fail: ROOT, output: None };
                        g.nodes.push(n);
                        let id = g.nodes.len() - 1;
                        g.nodes[node].next.insert(t, id);
                        node = id;
                    }
                    Some(id) => {
                        let n = &mut g.nodes[id];
                        n.token_score = n.token_score.max(*score);
                        n.node_score = parent_score + n.token_score;
                        n.is_end = last || n.is_end;
                        n.output_score = if n.is_end { n.node_score } else { 0.0 };
                        if last {
                            n.threshold = *threshold;
                        }
                        node = id;
                    }
                }
            }
        }
        g.fill_fail_output();
        g
    }

    fn child(&self, node: usize, token: i64) -> Option<usize> {
        self.nodes[node].next.get(&token).copied()
    }

    fn fill_fail_output(&mut self) {
        let mut queue: std::collections::VecDeque<usize> = self.nodes[ROOT].next.values().copied().collect();
        for &c in queue.iter() {
            self.nodes[c].fail = ROOT;
        }
        while let Some(cur) = queue.pop_front() {
            let mut children: Vec<(i64, usize)> = self.nodes[cur].next.iter().map(|(k, v)| (*k, *v)).collect();
            children.sort();
            for (token, child) in children {
                let mut fail = self.nodes[cur].fail;
                if let Some(f) = self.child(fail, token) {
                    fail = f;
                } else {
                    fail = self.nodes[fail].fail;
                    while self.child(fail, token).is_none() {
                        fail = self.nodes[fail].fail;
                        if self.nodes[fail].token == -1 {
                            break;
                        }
                    }
                    if let Some(f) = self.child(fail, token) {
                        fail = f;
                    }
                }
                self.nodes[child].fail = fail;
                let mut o = fail;
                let output = loop {
                    if self.nodes[o].is_end {
                        break Some(o);
                    }
                    o = self.nodes[o].fail;
                    if self.nodes[o].token == -1 {
                        break None;
                    }
                };
                self.nodes[child].output = output;
                if let Some(o) = output {
                    self.nodes[child].output_score += self.nodes[o].output_score;
                }
                queue.push_back(child);
            }
        }
    }

    /// (score, next state) after one more token (strict mode, as the keyword decoder calls it).
    fn step(&self, state: usize, token: i64) -> (f32, usize) {
        let (node, score) = match self.child(state, token) {
            Some(n) => (n, self.nodes[n].token_score),
            None => {
                let mut n = self.nodes[state].fail;
                while self.child(n, token).is_none() {
                    n = self.nodes[n].fail;
                    if self.nodes[n].token == -1 {
                        break;
                    }
                }
                if let Some(c) = self.child(n, token) {
                    n = c;
                }
                (n, self.nodes[n].node_score - self.nodes[state].node_score)
            }
        };
        (score + self.nodes[node].output_score, node)
    }

    /// The keyword this state completes, if any.
    fn matched(&self, state: usize) -> Option<usize> {
        if self.nodes[state].is_end { Some(state) } else { self.nodes[state].output }
    }
}

// ---------------------------------------------------------------------------------------------- the model

struct State {
    name: String,
    shape: Vec<usize>,
    data: StateData,
}

#[derive(Clone)]
enum StateData {
    F(Vec<f32>),
    I(Vec<i64>),
}

/// The three model files and the keywords. One per program; each listener has its own `KwsStream`.
pub struct KeywordModel {
    encoder: Mutex<Session>,
    decoder: Mutex<Session>,
    joiner: Mutex<Session>,
    graph: Graph,
    unk: i64,
    chunk: usize,
    shift: usize,
    init: Vec<State>,
    pub threshold: f32,
}

fn find(dir: &Path, prefix: &str) -> Option<PathBuf> {
    let mut hits: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(prefix)))
        .collect();
    hits.sort();
    hits.iter().find(|p| p.to_string_lossy().ends_with(".int8.onnx"))
        .or_else(|| hits.iter().find(|p| p.to_string_lossy().ends_with(".onnx"))).cloned()
}

/// The folder of the keyword model inside models\wake (the one holding tokens.txt).
pub fn model_dir(wake: &Path) -> Option<PathBuf> {
    if wake.join("tokens.txt").exists() {
        return Some(wake.to_path_buf());
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(wake).ok()?.filter_map(Result::ok).map(|e| e.path())
        .filter(|p| p.join("tokens.txt").exists()).collect();
    dirs.sort();
    dirs.into_iter().next()
}

fn meta(s: &Session, key: &str) -> anyhow::Result<String> {
    s.metadata()?.custom(key).ok_or_else(|| anyhow!("the keyword model has no {key}"))
}

impl KeywordModel {
    pub fn load(wake: &Path, threshold: f32, threads: usize) -> anyhow::Result<Self> {
        let dir = model_dir(wake).ok_or_else(|| anyhow!("keyword model missing in {}", wake.display()))?;
        let file = |k: &str| find(&dir, &format!("{k}-")).ok_or_else(|| anyhow!("keyword model missing in {}", dir.display()));
        let (enc, dec, joi) = (file("encoder")?, file("decoder")?, file("joiner")?);
        let mut symbols = HashMap::new();
        for line in std::fs::read_to_string(dir.join("tokens.txt"))?.lines() {
            let mut it = line.rsplitn(2, ' ');
            if let (Some(id), Some(sym)) = (it.next(), it.next()) {
                symbols.insert(sym.to_string(), id.trim().parse::<i64>()?);
            }
        }
        let mut keywords = Vec::new();
        for k in KEYWORDS {
            let ids = k.split(' ').map(|t| symbols.get(t).copied().with_context(|| format!("token {t:?} unknown")))
                .collect::<anyhow::Result<Vec<_>>>()?;
            keywords.push((ids, BOOST, threshold));
        }
        let encoder = crate::onnx::session(&enc, threads)?;
        let num = |k: &str| -> anyhow::Result<Vec<usize>> {
            meta(&encoder, k)?.split(',').map(|v| v.trim().parse::<usize>().map_err(Into::into)).collect()
        };
        let (layers, dims, kernels, left) = (num("num_encoder_layers")?, num("encoder_dims")?, num("cnn_module_kernels")?, num("left_context_len")?);
        let (qdims, vdims, heads) = (num("query_head_dims")?, num("value_head_dims")?, num("num_heads")?);
        let mut init = Vec::new();
        let mut zero = |name: String, shape: Vec<usize>| {
            let n = shape.iter().product();
            init.push(State { name, shape, data: StateData::F(vec![0.0; n]) });
        };
        let mut k = 0;
        for i in 0..dims.len() {
            for _ in 0..layers[i] {
                let (key, val, nonlin) = (qdims[i] * heads[i], vdims[i] * heads[i], 3 * dims[i] / 4);
                zero(format!("cached_key_{k}"), vec![left[i], 1, key]);
                zero(format!("cached_nonlin_attn_{k}"), vec![1, 1, left[i], nonlin]);
                zero(format!("cached_val1_{k}"), vec![left[i], 1, val]);
                zero(format!("cached_val2_{k}"), vec![left[i], 1, val]);
                zero(format!("cached_conv1_{k}"), vec![1, dims[i], kernels[i] / 2]);
                zero(format!("cached_conv2_{k}"), vec![1, dims[i], kernels[i] / 2]);
                k += 1;
            }
        }
        zero("embed_states".into(), vec![1, 128, 3, ((80 - 1) / 2 - 1) / 2]);
        init.push(State { name: "processed_lens".into(), shape: vec![1], data: StateData::I(vec![0]) });
        let chunk = meta(&encoder, "T")?.parse()?;
        let shift = meta(&encoder, "decode_chunk_len")?.parse()?;
        if chunk <= shift {
            bail!("the keyword model's chunk sizes look wrong");
        }
        Ok(Self {
            encoder: Mutex::new(encoder),
            decoder: Mutex::new(crate::onnx::session(&dec, threads)?),
            joiner: Mutex::new(crate::onnx::session(&joi, threads)?),
            graph: Graph::new(&keywords),
            unk: symbols.get("<unk>").copied().unwrap_or(-1),
            chunk,
            shift,
            init,
            threshold,
        })
    }

    pub fn stream(self: &Arc<Self>) -> KwsStream {
        let mut s = KwsStream { model: self.clone(), fbank: Fbank::new(80), frames: Vec::new(), states: Vec::new(),
                                hyps: Vec::new(), frame_offset: 0 };
        s.reset();
        s
    }
}

// ---------------------------------------------------------------------------------------------- listening

#[derive(Clone)]
struct Hyp {
    ys: Vec<i64>,
    ys_probs: Vec<f32>,
    log_prob: f64,
    context: usize,
    trailing_blanks: i32,
}

fn blank_hyp() -> Hyp {
    Hyp { ys: vec![-1, 0], ys_probs: Vec::new(), log_prob: 0.0, context: ROOT, trailing_blanks: 0 }
}

/// Merges a path into the beam: the same tokens add up their probabilities (sherpa-onnx's Hypotheses).
fn add(hyps: &mut Vec<Hyp>, h: Hyp) {
    match hyps.iter_mut().find(|x| x.ys == h.ys) {
        Some(x) => {
            let (a, b) = (x.log_prob, h.log_prob);
            let (hi, lo) = if a > b { (a, b) } else { (b, a) };
            x.log_prob = hi + (lo - hi).exp().ln_1p();
        }
        None => hyps.push(h),
    }
}

fn best(hyps: &[Hyp]) -> &Hyp {
    hyps.iter().fold(&hyps[0], |b, h| if h.log_prob > b.log_prob { h } else { b })
}

/// One microphone's listening: feed 16 kHz samples, it says when it heard the keyword.
pub struct KwsStream {
    model: Arc<KeywordModel>,
    fbank: Fbank,
    frames: Vec<Vec<f32>>,
    states: Vec<State>,
    hyps: Vec<Hyp>,
    frame_offset: usize,
}

impl KwsStream {
    /// Forgets the search (not the sound already heard), as sherpa-onnx's reset_stream.
    pub fn reset(&mut self) {
        self.states = self.model.init.iter().map(|s| State { name: s.name.clone(), shape: s.shape.clone(), data: s.data.clone() }).collect();
        self.hyps = vec![blank_hyp()];
    }

    /// Feeds samples; true if the keyword was heard (the search then starts again).
    pub fn accept(&mut self, samples: &[f32]) -> anyhow::Result<bool> {
        self.fbank.accept(samples);
        while let Some(f) = self.fbank.pop() {
            self.frames.push(f);
        }
        let mut heard = false;
        while self.frames.len() > self.model.chunk {
            // a long silence after the last word: start afresh (sherpa-onnx does it after 1.5 s)
            if self.trailing_blanks() as f32 * 4.0 * 0.01 > 1.5 {
                self.reset();
            }
            if self.decode_chunk()? {
                heard = true;
                self.reset();
            }
            self.frames.drain(..self.model.shift);
        }
        Ok(heard)
    }

    fn trailing_blanks(&self) -> i32 {
        best(&self.hyps).trailing_blanks
    }

    fn decode_chunk(&mut self) -> anyhow::Result<bool> {
        let m = self.model.clone();
        let x = Tensor::from_array(([1usize, m.chunk, 80], self.frames[..m.chunk].concat()))?;
        let mut inputs: Vec<(String, ort::value::DynValue)> = vec![("x".into(), x.into_dyn())];
        for s in &self.states {
            let v = match &s.data {
                StateData::F(d) => Tensor::from_array((s.shape.clone(), d.clone()))?.into_dyn(),
                StateData::I(d) => Tensor::from_array((s.shape.clone(), d.clone()))?.into_dyn(),
            };
            inputs.push((s.name.clone(), v));
        }
        let (enc, frames) = {
            let mut encoder = m.encoder.lock();
            let out = encoder.run(inputs)?;
            let (shape, e) = out["encoder_out"].try_extract_tensor::<f32>()?;
            let enc = e.to_vec();
            let frames = shape[1] as usize;
            for s in self.states.iter_mut() {
                let v = &out[format!("new_{}", s.name).as_str()];
                match &mut s.data {
                    StateData::F(d) => {
                        let (shape, t) = v.try_extract_tensor::<f32>()?;
                        *d = t.to_vec();
                        s.shape = shape.iter().map(|&x| x as usize).collect();
                    }
                    StateData::I(d) => *d = v.try_extract_tensor::<i64>()?.1.to_vec(),
                }
            }
            (enc, frames)
        };
        let dim = enc.len() / frames;
        let mut heard = false;
        for t in 0..frames {
            if self.search_frame(&enc[t * dim..(t + 1) * dim])? {
                heard = true;
            }
        }
        self.frame_offset += frames;
        Ok(heard)
    }

    /// One step of the beam search (sherpa-onnx's TransducerKeywordDecoder::Decode for one frame).
    fn search_frame(&mut self, enc: &[f32]) -> anyhow::Result<bool> {
        let m = self.model.clone();
        let prev = std::mem::take(&mut self.hyps);
        let n = prev.len();
        let y: Vec<i64> = prev.iter().flat_map(|h| h.ys[h.ys.len() - 2..].to_vec()).collect();
        let dec = {
            let mut decoder = m.decoder.lock();
            let out = decoder.run(ort::inputs!["y" => Tensor::from_array(([n, 2usize], y))?])?;
            out[0].try_extract_tensor::<f32>()?.1.to_vec()
        };
        let encs: Vec<f32> = (0..n).flat_map(|_| enc.iter().copied()).collect();
        let mut logits = {
            let mut joiner = m.joiner.lock();
            let out = joiner.run(ort::inputs![
                "encoder_out" => Tensor::from_array(([n, enc.len()], encs))?,
                "decoder_out" => Tensor::from_array(([n, dec.len() / n], dec))?])?;
            out[0].try_extract_tensor::<f32>()?.1.to_vec()
        };
        let vocab = logits.len() / n;
        for row in logits.chunks_mut(vocab) {
            let max = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let sum: f32 = row.iter().map(|v| (v - max).exp()).sum();
            let log_sum = max + sum.ln();
            row.iter_mut().for_each(|v| *v -= log_sum);
        }
        let logprobs = logits.clone();
        for (i, h) in prev.iter().enumerate() {
            logits[i * vocab..(i + 1) * vocab].iter_mut().for_each(|v| *v += h.log_prob as f32);
        }
        let mut order: Vec<usize> = (0..logits.len()).collect();
        order.sort_by(|&a, &b| logits[b].total_cmp(&logits[a]));
        let mut hyps: Vec<Hyp> = Vec::new();
        for &k in order.iter().take(MAX_PATHS) {
            let (hi, token) = (k / vocab, (k % vocab) as i64);
            let mut h = prev[hi].clone();
            let mut context_score = 0.0;
            if token != 0 && token != m.unk {
                h.ys.push(token);
                h.ys_probs.push(logprobs[hi * vocab + token as usize].exp());
                h.trailing_blanks = 0;
                let (score, state) = m.graph.step(h.context, token);
                context_score = score;
                h.context = state;
                if m.graph.nodes[state].token == -1 {
                    h.ys = vec![-1, 0];
                    h.ys_probs.clear();
                }
            } else {
                h.trailing_blanks += 1;
            }
            h.log_prob = logits[k] as f64 + context_score as f64;
            add(&mut hyps, h);
        }
        let mut heard = false;
        let b = best(&hyps).clone();
        if let Some(node) = m.graph.matched(b.context) {
            let level = m.graph.nodes[node].level;
            if b.ys_probs.len() >= level {
                let prob = b.ys_probs[b.ys_probs.len() - level..].iter().sum::<f32>() / level as f32;
                if b.trailing_blanks > TRAILING_BLANKS && prob >= m.graph.nodes[node].threshold {
                    heard = true;
                    hyps = vec![blank_hyp()];
                }
            }
        }
        self.hyps = hyps;
        Ok(heard)
    }
}
