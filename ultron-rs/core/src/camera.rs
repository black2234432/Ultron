//! The PC's cameras, read straight from Windows (Media Foundation), for Face ID (faceid.rs). Not through the dashboard's
//! page: a page can be shown anything.

/// A program that pretends to be a camera: never picked by itself.
pub fn pretends(name: &str) -> bool {
    let n = name.to_lowercase();
    ["virtual", "obs ", "obs-", "manycam", "snap camera", "xsplit", "nvidia broadcast"].iter().any(|v| n.contains(v))
}

/// The camera to use: the one asked for, else the first real one.
pub fn pick(names: &[String], wanted: &str) -> Option<usize> {
    if wanted.is_empty() { return names.iter().position(|n| !pretends(n)) }
    names.iter().position(|n| n == wanted)
}

/// NV12 (what Windows' decoders give) to red, green, blue. `row`: bytes in a line.
#[cfg_attr(not(windows), allow(dead_code))]
fn rgb(b: &[u8], w: usize, h: usize, row: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 3);
    let uv = row * h;
    for y in 0..h {
        for x in 0..w {
            let l = 1.164 * (b[y * row + x] as f32 - 16.0);
            let c = uv + y / 2 * row + x / 2 * 2;
            let (u, v) = (b[c] as f32 - 128.0, b[c + 1] as f32 - 128.0);
            out.extend([l + 1.596 * v, l - 0.392 * u - 0.813 * v, l + 2.017 * u].map(|v| v.clamp(0.0, 255.0) as u8));
        }
    }
    out
}

#[cfg(not(windows))]
pub fn names() -> Vec<String> { vec![] }
#[cfg(not(windows))]
pub fn open(_: &str) -> anyhow::Result<Box<dyn crate::faceid::Camera>> { anyhow::bail!("cameras only work on Windows") }

#[cfg(windows)]
pub use win::{names, open};

#[cfg(windows)]
mod win {
    use super::{pick, rgb};
    use crate::faceid::{Camera, Frame};
    use anyhow::{anyhow, bail};
    use windows::core::{GUID, PWSTR};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

    const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    /// What Windows' error means for the owner.
    fn why(e: windows::core::Error) -> anyhow::Error {
        match e.code().0 as u32 {
            0x8007_0005 => anyhow!("Windows doesn't let programs use the camera: Settings > Privacy > Camera, allow desktop apps"),
            0xC00D_3704 | 0xC00D_3E85 | 0x8007_0020 | 0x8007_00AA => anyhow!("another program is using the camera"),
            0xC00D_3EA2 | 0x8007_001F => anyhow!("the camera was unplugged, or doesn't answer"),
            _ => anyhow!("the camera: {}", e.message()),
        }
    }

