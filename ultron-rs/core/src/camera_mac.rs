//! camera.rs on a Mac: AVFoundation gives the pictures one by one; the newest is kept until Face ID asks for it.
use crate::camera::{choose, numbered};
use crate::faceid::{Camera, Frame};
use anyhow::{anyhow, bail};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession, AVCaptureSessionPreset640x480, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::time::Duration;

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and this one has no Drop
    #[unsafe(super(NSObject))]
    #[ivars = SyncSender<Frame>]
    struct Eye;

    unsafe impl NSObjectProtocol for Eye {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Eye {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn seen(&self, _output: &AVCaptureOutput, buffer: &CMSampleBuffer, _connection: &AVCaptureConnection) {
            if let Some(f) = frame(buffer) {
                // Face ID is still busy with the last one: this one is dropped
                let _ = self.ivars().try_send(f);
            }
        }
    }
);

fn frame(buffer: &CMSampleBuffer) -> Option<Frame> {
    // SAFETY: the picture stays locked while it is read, and only its own lines are read
    unsafe {
        let p = buffer.image_buffer()?;
        if CVPixelBufferLockBaseAddress(&p, CVPixelBufferLockFlags::ReadOnly) != 0 { return None }
        let (w, h, row, from) = (CVPixelBufferGetWidth(&p), CVPixelBufferGetHeight(&p), CVPixelBufferGetBytesPerRow(&p), CVPixelBufferGetBaseAddress(&p).cast::<u8>());
        let out = (!from.is_null() && row >= w * 4 && w > 0 && h > 0).then(|| {
            let b = std::slice::from_raw_parts(from, row * h);
            Frame { w, h, rgb: b.chunks_exact(row).flat_map(|l| l[..w * 4].chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]])).collect() }
        });
        CVPixelBufferUnlockBaseAddress(&p, CVPixelBufferLockFlags::ReadOnly);
        out
    }
}

fn cameras() -> Vec<(String, Retained<AVCaptureDevice>)> {
    // (its replacement needs a list of every kind of camera Apple may ever sell)
    #[allow(deprecated)]
    let all: Vec<_> = unsafe { AVMediaTypeVideo.map(|k| AVCaptureDevice::devicesWithMediaType(k).to_vec()).unwrap_or_default() };
    numbered(all.iter().map(|d| unsafe { d.localizedName() }.to_string())).into_iter().zip(all).collect()
}
pub fn names() -> Vec<String> { cameras().into_iter().map(|c| c.0).collect() }

/// macOS asks the owner the first time.
fn allowed() -> anyhow::Result<()> {
    let no = || anyhow!("macOS doesn't let me use the camera: switch Ultron on in System Settings > Privacy & Security > Camera");
    let kind = unsafe { AVMediaTypeVideo }.ok_or_else(no)?;
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(kind) } {
        AVAuthorizationStatus::Authorized => Ok(()),
        AVAuthorizationStatus::NotDetermined => {
            let (tx, rx) = sync_channel(1);
            let done = block2::RcBlock::new(move |yes: objc2::runtime::Bool| { let _ = tx.try_send(yes.as_bool()); });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(kind, &done) };
            if rx.recv_timeout(Duration::from_secs(120)) == Ok(true) { Ok(()) } else { Err(no()) }
        }
        _ => Err(no()),
    }
}

struct Webcam {
    session: Retained<AVCaptureSession>,
    frames: Receiver<Frame>,
    _eye: Retained<Eye>,
}

pub fn open(name: &str) -> anyhow::Result<Box<dyn Camera>> {
    let mut all = cameras();
    let i = choose(&all.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), name)?;
    let device = all.swap_remove(i).1;
    allowed()?;
    let (tx, frames) = sync_channel(1);
    // SAFETY: Apple's usual steps, in their order; the delegate and the session live as long as the camera
    unsafe {
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device).map_err(|e| anyhow!("the camera: {}", e.localizedDescription()))?;
        let session = AVCaptureSession::new();
        let output = AVCaptureVideoDataOutput::new();
        let key = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
        let kind = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        output.setVideoSettings(Some(&NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[&**kind as &AnyObject])));
        output.setAlwaysDiscardsLateVideoFrames(true);
        let eye: Retained<Eye> = { let this = Eye::alloc().set_ivars(tx); msg_send![super(this), init] };
        output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*eye)), Some(&DispatchQueue::new("ultron.camera", None)));
        session.beginConfiguration();
        if session.canSetSessionPreset(AVCaptureSessionPreset640x480) { session.setSessionPreset(AVCaptureSessionPreset640x480); }
        if !session.canAddInput(&input) || !session.canAddOutput(&output) { bail!("another program is using the camera") }
        session.addInput(&input);
        session.addOutput(&output);
        session.commitConfiguration();
        session.startRunning();
        Ok(Box::new(Webcam { session, frames, _eye: eye }))
    }
}

impl Camera for Webcam {
    fn next(&mut self) -> anyhow::Result<Frame> {
        self.frames.recv_timeout(Duration::from_secs(8)).map_err(|_| anyhow!("the camera gives no picture"))
    }
}
impl Drop for Webcam {
    fn drop(&mut self) {
        unsafe { self.session.stopRunning() }
    }
}
