//! The words in a file the owner gives Ultron to learn from: text and code of any kind, PDF, Word, PowerPoint, Excel,
//! LibreOffice, e-books and web pages. Everything is read on this PC. Pictures, videos and 3D files hold no text to read.
use std::io::Read;
use std::path::{Path, PathBuf};

pub const MAX_FILE: u64 = 60_000_000;
/// The most text kept from one file (a 600-page book is about 1.2 million characters).
const MAX_TEXT: usize = 2_000_000;
const MAX_FILES: usize = 400;
/// Folders full of files nobody wrote by hand.
const SKIP_DIRS: &[&str] = &["node_modules", "target", "__pycache__", "venv", "dist", "build", "secrets"];
const TEXT: &[&str] = &["txt", "md", "markdown", "rst", "csv", "tsv", "json", "yaml", "yml", "toml", "ini", "cfg", "xml", "html", "htm", "css", "scss", "js", "jsx",
    "ts", "tsx", "rs", "py", "c", "h", "cpp", "hpp", "cc", "cs", "java", "kt", "swift", "go", "rb", "php", "sql", "sh", "ps1", "bat", "lua", "r", "dart",
    "vue", "svelte", "glsl", "hlsl", "osl", "gd", "tex", "srt", "vtt", "log", "obj", "mtl", "svg"];
const BOOKS: &[&str] = &["pdf", "docx", "pptx", "xlsx", "odt", "odp", "ods", "epub"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    TooBig,
    /// a picture, a video, a 3D scene, a program…
    NoText,
    /// damaged, or protected with a password
    Broken,
    Secret,
}
impl Why {
    pub fn code(self) -> &'static str {
        match self { Why::TooBig => "too_big", Why::NoText => "no_text", Why::Broken => "broken", Why::Secret => "secret" }
    }
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// The files to learn from: a folder gives the readable files inside it.
pub fn expand(paths: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut all: Vec<_> = rd.flatten().collect();
        all.sort_by_key(|e| e.file_name());
        for e in all {
            let name = e.file_name().to_string_lossy().to_lowercase();
            // links are not followed: they may lead back up
            let Ok(kind) = e.file_type() else { continue };
            if out.len() >= MAX_FILES || name.starts_with('.') || kind.is_symlink() {
                continue;
            }
            let p = e.path();
            if kind.is_dir() {
                if depth < 8 && !SKIP_DIRS.contains(&name.as_str()) { walk(&p, depth + 1, out) }
            } else if TEXT.contains(&ext(&p).as_str()) || BOOKS.contains(&ext(&p).as_str()) {
                out.push(p);
            }
        }
    }
    let mut out = vec![];
    for p in paths {
        if p.is_dir() { walk(p, 0, &mut out) } else { out.push(p.clone()) }
    }
    out.truncate(MAX_FILES);
    out
}

/// The text of one file.
pub fn read(path: &Path) -> Result<String, Why> {
    let size = std::fs::metadata(path).map_err(|_| Why::Broken)?.len();
    if size > MAX_FILE {
        return Err(Why::TooBig);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name.starts_with(".env") || matches!(ext(path).as_str(), "pem" | "key" | "pfx" | "p12" | "kdbx") {
        return Err(Why::Secret);
    }
    let bytes = std::fs::read(path).map_err(|_| Why::Broken)?;
    let e = ext(path);
    let text = match e.as_str() {
        // a damaged PDF can make the reader panic: that is one unreadable file, not the end of Ultron
        "pdf" => std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes)).map_err(|_| Why::Broken)?.map_err(|_| Why::Broken)?,
        "docx" | "pptx" | "xlsx" | "odt" | "odp" | "ods" | "epub" => office(&bytes, &e)?,
        "html" | "htm" => page(&plain(&bytes)?),
        _ => plain(&bytes)?,
    };
    let text = tidy(&text);
    if text.chars().filter(|c| c.is_alphanumeric()).count() < 20 { Err(Why::NoText) } else { Ok(text) }
}