    fn start() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
        }
    }

    fn cameras() -> windows::core::Result<Vec<(String, IMFActivate)>> {
        start();
        unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 1)?;
            let Some(a) = a else { return Ok(vec![]) };
            a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
            let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
            MFEnumDeviceSources(&a, &mut list, &mut n)?;
            let mut out: Vec<(String, IMFActivate)> = vec![];
            for i in 0..n as usize {
                let Some(d) = std::ptr::read(list.add(i)) else { continue };
                let (mut s, mut len) = (PWSTR::null(), 0u32);
                let mut name = String::from("Camera");
                if d.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut s, &mut len).is_ok() {
                    name = s.to_string().unwrap_or(name);
                    CoTaskMemFree(Some(s.0 as *const _));
                }
                // two of the same kind: "HD Webcam", "HD Webcam (2)"
                let same = out.iter().filter(|o| o.0 == name || o.0.starts_with(&format!("{name} ("))).count();
                out.push((if same > 0 { format!("{name} ({})", same + 1) } else { name }, d));
            }
            if !list.is_null() { CoTaskMemFree(Some(list as *const _)); }
            Ok(out)
        }
    }

    pub fn names() -> Vec<String> { cameras().unwrap_or_default().into_iter().map(|c| c.0).collect() }

    struct Webcam { source: IMFMediaSource, reader: IMFSourceReader, w: usize, h: usize, row: usize }

    fn size_of(t: &IMFMediaType, key: &GUID) -> (u32, u32) {
        let v = unsafe { t.GetUINT64(key) }.unwrap_or(0);
        ((v >> 32) as u32, v as u32)
    }

    pub fn open(name: &str) -> anyhow::Result<Box<dyn Camera>> {
        let mut all = cameras().map_err(why)?;
        let names: Vec<String> = all.iter().map(|c| c.0.clone()).collect();
        let Some(i) = pick(&names, name) else {
            if name.is_empty() { bail!("this PC has no camera") }
            bail!("the camera \"{name}\" isn't there: choose another one in Settings")
        };
        let device = all.swap_remove(i).1;
        unsafe {
            let source: IMFMediaSource = device.ActivateObject().map_err(why)?;
            read(&source).map(|(reader, w, h, row)| Box::new(Webcam { source: source.clone(), reader, w, h, row }) as Box<dyn Camera>)
                .map_err(|e| { let _ = source.Shutdown(); why(e) })
        }
    }

    unsafe fn read(source: &IMFMediaSource) -> windows::core::Result<(IMFSourceReader, usize, usize, usize)> {
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.ok_or_else(windows::core::Error::empty)?;
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromMediaSource(source, &a)?;
        // the camera's own format nearest to 640x480, at 15 pictures a second or more
        let mut best: Option<(i64, IMFMediaType)> = None;
        for i in 0..400 {
            let Ok(t) = reader.GetNativeMediaType(VIDEO, i) else { break };
            let ((w, h), (n, d)) = (size_of(&t, &MF_MT_FRAME_SIZE), size_of(&t, &MF_MT_FRAME_RATE));
            if w == 0 || h == 0 { continue }
            let slow = (n as f64 / d.max(1) as f64) < 14.5;
            let cost = (w as i64 * h as i64 - 640 * 480).abs() + if slow { 10_000_000 } else { 0 } + if w < 480 { 1_000_000 } else { 0 };
            if best.as_ref().is_none_or(|b| cost < b.0) { best = Some((cost, t)); }
        }
        if let Some((_, t)) = &best { reader.SetCurrentMediaType(VIDEO, None, t)?; }
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        if let Some((_, b)) = &best {
            t.SetUINT64(&MF_MT_FRAME_SIZE, b.GetUINT64(&MF_MT_FRAME_SIZE)?)?;
        }
        if reader.SetCurrentMediaType(VIDEO, None, &t).is_err() {
            t.DeleteItem(&MF_MT_FRAME_SIZE)?;
            reader.SetCurrentMediaType(VIDEO, None, &t)?;
        }
        let now = reader.GetCurrentMediaType(VIDEO)?;
        let (w, h) = size_of(&now, &MF_MT_FRAME_SIZE);
        let row = now.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(w).max(w);
        Ok((reader, w as usize, h as usize, row as usize))
    }

    impl Camera for Webcam {
        fn next(&mut self) -> anyhow::Result<Frame> {
            // the first calls can give nothing yet
            for _ in 0..200 {
                let (mut flags, mut sample) = (0u32, None::<IMFSample>);
                unsafe {
                    self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample)).map_err(why)?;
                    if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 { bail!("the camera stopped") }
                    let Some(s) = sample else { continue };
                    let b = s.ConvertToContiguousBuffer().map_err(why)?;
                    let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                    b.Lock(&mut p, None, Some(&mut len)).map_err(why)?;
                    let bytes = std::slice::from_raw_parts(p, len as usize);
                    let row = if bytes.len() >= self.row * self.h * 3 / 2 { self.row } else { self.w };
                    let full = bytes.len() >= row * self.h * 3 / 2;
                    let out = if full { rgb(bytes, self.w, self.h, row) } else { vec![] };
                    let _ = b.Unlock();
                    if full { return Ok(Frame { w: self.w, h: self.h, rgb: out }) }
                }
            }
            bail!("the camera gives no picture")
        }
    }

    impl Drop for Webcam {
        fn drop(&mut self) { unsafe { let _ = self.source.Shutdown(); } } // its light goes off
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_first_real_camera() {
        let n: Vec<String> = ["OBS Virtual Camera", "Integrated Webcam", "USB Camera"].map(String::from).to_vec();
        assert_eq!(pick(&n, ""), Some(1));
        assert_eq!(pick(&n, "USB Camera"), Some(2));
        assert_eq!(pick(&n, "gone"), None);
        assert_eq!(pick(&n[..1], ""), None);
    }
    #[test]
    fn colours() {
        // 2x2, lines of 4 bytes: white, black / grey, white, no colour
        let b = [235, 16, 0, 0, 126, 235, 0, 0, 128, 128, 0, 0];
        let p = rgb(&b, 2, 2, 4);
        assert_eq!(p.len(), 12);
        assert!(p[0] >= 254 && p[3] == 0 && (120..136).contains(&p[6]) && p[9] >= 254, "{p:?}");
        // red: high V
        let r = rgb(&[81, 81, 81, 81, 90, 240], 2, 2, 2);
        assert!(r[0] > 245 && r[1] < 10 && r[2] < 10, "{r:?}");
    }
}
