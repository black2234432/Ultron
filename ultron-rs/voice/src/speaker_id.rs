//! Voice ID: a few seconds of speech -> a 512-number voiceprint, with the CAM++ model
//! (models\voiceid\3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx), fed as sherpa-onnx feeds it:
//! 80 filterbank bands with their average over the clip taken away.
use crate::fbank::fbank;
use ort::session::Session;
use ort::value::Tensor;
use parking_lot::Mutex;
use std::path::Path;

pub const MODEL: &str = "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx";

pub struct SpeakerModel {
    session: Mutex<Session>,
}

impl SpeakerModel {
    pub fn load(path: &Path, threads: usize) -> anyhow::Result<Self> {
        Ok(Self { session: Mutex::new(crate::onnx::session(path, threads)?) })
    }

    /// The model's voiceprint of a clip (16 kHz, samples in [-1, 1]), not normalised.
    pub fn embed(&self, audio: &[f32]) -> anyhow::Result<Vec<f32>> {
        let mut frames = fbank(audio, 80);
        anyhow::ensure!(!frames.is_empty(), "the clip is too short");
        let n = frames.len() as f32;
        for b in 0..80 {
            let mean = frames.iter().map(|f| f[b]).sum::<f32>() / n;
            frames.iter_mut().for_each(|f| f[b] -= mean);
        }
        let x = Tensor::from_array(([1usize, frames.len(), 80], frames.concat()))?;
        let mut session = self.session.lock();
        let out = session.run(ort::inputs!["x" => x])?;
        let (_, e) = out[0].try_extract_tensor::<f32>()?;
        Ok(e.to_vec())
    }
}
