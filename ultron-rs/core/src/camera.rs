//! The PC's cameras, read straight from the system (Windows: Media Foundation, Linux: V4L2, Mac: AVFoundation in camera_mac.rs),
//! for Face ID (faceid.rs). Not through the dashboard's page: a page can be shown anything.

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

fn colour(l: u8, u: u8, v: u8) -> [u8; 3] {
    let (l, u, v) = (1.164 * (l as f32 - 16.0), u as f32 - 128.0, v as f32 - 128.0);
    [l + 1.596 * v, l - 0.392 * u - 0.813 * v, l + 2.017 * u].map(|v| v.clamp(0.0, 255.0) as u8)
}

/// YUYV (what many Linux cameras give) to red, green, blue. `row`: bytes in a line.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn rgb_yuyv(b: &[u8], w: usize, h: usize, row: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let two = y * row + x / 2 * 4;
            out.extend(colour(b[y * row + x * 2], b[two + 1], b[two + 3]));
        }
    }
    out
}

/// NV12 (what Windows' decoders give) to red, green, blue. `row`: bytes in a line.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn rgb(b: &[u8], w: usize, h: usize, row: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 3);
    let uv = row * h;
    for y in 0..h {
        for x in 0..w {
            let c = uv + y / 2 * row + x / 2 * 2;
            out.extend(colour(b[y * row + x], b[c], b[c + 1]));
        }
    }
    out
}

/// Two of the same kind: "HD Webcam", "HD Webcam (2)".
pub(crate) fn numbered(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for name in names {
        let same = out.iter().filter(|o| **o == name || o.starts_with(&format!("{name} ("))).count();
        out.push(if same > 0 { format!("{name} ({})", same + 1) } else { name });
    }
    out
}

/// The camera to open, or why there is none.
pub(crate) fn choose(names: &[String], wanted: &str) -> anyhow::Result<usize> {
    match pick(names, wanted) {
        Some(i) => Ok(i),
        None if wanted.is_empty() => anyhow::bail!("this {} has no camera", crate::platform::PC),
        None => anyhow::bail!("the camera \"{wanted}\" isn't there: choose another one in Settings"),
    }
}

#[cfg(windows)]
pub use win::{names, open};
#[cfg(target_os = "linux")]
pub use v4l2::{names, open};
#[cfg(target_os = "macos")]
pub use crate::camera_mac::{names, open};

#[cfg(target_os = "linux")]
mod v4l2 {
    use super::{choose, numbered, rgb, rgb_yuyv};
    use crate::faceid::{Camera, Frame};
    use anyhow::{anyhow, bail, Context as _};
    use std::path::PathBuf;
    use v4l::{buffer::Type, capability::Flags, frameinterval::FrameIntervalEnum, framesize::FrameSizeEnum};
    use v4l::{io::mmap::Stream, io::traits::CaptureStream, video::Capture, Device, Format, FourCC};

    /// What Ultron can read, the best first.
    const KINDS: [&[u8; 4]; 4] = [b"YUYV", b"NV12", b"MJPG", b"JPEG"];

    fn why(e: std::io::Error) -> anyhow::Error {
        match e.raw_os_error() {
            Some(libc::EACCES) => anyhow!("Linux doesn't let me use the camera: add yourself to the group \"video\" (sudo usermod -aG video $USER), then log in again"),
            Some(libc::EBUSY) => anyhow!("another program is using the camera"),
            Some(libc::ENODEV | libc::ENXIO | libc::EIO) => anyhow!("the camera was unplugged, or doesn't answer"),
            _ if e.kind() == std::io::ErrorKind::TimedOut => anyhow!("the camera gives no picture"),
            _ => anyhow!("the camera: {e}"),
        }
    }

    /// The cameras that give a picture in colours. (A camera has several entries: its settings, its infrared eye...)
    fn cameras() -> Vec<(String, PathBuf)> {
        let mut all: Vec<_> = v4l::context::enum_devices().into_iter().collect();
        all.sort_by_key(|n| n.index());
        let found: Vec<(String, PathBuf)> = all.into_iter().filter_map(|n| {
            let usable = match Device::with_path(n.path()) {
                Ok(d) => d.query_caps().is_ok_and(|c| c.capabilities.contains(Flags::VIDEO_CAPTURE)) && d.enum_formats().is_ok_and(|f| f.iter().any(|f| KINDS.contains(&&f.fourcc.repr))),
                // not allowed, or in use: it is there, and opening it will say what is wrong
                Err(e) => matches!(e.raw_os_error(), Some(libc::EACCES | libc::EBUSY)),
            };
            usable.then(|| (n.name().unwrap_or_else(|| "Camera".into()), n.path().to_path_buf()))
        }).collect();
        numbered(found.iter().map(|f| f.0.clone())).into_iter().zip(found.into_iter().map(|f| f.1)).collect()
    }

    pub fn names() -> Vec<String> { cameras().into_iter().map(|c| c.0).collect() }

    struct Webcam { stream: Stream<'static>, _device: Device, format: Format }