fn plain(b: &[u8]) -> Result<String, Why> {
    let utf16 = |le: bool| String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect::<Vec<_>>());
    if b.starts_with(&[0xFF, 0xFE]) { return Ok(utf16(true)) }
    if b.starts_with(&[0xFE, 0xFF]) { return Ok(utf16(false)) }
    if b.iter().take(8000).any(|c| *c == 0) {
        return Err(Why::NoText);
    }
    Ok(match std::str::from_utf8(b) {
        Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
        // an old Windows file: every byte is one character
        Err(_) => b.iter().map(|c| *c as char).collect(),
    })
}

/// The files with the words, inside Word, PowerPoint, Excel, LibreOffice and e-book files (they are zip files).
fn office(b: &[u8], kind: &str) -> Result<String, Why> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(b)).map_err(|_| Why::Broken)?;
    let mut names: Vec<String> = z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).filter(|n| match kind {
        "docx" => n == "word/document.xml",
        "pptx" => n.starts_with("ppt/slides/slide") || n.starts_with("ppt/notesSlides/notesSlide"),
        "xlsx" => n == "xl/sharedStrings.xml",
        "epub" => n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm"),
        _ => n == "content.xml",
    }).collect();
    names.sort_by_key(|n| (n.len(), n.clone())); // slide2 before slide10
    let mut out = String::new();
    for n in names {
        let Ok(f) = z.by_name(&n) else { continue };
        let mut s = String::new();
        // what comes out may be far bigger than the file: stop in time
        if f.take(40_000_000).read_to_string(&mut s).is_ok() { out += &page(&s); out += "\n\n"; }
        if out.len() > MAX_TEXT { break }
    }
    if out.trim().is_empty() { Err(Why::Broken) } else { Ok(out) }
}

/// A web page (or office XML) as text: one line per paragraph, scripts and menus left out.
pub fn page(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |e| &rest[e + 3..]);
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[1..end];
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_alphanumeric() || *c == ':').collect::<String>().to_lowercase();
        rest = &rest[end + 1..];
        if matches!(name.as_str(), "script" | "style" | "nav" | "footer" | "svg" | "noscript") && !tag.starts_with('/') && !tag.ends_with('/') {
            let close = format!("</{name}");
            // looked for byte by byte: lowering the page would move the characters
            let at = rest.as_bytes().windows(close.len()).position(|w| w.eq_ignore_ascii_case(close.as_bytes()));
            rest = at.map_or("", |e| &rest[e..]);
        }
        let short = name.rsplit(':').next().unwrap_or("");
        if matches!(short, "p" | "br" | "div" | "li" | "tr" | "h" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "dt" | "dd" | "pre" | "section" | "si") { out.push('\n') }
        else if matches!(short, "tab" | "td" | "th") { out.push(' ') }
    }
    if !rest.starts_with('<') { out.push_str(rest) }
    out.lines().map(crate::web::html_text).collect::<Vec<_>>().join("\n")
}

fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MAX_TEXT));
    let mut blank = 0;
    for line in s.lines() {
        let line = line.trim_end().replace('\u{0}', "");
        if line.trim().is_empty() { blank += 1; if blank > 1 { continue } } else { blank = 0 }
        out.push_str(&line);
        out.push('\n');
        if out.len() > MAX_TEXT { break }
    }
    out
}

