//! Puts espeak-ng's English and French data (about 1 MB) inside the program; it is unpacked next to the voices
//! on first use. espeak-rs-sys compiles that data (it is also a build-dependency, so its build ran before this).
use std::path::{Path, PathBuf};

const FILES: &[&str] = &["phondata", "phonindex", "phontab", "intonations", "en_dict", "fr_dict"];
const LANGS: &[(&str, &str)] = &[("gmw", "en"), ("roa", "fr")];

/// The newest espeak-ng-data compiled under target/<profile>/build/espeak-rs-sys-*/out/share.
fn find_data(out_dir: &Path) -> Option<PathBuf> {
    let build = out_dir.ancestors().find(|p| p.file_name().is_some_and(|n| n == "build"))?;
    std::fs::read_dir(build).ok()?
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("espeak-rs-sys-"))
        .map(|e| e.path().join("out").join("share").join("espeak-ng-data"))
        .filter(|p| p.join("phondata").exists() && p.join("en_dict").exists())
        .max_by_key(|p| p.join("phondata").metadata().and_then(|m| m.modified()).ok())
}

fn main() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    match find_data(&out_dir) {
        Some(data) => {
            for f in FILES {
                entries.push((f.to_string(), data.join(f)));
            }
            for (family, prefix) in LANGS {
                let dir = data.join("lang").join(family);
                let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with(prefix)).collect();
                names.sort();
                for n in names {
                    entries.push((format!("lang/{family}/{n}"), dir.join(&n)));
                }
            }
        }
        None => println!("cargo:warning=espeak-ng data not found: the voice will look for an espeak-ng-data folder"),
    }
    let mut code = String::from("/// espeak-ng's data for English and French: (path inside espeak-ng-data, bytes).\npub static FILES: &[(&str, &[u8])] = &[\n");
    for (name, path) in &entries {
        code.push_str(&format!("    ({name:?}, include_bytes!({:?})),\n", path.display().to_string()));
    }
    code.push_str("];\n");
    std::fs::write(out_dir.join("espeak_data.rs"), code).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