    pub fn open(name: &str) -> anyhow::Result<Box<dyn Camera>> {
        let mut all = cameras();
        let i = choose(&all.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), name)?;
        let device = Device::with_path(all.swap_remove(i).1).map_err(why)?;
        // the camera's own format nearest to 640x480, at 15 pictures a second or more
        let mut best: Option<(i64, Format)> = None;
        for (rank, kind) in KINDS.iter().enumerate() {
            let kind = FourCC::new(kind);
            for size in device.enum_framesizes(kind).unwrap_or_default() {
                let (w, h) = match size.size {
                    FrameSizeEnum::Discrete(d) => (d.width, d.height),
                    FrameSizeEnum::Stepwise(s) => (640.clamp(s.min_width, s.max_width), 480.clamp(s.min_height, s.max_height)),
                };
                let times = device.enum_frameintervals(kind, w, h).unwrap_or_default();
                let slow = !times.is_empty() && !times.iter().any(|t| match &t.interval {
                    FrameIntervalEnum::Discrete(f) => f.denominator as f64 / f.numerator.max(1) as f64 >= 14.5,
                    FrameIntervalEnum::Stepwise(s) => s.min.denominator as f64 / s.min.numerator.max(1) as f64 >= 14.5,
                });
                let cost = (w as i64 * h as i64 - 640 * 480).abs() + if slow { 10_000_000 } else { 0 } + if w < 480 { 1_000_000 } else { 0 } + rank as i64;
                if best.as_ref().is_none_or(|b| cost < b.0) { best = Some((cost, Format::new(w, h, kind))) }
            }
        }
        if let Some((_, f)) = &best { device.set_format(f).map_err(why)?; }
        let format = device.format().map_err(why)?;
        if !KINDS.contains(&&format.fourcc.repr) { bail!("the camera gives pictures I can't read ({})", format.fourcc) }
        let mut stream = Stream::with_buffers(&device, Type::VideoCapture, 4).map_err(why)?;
        stream.set_timeout(std::time::Duration::from_secs(8));
        Ok(Box::new(Webcam { stream, _device: device, format }))
    }

    /// One picture as the camera gives it. None: cut short (it happens when a camera starts).
    pub(super) fn frame(kind: &[u8; 4], b: &[u8], w: usize, h: usize, stride: usize) -> anyhow::Result<Option<Frame>> {
        let rgb = match kind {
            b"YUYV" => { let row = stride.max(w * 2); if b.len() < row * h { return Ok(None) } rgb_yuyv(b, w, h, row) }
            b"NV12" => { let row = stride.max(w); if b.len() < row * h * 3 / 2 { return Ok(None) } rgb(b, w, h, row) }
            _ => {
                let mut d = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(b));
                let Ok(p) = d.decode() else { return Ok(None) };
                let (w, h) = d.dimensions().context("a picture without a size")?;
                return Ok((p.len() == w * h * 3).then_some(Frame { w, h, rgb: p }));
            }
        };
        Ok(Some(Frame { w, h, rgb }))
    }

    impl Camera for Webcam {
        fn next(&mut self) -> anyhow::Result<Frame> {
            let f = &self.format;
            for _ in 0..60 {
                let (b, about) = self.stream.next().map_err(why)?;
                let used = if about.bytesused > 0 { (about.bytesused as usize).min(b.len()) } else { b.len() };
                if let Some(p) = frame(&f.fourcc.repr, &b[..used], f.width as usize, f.height as usize, f.stride as usize)? { return Ok(p) }
            }
            bail!("the camera gives no picture")
        }
    }
}

#[cfg(windows)]
mod win {
    use super::{choose, numbered, rgb};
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
            let (mut called, mut out) = (vec![], vec![]);
            for i in 0..n as usize {
                let Some(d) = std::ptr::read(list.add(i)) else { continue };
                let (mut s, mut len) = (PWSTR::null(), 0u32);
                let mut name = String::from("Camera");
                if d.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut s, &mut len).is_ok() {
                    name = s.to_string().unwrap_or(name);
                    CoTaskMemFree(Some(s.0 as *const _));
                }
                called.push(name);
                out.push(d);
            }
            if !list.is_null() { CoTaskMemFree(Some(list as *const _)); }
            Ok(numbered(called).into_iter().zip(out).collect())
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
        let i = choose(&all.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), name)?;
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
        // the same red as YUYV, lines of 6 bytes
        let y = rgb_yuyv(&[81, 90, 81, 240, 0, 0, 81, 90, 81, 240, 0, 0], 2, 2, 6);
        assert_eq!(y, r);
        assert_eq!(numbered(["Cam", "Cam", "USB"].map(String::from)), ["Cam", "Cam (2)", "USB"]);
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn a_camera_that_sends_jpegs() {
        use image::ImageEncoder as _;
        let mut b = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut b).write_image(&[200, 30, 30].repeat(16 * 8), 16, 8, image::ExtendedColorType::Rgb8).unwrap();
        let f = v4l2::frame(b"MJPG", &b, 16, 8, 0).unwrap().unwrap();
        assert!(f.w == 16 && f.h == 8 && f.rgb.len() == 384 && f.rgb[0] > 180 && f.rgb[1] < 60, "{:?}", &f.rgb[..3]);
        assert!(v4l2::frame(b"MJPG", &b[..20], 16, 8, 0).unwrap().is_none() && v4l2::frame(b"YUYV", &[0; 10], 16, 8, 32).unwrap().is_none());
    }
}