/// Pieces of about `size` characters, cut between paragraphs, lines or words.
pub fn pieces(text: &str, size: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut now = String::new();
    let mut n = 0;
    for line in text.lines() {
        let mut parts = vec![String::new()];
        let mut m = 0;
        for w in line.split_inclusive(' ') {
            let k = w.chars().count();
            if m + k > size && m > 0 { parts.push(String::new()); m = 0 }
            if k > size { continue } // base64 and the like: nothing to learn
            parts.last_mut().unwrap().push_str(w);
            m += k;
        }
        for p in parts {
            let k = p.chars().count() + 1;
            // full, or a new paragraph starts and this piece is long enough already
            if n + k > size || (p.trim().is_empty() && n > size * 2 / 3) {
                out.push(std::mem::take(&mut now));
                n = 0;
            }
            now.push_str(&p);
            now.push('\n');
            n += k;
        }
    }
    out.push(now);
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| s.chars().filter(|c| c.is_alphanumeric()).count() > 20).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_pages_office_files_and_code() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        std::fs::write(p("a.html"), "<html><style>x{}</style><h1>Caf&eacute; &amp; tea</h1><SCRIPT>alert('é')</SCRIPT><p>Extrude a face with the E key.</p></html>").unwrap();
        let t = read(&p("a.html")).unwrap();
        assert!(t.contains("& tea\n") && t.contains("Extrude a face") && !t.contains("alert") && !t.contains("x{}"), "{t}");

        let mut z = zip::ZipWriter::new(std::fs::File::create(p("b.docx")).unwrap());
        z.start_file("word/document.xml", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        z.write_all("<w:document><w:p><w:r><w:t>Le projet Atlas commence</w:t></w:r></w:p><w:p><w:t>lundi prochain à Rabat.</w:t></w:p></w:document>".as_bytes()).unwrap();
        z.finish().unwrap();
        assert!(read(&p("b.docx")).unwrap().contains("Atlas commence\n\nlundi prochain à Rabat."));

        std::fs::write(p("c.png"), [137u8, 80, 78, 71, 0, 0, 0, 1]).unwrap();
        assert_eq!(read(&p("c.png")), Err(Why::NoText));
        std::fs::write(p("d.pdf"), b"%PDF-1.4 not really a pdf").unwrap();
        assert_eq!(read(&p("d.pdf")), Err(Why::Broken));
        std::fs::write(p(".env"), "TOKEN=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();
        assert_eq!(read(&p(".env")), Err(Why::Secret));
        std::fs::write(p("old.txt"), [b"D\xe9j\xe0 vu, un vieux fichier Windows".as_slice()].concat()).unwrap();
        assert!(read(&p("old.txt")).unwrap().starts_with("Déjà vu"));

        std::fs::create_dir_all(p("node_modules")).unwrap();
        std::fs::write(p("node_modules/x.js"), "x").unwrap();
        let names: Vec<String> = expand(&[d.path().into()]).iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
        assert_eq!(names, ["a.html", "b.docx", "d.pdf", "old.txt"]);
    }

    /// A small PDF made by hand, with its table of objects.
    #[test]
    fn reads_a_pdf() {
        let text = "BT /F1 12 Tf 72 700 Td (The Atlas project starts on Monday in Rabat) Tj ET";
        let objs = ["<< /Type /Catalog /Pages 2 0 R >>".to_string(), "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
            format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into()];
        let (mut pdf, mut at) = (String::from("%PDF-1.4\n"), vec![]);
        for (i, o) in objs.iter().enumerate() {
            at.push(pdf.len());
            pdf += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let x = pdf.len();
        pdf += &format!("xref\n0 6\n0000000000 65535 f \n{}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", at.iter().map(|a| format!("{a:010} 00000 n \n")).collect::<String>());
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.pdf"), pdf).unwrap();
        let t = read(&d.path().join("a.pdf")).unwrap();
        assert!(t.contains("Atlas project starts on Monday"), "{t}");
    }

    #[test]
    fn cuts_between_paragraphs() {
        let text = (0..30).map(|i| format!("Paragraph number {i} says something useful about é modelling.\n")).collect::<String>();
        let p = pieces(&text, 300);
        assert!(p.len() > 5 && p.iter().all(|s| s.chars().count() <= 300));
        assert!(p.concat().contains("number 0 ") && p.concat().contains("number 29 "));
        assert_eq!(pieces(&"word ".repeat(500), 200).iter().map(|s| s.split(' ').count()).sum::<usize>(), 500);
        assert!(pieces(&"A".repeat(5000), 200).is_empty());
    }
}
