//! The sound of a video, made from its words on this PC: what to download (from Hugging Face, once, only if the owner
//! wants sound) and how it is made ready. The models themselves run in voice/src/sound.rs.
use crate::picture;
use crate::sculptor::Stop;
use crate::setup::{Kind, Part};
use crate::weights::{self, Learned, Tensors};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

/// The maker: the start of its file names.
pub const SOUND: &str = "sound-1";
/// Samples a second, and how long one sound is (in the model's own steps, and in seconds).
pub const RATE: u32 = 16_000;
pub const STEPS: usize = 312;
/// The graphs, the recipe, the places of the weights in the published files, and the words the reader knows.
const PACK: &[u8] = include_bytes!("../data/sound.zip");

const MEAN: &str = "https://huggingface.co/AndreasXi/MeanAudio/resolve/1aff221a53e9a6d7bd1423c1d8e2e92bb44df20d";
const READER: &str = "https://huggingface.co/Felladrin/gguf-flan-t5-large/resolve/fcfb7584afa361a4e0923246172357b1f3022830/flan-t5-large.Q8_0.gguf";

pub fn ready(root: &Path) -> bool {
    picture::dir(root).join(format!("{SOUND}.bin")).is_file()
}

/// (the name in the list of places, where it is, which bytes of it, MB). Of the words' reader only the half that reads
/// is needed, and of the maker of waves only the half that decodes.
fn originals() -> [(&'static str, String, Kind, u64); 4] {
    [("sound", format!("{MEAN}/meanaudio_s_full.pth"), Kind::File, 482), ("voice", format!("{MEAN}/best_netG.pt"), Kind::File, 449),
     ("waves", format!("{MEAN}/v1-16.pth"), Kind::Piece(WAVES.0, WAVES.1), (WAVES.1 - WAVES.0) / 1_000_000),
     ("reader", READER.into(), Kind::Piece(435_859_840, 895_207_808), 459)]
}
const WAVES: (u64, u64) = (281_508_352, 681_929_088);

fn file(root: &Path, name: &str) -> PathBuf {
    picture::dir(root).join(format!("{SOUND}-{name}.from"))
}

/// What is still to download before the first sound.
pub fn missing(root: &Path) -> Vec<Part> {
    if ready(root) { return vec![] }
    originals().into_iter().map(|(name, url, kind, mb)| {
        let dest = file(root, name);
        Part { group: "pictures", label: "the sound of my videos".into(), url, dest: dest.clone(), mb, kind, done_when: vec![dest] }
    }).filter(|p| !p.done()).collect()
}

/// Makes the downloaded models ready for this PC (8-bit numbers), then deletes the originals.
pub fn prepare(root: &Path, threads: usize, stop: &Stop) -> anyhow::Result<()> {
    let dir = picture::dir(root);
    std::fs::create_dir_all(&dir)?;
    let mut zip = zip::ZipArchive::new(Cursor::new(PACK))?;
    let mut inside = |end: &str| -> anyhow::Result<Vec<u8>> {
        let mut b = vec![];
        zip.by_name(&format!("{SOUND}.{end}"))?.read_to_end(&mut b)?;
        Ok(b)
    };
    for end in ["0.onnx", "1.onnx", "2.onnx", "words"] {
        let (b, to) = (inside(end)?, dir.join(format!("{SOUND}.{end}")));
        if std::fs::read(&to).ok().as_ref() != Some(&b) { std::fs::write(to, b)? }
    }
    if ready(root) { return Ok(()) }
    let places = String::from_utf8(inside("places")?)?;
    let recipe = String::from_utf8(inside("txt")?)?;
    let mut from: Vec<Tensors<Box<dyn weights::ReadSeek>>> = vec![Tensors::new(Box::new(Cursor::new(inside("safetensors")?)) as Box<dyn weights::ReadSeek>)?];
    for (name, ..) in originals() {
        from.push(Tensors::listed(Box::new(std::fs::File::open(file(root, name))?) as Box<dyn weights::ReadSeek>, &places, name)?);
    }
    weights::cook(&recipe, &mut from, &mut [] as &mut [Learned<Cursor<Vec<u8>>>], &dir.join(format!("{SOUND}.bin")), threads, &mut |_, _| !stop.now())?;
    drop(from);
    for (name, ..) in originals() {
        let _ = std::fs::remove_file(file(root, name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_to_download() {
        let t = tempfile::tempdir().unwrap();
        let mb = |p: &[Part]| p.iter().map(|p| p.mb).sum::<u64>();
        assert_eq!((missing(t.path()).len(), mb(&missing(t.path()))), (4, 1790));
        std::fs::create_dir_all(picture::dir(t.path())).unwrap();
        std::fs::write(file(t.path(), "voice"), "x").unwrap();
        assert_eq!(missing(t.path()).len(), 3);
        std::fs::write(picture::dir(t.path()).join(format!("{SOUND}.bin")), "x").unwrap();
        assert!(ready(t.path()) && missing(t.path()).is_empty());
        // the graphs are written again when they aren't there
        prepare(t.path(), 1, &Stop::default()).unwrap();
        assert!(picture::dir(t.path()).join(format!("{SOUND}.1.onnx")).is_file());
    }
}
