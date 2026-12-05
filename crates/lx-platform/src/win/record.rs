//! Screen recording to H.264 MP4 through Windows.Graphics.Capture and Media Foundation.
//!
//! One worker thread per recording owns everything: its own D3D11 device on the adapter that
//! drives the target monitor, the capture session, the sink writer and (optionally) a WASAPI
//! loopback thread. The UI thread only flips flags, so encoding can never stall it.
//!
//! Frame path, best first (the first one that works is used, see `Finished::gpu_frames`):
//! 1. GPU: capture texture -> crop copy -> D3D11 video processor converts BGRA to NV12 into a
//!    texture from a bounded sample pool -> encoder. No pixel crosses to the CPU.
//! 2. CPU: crop copy -> staging readback -> RGB32 memory buffer; Media Foundation converts and
//!    encodes. Used when the GPU path is refused at setup or on the first frame (some hardware
//!    encoders reject small sizes). `LAWYERX_RECORD_CPU=1` forces it, for testing.
//!
//! Timing: the output is constant frame rate. Each frame slot `n` is stamped `n / fps` on a
//! clock that starts at the first captured frame and stops while paused. Every slot repeats the
//! newest captured image, because Windows.Graphics.Capture sends nothing while the screen is
//! still. When the encoder falls behind, slots are skipped and counted in `dropped` instead of
//! queueing frames without bound.

use lx_core::Rect;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
    WAVE_FORMAT_PCM,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoIncrementMTAUsage, CoInitializeEx, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A whole monitor, by its id such as `\\.\DISPLAY1`. An odd width or height is rounded
    /// down to even (H.264 needs even dimensions), dropping the last column or row.
    Monitor(String),
    /// A rectangle in virtual-desktop physical pixels. It must lie on one monitor. Width and
    /// height are rounded down to even numbers, keeping the top-left corner; see `even_size`.
    Region(Rect),
}

#[derive(Clone, Debug)]
pub struct Options {
    /// Frames per second, normally 30 or 60. Accepted range 1..=120.
    pub fps: u32,
    /// None = choose from resolution and fps (`default_bitrate_kbps`).
    pub bitrate_kbps: Option<u32>,
    /// Draw the mouse pointer.
    pub cursor: bool,
    /// WASAPI loopback of the default output device, as AAC 48 kHz stereo in the same file.
    pub system_audio: bool,
    /// The output device to record (an endpoint id from `audio_devices`); None for the default.
    pub system_audio_device: Option<String>,
    /// Volume of the system audio, 1.0 as it plays.
    pub system_audio_gain: f32,
    /// Record a microphone too (its endpoint id, or the default one), mixed into the same
    /// track at this volume.
    pub microphone: Option<Option<String>>,
    pub microphone_gain: f32,
    /// The camera drawn into a corner of the video.
    pub camera: Option<super::camera::CameraOptions>,
    /// On an HDR monitor, capture FP16 and tone map it (ShareX's ScreenRecordHDRToneMapping);
    /// otherwise Windows' 8-bit conversion blows out HDR-aware apps.
    pub hdr_tone_mapping: bool,
    /// Fail rather than let Windows fall back to its software encoder (or a CPU copy).
    pub require_hardware: bool,
    /// Output .mp4. The parent folder must exist; an existing file is replaced.
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Finished {
    pub path: PathBuf,
    pub duration_ms: u64,
    /// Video samples written, including repeats of a still screen.
    pub frames: u64,
    /// Frame slots skipped because capture or the encoder could not keep up.
    pub dropped: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// Encoder name as Media Foundation reports it.
    pub encoder: String,
    /// True when Media Foundation picked a hardware encoder MFT.
    pub hardware_encoder: bool,
    /// True when frames went GPU-to-encoder without a CPU copy.
    pub gpu_frames: bool,
    /// True when the file has an AAC system-audio track.
    pub audio: bool,
    /// Where the audio track's samples came from; None without system audio.
    pub audio_sources: Option<AudioSources>,
}

/// Milliseconds of the audio track by origin. Padding is silence written because loopback
/// delivered nothing (nothing playing, device gone, or the stop tail).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioSources {
    pub device_ms: u64,
    /// Part of `device_ms` that Windows flagged as silent.
    pub flagged_silent_ms: u64,
    pub padded_ms: u64,
}

#[derive(Debug)]
pub enum RecordError {
    /// No attached monitor has this id. `available` lists the ids that exist.
    MonitorNotFound {
        id: String,
        available: Vec<String>,
    },
    /// The region is not fully inside any monitor (partly or wholly off the desktop).
    RegionOffScreen(Rect),
    /// The region covers parts of more than one monitor.
    RegionSpansMonitors {
        region: Rect,
        monitors: Vec<String>,
    },
    /// After rounding to even dimensions the region is below `MIN_SIDE` pixels.
    RegionTooSmall(Rect),
    InvalidOptions(String),
    /// The system cannot do this (no Windows.Graphics.Capture, no output device, ...).
    Unsupported(String),
    /// Direct3D device or capture session could not be created.
    Graphics(String),
    /// No frame arrived from the capture session.
    NoFrames,
    Encoder(String),
    Audio(String),
    Io(std::io::Error),
    /// The recording failed part way. `partial` describes the file that was still finalised.
    Interrupted {
        cause: String,
        partial: Box<Finished>,
    },
    /// The worker thread panicked or vanished.
    Worker(String),
}

impl std::fmt::Display for RecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MonitorNotFound { id, available } => {
                write!(
                    f,
                    "monitor {id} not found (available: {})",
                    available.join(", ")
                )
            }
            Self::RegionOffScreen(r) => write!(f, "region {r:?} is not inside any monitor"),
            Self::RegionSpansMonitors { region, monitors } => {
                write!(
                    f,
                    "region {region:?} spans several monitors ({})",
                    monitors.join(", ")
                )
            }
            Self::RegionTooSmall(r) => {
                write!(f, "region {r:?} is smaller than {MIN_SIDE}x{MIN_SIDE}")
            }
            Self::InvalidOptions(s) => write!(f, "invalid recording options: {s}"),
            Self::Unsupported(s) => write!(f, "unsupported: {s}"),
            Self::Graphics(s) => write!(f, "graphics: {s}"),
            Self::NoFrames => write!(f, "the capture session delivered no frames"),
            Self::Encoder(s) => write!(f, "encoder: {s}"),
            Self::Audio(s) => write!(f, "audio: {s}"),
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Interrupted { cause, partial } => {
                write!(
                    f,
                    "recording interrupted after {} ms: {cause}",
                    partial.duration_ms
                )
            }
            Self::Worker(s) => write!(f, "recording worker: {s}"),
        }
    }
}

impl std::error::Error for RecordError {}

impl From<std::io::Error> for RecordError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

type R<T> = Result<T, RecordError>;

fn enc(what: &'static str) -> impl Fn(windows::core::Error) -> RecordError {
    move |e| RecordError::Encoder(format!("{what}: {e}"))
}

fn gfx(what: &'static str) -> impl Fn(windows::core::Error) -> RecordError {
    move |e| RecordError::Graphics(format!("{what}: {e}"))
}

fn aud(what: &'static str) -> impl Fn(windows::core::Error) -> RecordError {
    move |e| RecordError::Audio(format!("{what}: {e}"))
}

/// Smallest accepted side after even rounding.
pub const MIN_SIDE: i32 = 16;

/// H.264 4:2:0 needs even dimensions. Rounds width and height down, keeping the top-left
/// corner, so the recording never shows pixels outside what was asked for.
pub fn even_size(r: Rect) -> Rect {
    Rect::new(r.x, r.y, r.w.max(0) & !1, r.h.max(0) & !1)
}

/// Bitrate for screen content when the caller gives none. About 0.1 bit per pixel per frame at
/// 30 fps, which keeps small text sharp; 60 fps gets about 1.5x, not 2x, because consecutive
/// frames differ less. Clamped to what every H.264 encoder at these sizes accepts.
pub fn default_bitrate_kbps(width: u32, height: u32, fps: u32) -> u32 {
    let bits_per_pixel_second = 3.0 * (fps.max(1) as f64 / 30.0).powf(0.6);
    let kbps = width as f64 * height as f64 * bits_per_pixel_second / 1000.0;
    kbps.clamp(1_000.0, 60_000.0).round() as u32
}

/// 100 ns timestamp of frame slot `n`. Integer maths so slot boundaries never drift.
fn slot_time(n: u64, fps: u32) -> i64 {
    (n as u128 * 10_000_000 / fps as u128) as i64
}

/// Picks the monitor and the crop (monitor-local) for a target. Pure, so it is unit-tested.
fn resolve(target: &Target, monitors: &[(String, Rect)]) -> R<(usize, Rect)> {
    match target {
        Target::Monitor(id) => {
            let Some(i) = monitors
                .iter()
                .position(|(m, _)| m.eq_ignore_ascii_case(id))
            else {
                return Err(RecordError::MonitorNotFound {
                    id: id.clone(),
                    available: monitors.iter().map(|(m, _)| m.clone()).collect(),
                });
            };
            let r = monitors[i].1;
            Ok((i, even_size(Rect::new(0, 0, r.w, r.h))))
        }
        Target::Region(region) => {
            if region.is_empty() {
                return Err(RecordError::RegionTooSmall(*region));
            }
            let hits: Vec<usize> = (0..monitors.len())
                .filter(|&i| monitors[i].1.intersect(region).is_some())
                .collect();
            if hits.len() > 1 {
                return Err(RecordError::RegionSpansMonitors {
                    region: *region,
                    monitors: hits.iter().map(|&i| monitors[i].0.clone()).collect(),
                });
            }
            let Some(&i) = hits.first() else {
                return Err(RecordError::RegionOffScreen(*region));
            };
            let m = monitors[i].1;
            if !m.contains_rect(region) {
                return Err(RecordError::RegionOffScreen(*region));
            }
            let even = even_size(*region);
            if even.w < MIN_SIDE || even.h < MIN_SIDE {
                return Err(RecordError::RegionTooSmall(*region));
            }
            Ok((i, even.translate(-m.x, -m.y)))
        }
    }
}

/// Capture frames are always physical pixels, but DXGI reports scaled coordinates to a
/// process that is not per-monitor DPI aware. When the two disagree, scale the crop so a
/// caller that forgot `init_process` still records the area it meant (to within a pixel).
fn physical_crop(crop: Rect, monitor: Rect, frame: SizeInt32) -> Rect {
    if monitor.w <= 0 || monitor.h <= 0 || (monitor.w == frame.Width && monitor.h == frame.Height) {
        return crop;
    }
    let sx = frame.Width as f64 / monitor.w as f64;
    let sy = frame.Height as f64 / monitor.h as f64;
    let x = (crop.x as f64 * sx).round() as i32;
    let y = (crop.y as f64 * sy).round() as i32;
    let w = ((crop.w as f64 * sx).round() as i32).min(frame.Width - x);
    let h = ((crop.h as f64 * sy).round() as i32).min(frame.Height - y);
    even_size(Rect::new(x, y, w, h))
}

struct OutputEntry {
    id: String,
    rect: Rect,
    adapter: IDXGIAdapter1,
    hmonitor: HMONITOR,
}

fn enumerate_outputs() -> R<Vec<OutputEntry>> {
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(gfx("CreateDXGIFactory1"))?;
    let mut out = Vec::new();
    let mut ai = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(ai) } {
        ai += 1;
        let mut oi = 0;
        while let Ok(output) = unsafe { adapter.EnumOutputs(oi) } {
            oi += 1;
            let Ok(d) = (unsafe { output.GetDesc() }) else {
                continue;
            };
            if !d.AttachedToDesktop.as_bool() {
                continue;
            }
            let r = d.DesktopCoordinates;
            out.push(OutputEntry {
                id: super::from_wide(&d.DeviceName),
                rect: Rect::from_ltrb(r.left, r.top, r.right, r.bottom),
                adapter: adapter.clone(),
                hmonitor: d.Monitor,
            });
        }
    }
    Ok(out)
}

/// Recording clock: runs from the first captured frame, stands still while paused.
#[derive(Clone, Copy, Debug, Default)]
struct Clock {
    started: Option<Instant>,
    paused_at: Option<Instant>,
    paused_total: Duration,
}

impl Clock {
    fn begin(&mut self, now: Instant) {
        self.started = Some(now);
        if self.paused_at.is_some() {
            self.paused_at = Some(now);
        }
    }

    fn pause(&mut self, now: Instant) {
        if self.paused_at.is_none() {
            self.paused_at = Some(now);
        }
    }

    fn resume(&mut self, now: Instant) {
        if let Some(p) = self.paused_at.take() {
            if self.started.is_some() {
                self.paused_total += now.saturating_duration_since(p);
            }
        }
    }

    fn paused(&self) -> bool {
        self.paused_at.is_some()
    }

    fn timeline(&self, now: Instant) -> Duration {
        let Some(s) = self.started else {
            return Duration::ZERO;
        };
        let end = self.paused_at.unwrap_or(now);
        end.saturating_duration_since(s)
            .saturating_sub(self.paused_total)
    }
}

/// What the worker is doing, as the UI should show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Creating the device, capture session and encoder, or waiting for the first frame.
    Starting,
    Recording,
    Paused,
    /// The worker stopped on an error; `stop` returns the full error.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Starting,
    Running,
    Failed(String),
}

struct Shared {
    stop: AtomicBool,
    clock: Mutex<Clock>,
    phase: Mutex<Phase>,
    phase_changed: Condvar,
}

impl Shared {
    fn clock(&self) -> Clock {
        *self.clock.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn set_phase(&self, p: Phase) {
        let mut g = self.phase.lock().unwrap_or_else(|p| p.into_inner());
        // The first failure is the one worth reporting.
        if !matches!(*g, Phase::Failed(_)) {
            *g = p;
        }
        self.phase_changed.notify_all();
    }

    fn phase(&self) -> Phase {
        self.phase.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

pub struct Recorder {
    shared: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<R<Finished>>>>,
}

#[derive(Clone)]
struct Job {
    monitor_id: String,
    crop: Rect,
    options: Options,
    force_cpu: bool,
}

impl Recorder {
    /// Starts recording on a background thread and returns at once. Options and the target are
    /// checked here (unknown monitor, region across monitors, missing folder). Device, capture
    /// and encoder setup then runs on the worker; it took 140 ms + 380 ms (AMD encoder start)
    /// on the reference machine, so it is not done on the caller's thread. Setup errors show
    /// up in `status`, `wait_started` and `stop`. The recording clock starts at the first
    /// captured frame, so nothing before that is in the file.
    pub fn start(target: Target, options: Options) -> Result<Recorder, RecordError> {
        if options.fps == 0 || options.fps > 120 {
            return Err(RecordError::InvalidOptions(format!(
                "fps {} (use 1..=120)",
                options.fps
            )));
        }
        if options.bitrate_kbps == Some(0) {
            return Err(RecordError::InvalidOptions("bitrate 0".into()));
        }
        let parent = options.path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(p) = parent {
            if !p.is_dir() {
                return Err(RecordError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("output folder {} does not exist", p.display()),
                )));
            }
        }
        let outputs = enumerate_outputs()?;
        let list: Vec<(String, Rect)> = outputs.iter().map(|o| (o.id.clone(), o.rect)).collect();
        let (index, crop) = resolve(&target, &list)?;
        let job = Job {
            monitor_id: list[index].0.clone(),
            crop,
            options,
            force_cpu: std::env::var("LAWYERX_RECORD_CPU")
                .map(|v| v == "1")
                .unwrap_or(false),
        };
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            clock: Mutex::new(Clock::default()),
            phase: Mutex::new(Phase::Starting),
            phase_changed: Condvar::new(),
        });
        let worker_shared = shared.clone();
        let worker = std::thread::Builder::new()
            .name("lx-record".into())
            .spawn(move || {
                let s = worker_shared.clone();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_worker(job, worker_shared)
                }));
                let r = r.unwrap_or_else(|p| Err(RecordError::Worker(panic_text(&p))));
                if let Err(e) = &r {
                    s.set_phase(Phase::Failed(e.to_string()));
                }
                r
            })
            .map_err(|e| RecordError::Worker(format!("spawn: {e}")))?;
        Ok(Recorder {
            shared,
            worker: Mutex::new(Some(worker)),
        })
    }

    /// Blocks up to `timeout` until frames are flowing. Ok(true) = recording, Ok(false) = still
    /// starting, Err = setup failed (the worker's own error; `stop` then reports only its text).
    #[cfg(test)]
    pub fn wait_started(&self, timeout: Duration) -> Result<bool, RecordError> {
        let g = self.shared.phase.lock().unwrap_or_else(|p| p.into_inner());
        let (g, _) = self
            .shared
            .phase_changed
            .wait_timeout_while(g, timeout, |p| *p == Phase::Starting)
            .unwrap_or_else(|p| p.into_inner());
        match g.clone() {
            Phase::Starting => Ok(false),
            Phase::Running => Ok(true),
            Phase::Failed(text) => {
                drop(g);
                let handle = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take();
                match handle.map(|h| h.join()) {
                    Some(Ok(Err(e))) => Err(e),
                    Some(Err(p)) => Err(RecordError::Worker(panic_text(&p))),
                    _ => Err(RecordError::Worker(text)),
                }
            }
        }
    }

    pub fn status(&self) -> Status {
        match self.shared.phase() {
            Phase::Starting => Status::Starting,
            Phase::Failed(t) => Status::Failed(t),
            Phase::Running if self.shared.clock().paused() => Status::Paused,
            Phase::Running => Status::Recording,
        }
    }

    /// Recorded time so far, excluding pauses. Zero until the first frame arrives.
    pub fn elapsed(&self) -> Duration {
        self.shared.clock().timeline(Instant::now())
    }

    pub fn is_paused(&self) -> bool {
        self.shared.clock().paused()
    }

    /// Takes effect at once, also before the first frame. Nothing is written while paused and
    /// the timeline continues seamlessly on `resume`.
    pub fn pause(&self) {
        self.shared
            .clock
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pause(Instant::now());
    }

    pub fn resume(&self) {
        self.shared
            .clock
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .resume(Instant::now());
    }

    /// Stops, finalises the file and returns what was written. Blocks until the file is complete.
    /// Called before the first frame arrived, it waits for that frame (normally a few ms after
    /// setup) and writes a one-frame video.
    pub fn stop(self) -> Result<Finished, RecordError> {
        self.finish()
    }

    fn finish(&self) -> R<Finished> {
        self.shared.stop.store(true, Ordering::SeqCst);
        let handle = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take();
        let Some(w) = handle else {
            return Err(match self.shared.phase() {
                Phase::Failed(t) => RecordError::Worker(t),
                _ => RecordError::Worker("already stopped".into()),
            });
        };
        w.join()
            .unwrap_or_else(|p| Err(RecordError::Worker(panic_text(&p))))
    }
}

impl Drop for Recorder {
    /// Dropping without `stop` still finalises the file, so it is never left without an index.
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

fn panic_text(p: &Box<dyn std::any::Any + Send>) -> String {
    let msg = p
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into());
    format!("panicked: {msg}")
}

/// Undoes CoInitializeEx and MFStartup in reverse order when the worker exits by any path.
struct ComMf {
    mf: bool,
}

impl Drop for ComMf {
    fn drop(&mut self) {
        unsafe {
            if self.mf {
                let _ = MFShutdown();
            }
            CoUninitialize();
        }
    }
}

/// Keeps the process's multithreaded apartment alive for good. windows-rs caches WinRT
/// activation factories in statics; when the last MTA thread uninitialises COM those cached
/// pointers die with the apartment, and the next recording crashed (access violation) on them.
fn keep_mta_alive() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let _ = CoIncrementMTAUsage();
    });
}

fn run_worker(job: Job, shared: Arc<Shared>) -> R<Finished> {
    keep_mta_alive();
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut guard = ComMf { mf: false };
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(enc("MFStartup"))?;
    guard.mf = true;
    let mut session = Session::open(&job, shared)?;
    let result = session.run();
    drop(session);
    drop(guard);
    result
}

struct Capture {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    d3d: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    crop: Rect,
    /// Newest captured image, cropped. Kept so still screens can be repeated.
    current: ID3D11Texture2D,
    format: DirectXPixelFormat,
    /// On an HDR monitor with tone mapping: the cropped FP16 frame and what draws it into
    /// `current`.
    hdr: Option<HdrPass>,
}

struct HdrPass {
    color: super::hdr::ColorInfo,
    tone: super::hdr::ToneMap,
    frame: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    target: ID3D11RenderTargetView,
}

impl Capture {
    fn open(entry: &OutputEntry, crop: Rect, cursor: bool, tone_map: bool) -> R<(Capture, bool)> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(RecordError::Unsupported(
                "Windows.Graphics.Capture is not available".into(),
            ));
        }
        let (device, ctx, video) = create_device(&entry.adapter)?;
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(gfx("GraphicsCaptureItem factory"))?;
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForMonitor(entry.hmonitor) }.map_err(gfx("CreateForMonitor"))?;
        let dxgi: IDXGIDevice = device.cast().map_err(gfx("IDXGIDevice"))?;
        let d3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|i| i.cast())
            .map_err(gfx("CreateDirect3D11DeviceFromDXGIDevice"))?;
        let pool_size = item.Size().map_err(gfx("item size"))?;
        let crop = physical_crop(crop, entry.rect, pool_size);
        let color = if tone_map { super::hdr::ColorInfo::of(entry.hmonitor) } else { super::hdr::ColorInfo::SDR };
        let format = if color.hdr { DirectXPixelFormat::R16G16B16A16Float } else { DirectXPixelFormat::B8G8R8A8UIntNormalized };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d,
            format,
            2,
            pool_size,
        )
        .map_err(gfx("CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(gfx("CreateCaptureSession"))?;
        // Both setters need newer Windows builds; a refusal must not stop the recording.
        let _ = session.SetIsCursorCaptureEnabled(cursor);
        let _ = session.SetIsBorderRequired(false);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: crop.w as u32,
            Height: crop.h as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut current = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut current)) }
            .map_err(gfx("CreateTexture2D"))?;
        let current: ID3D11Texture2D = current.unwrap();
        let hdr = if color.hdr {
            let fdesc = D3D11_TEXTURE2D_DESC {
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..desc
            };
            let (mut frame, mut view, mut target) = (None, None, None);
            unsafe {
                device.CreateTexture2D(&fdesc, None, Some(&mut frame)).map_err(gfx("CreateTexture2D FP16"))?;
                device.CreateShaderResourceView(frame.as_ref().unwrap(), None, Some(&mut view)).map_err(gfx("CreateShaderResourceView"))?;
                device.CreateRenderTargetView(&current, None, Some(&mut target)).map_err(gfx("CreateRenderTargetView"))?;
            }
            let tone = super::hdr::ToneMap::new(&device).map_err(gfx("HDR tone mapping shader"))?;
            log::info!("recording: HDR monitor (SDR white {:.2}, peak {} nits), tone mapping", color.sdr_white_scale, color.peak_nits);
            Some(HdrPass { color, tone, frame: frame.unwrap(), view: view.unwrap(), target: target.unwrap() })
        } else {
            None
        };
        session.StartCapture().map_err(gfx("StartCapture"))?;
        Ok((
            Capture {
                device,
                ctx,
                d3d,
                pool,
                session,
                pool_size,
                crop,
                current,
                format,
                hdr,
            },
            video,
        ))
    }

    /// Copies the newest waiting frame (if any) into `current` and hands every frame back to
    /// the pool at once, so capture never stalls behind the encoder.
    fn take_latest(&mut self) -> R<bool> {
        let mut latest = None;
        loop {
            match self.pool.TryGetNextFrame() {
                Ok(f) => latest = Some(f),
                // An empty pool comes back as a null object, which the crate maps to an error
                // carrying S_OK.
                Err(e) if e.code().is_ok() => break,
                Err(e) => return Err(RecordError::Graphics(format!("TryGetNextFrame: {e}"))),
            }
        }
        let Some(frame) = latest else {
            return Ok(false);
        };
        let size = frame.ContentSize().map_err(gfx("ContentSize"))?;
        let surface = frame.Surface().map_err(gfx("frame surface"))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(gfx("IDirect3DDxgiInterfaceAccess"))?;
        let tex: ID3D11Texture2D =
            unsafe { access.GetInterface() }.map_err(gfx("frame texture"))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut desc) };
        // A resolution change leaves the old crop partly outside; copy what still exists.
        let valid = Rect::new(
            0,
            0,
            (desc.Width as i32).min(size.Width),
            (desc.Height as i32).min(size.Height),
        );
        if let Some(r) = self.crop.intersect(&valid) {
            let b = D3D11_BOX {
                left: r.x as u32,
                top: r.y as u32,
                front: 0,
                right: r.right() as u32,
                bottom: r.bottom() as u32,
                back: 1,
            };
            let into = self.hdr.as_ref().map(|h| &h.frame).unwrap_or(&self.current);
            unsafe {
                self.ctx.CopySubresourceRegion(
                    into,
                    0,
                    (r.x - self.crop.x) as u32,
                    (r.y - self.crop.y) as u32,
                    0,
                    &tex,
                    0,
                    Some(&b),
                )
            };
        }
        let _ = frame.Close();
        if let Some(h) = &self.hdr {
            let lock = self.device.cast::<ID3D11Multithread>().ok();
            if let Some(m) = &lock {
                unsafe { m.Enter() };
            }
            h.tone.draw(&self.ctx, &h.target, &h.view, 0, 0, self.crop.w as u32, self.crop.h as u32, h.color);
            if let Some(m) = &lock {
                unsafe { m.Leave() };
            }
        }
        if size.Width != self.pool_size.Width || size.Height != self.pool_size.Height {
            self.pool_size = size;
            let _ = self.pool.Recreate(
                &self.d3d,
                self.format,
                2,
                size,
            );
        }
        Ok(true)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// Device with video support when the driver offers it (needed for the GPU NV12 path).
fn create_device(adapter: &IDXGIAdapter1) -> R<(ID3D11Device, ID3D11DeviceContext, bool)> {
    let try_flags = |flags: D3D11_CREATE_DEVICE_FLAG| {
        let mut device = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
        }
        .map(|_| (device.unwrap(), ctx.unwrap()))
    };
    let (device, ctx, video) =
        match try_flags(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT) {
            Ok((d, c)) => (d, c, true),
            Err(_) => {
                let (d, c) = try_flags(D3D11_CREATE_DEVICE_BGRA_SUPPORT)
                    .map_err(gfx("D3D11CreateDevice"))?;
                (d, c, false)
            }
        };
    // The encoder MFT uses the device from its own threads.
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
    }
    Ok((device, ctx, video))
}

/// BGRA -> NV12 (BT.709 limited range) on the GPU's video engine.
struct Converter {
    vctx: ID3D11VideoContext,
    vdev: ID3D11VideoDevice,
    venum: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    input: ID3D11VideoProcessorInputView,
    /// Output views per pool texture; the pool recycles a handful, so this stays small.
    views: Vec<(usize, u32, ID3D11VideoProcessorOutputView)>,
}

impl Converter {
    fn new(cap: &Capture, fps: u32) -> windows::core::Result<Converter> {
        let vdev: ID3D11VideoDevice = cap.device.cast()?;
        let vctx: ID3D11VideoContext = cap.ctx.cast()?;
        let (w, h) = (cap.crop.w as u32, cap.crop.h as u32);
        let rate = DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: w,
            InputHeight: h,
            OutputFrameRate: rate,
            OutputWidth: w,
            OutputHeight: h,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let venum = unsafe { vdev.CreateVideoProcessorEnumerator(&desc)? };
        let vp = unsafe { vdev.CreateVideoProcessor(&venum, 0)? };
        unsafe {
            if let Ok(v1) = vctx.cast::<ID3D11VideoContext1>() {
                v1.VideoProcessorSetStreamColorSpace1(
                    &vp,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                v1.VideoProcessorSetOutputColorSpace1(
                    &vp,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                );
            }
            vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
        }
        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let mut input = None;
        unsafe {
            vdev.CreateVideoProcessorInputView(&cap.current, &venum, &in_desc, Some(&mut input))?
        };
        Ok(Converter {
            vctx,
            vdev,
            venum,
            vp,
            input: input.unwrap(),
            views: Vec::new(),
        })
    }

    fn convert(&mut self, target: &ID3D11Texture2D, subresource: u32) -> windows::core::Result<()> {
        let key = target.as_raw() as usize;
        let view = match self
            .views
            .iter()
            .find(|(k, s, _)| *k == key && *s == subresource)
        {
            Some((_, _, v)) => v.clone(),
            None => {
                let desc = if subresource == 0 {
                    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                            Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                        },
                    }
                } else {
                    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                            Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                                MipSlice: 0,
                                FirstArraySlice: subresource,
                                ArraySize: 1,
                            },
                        },
                    }
                };
                let mut v = None;
                unsafe {
                    self.vdev.CreateVideoProcessorOutputView(
                        target,
                        &self.venum,
                        &desc,
                        Some(&mut v),
                    )?
                };
                let v = v.unwrap();
                if self.views.len() >= 32 {
                    self.views.clear();
                }
                self.views.push((key, subresource, v.clone()));
                v
            }
        };
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.input.clone())),
            ..Default::default()
        };
        let r = unsafe {
            self.vctx
                .VideoProcessorBlt(&self.vp, &view, 0, std::slice::from_ref(&stream))
        };
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        r
    }
}

enum FramePath {
    Gpu {
        allocator: IMFVideoSampleAllocatorEx,
        converter: Converter,
        _manager: IMFDXGIDeviceManager,
    },
    Cpu {
        staging: ID3D11Texture2D,
    },
}

struct Encoder {
    writer: IMFSinkWriter,
    stream: IMFByteStream,
    video: u32,
    audio: Option<u32>,
    path: FramePath,
    name: String,
    hardware: bool,
    inspected: bool,
}

const AUDIO_RATE: u32 = 48_000;
const AUDIO_CHANNELS: u32 = 2;

fn set_video_common(t: &IMFMediaType, w: u32, h: u32, fps: u32) -> windows::core::Result<()> {
    unsafe {
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
    }
    Ok(())
}

impl Encoder {
    fn open(job: &Job, cap: &Capture, gpu: bool) -> R<Encoder> {
        let (w, h) = (cap.crop.w as u32, cap.crop.h as u32);
        let fps = job.options.fps;
        let kbps = job
            .options
            .bitrate_kbps
            .unwrap_or_else(|| default_bitrate_kbps(w, h, fps));
        let mut path = None;
        let mut manager = None;
        if gpu {
            let mut token = 0;
            let mut m = None;
            unsafe { MFCreateDXGIDeviceManager(&mut token, &mut m) }
                .map_err(enc("MFCreateDXGIDeviceManager"))?;
            let m = m.unwrap();
            unsafe { m.ResetDevice(&cap.device, token) }.map_err(enc("ResetDevice"))?;
            manager = Some(m);
        }
        let attrs = unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 8).map_err(enc("MFCreateAttributes"))?;
            let a = a.unwrap();
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
                .map_err(enc("attr"))?;
            a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)
                .map_err(enc("attr"))?;
            // No B-frames and no deep look-ahead: the encoder holds fewer pool samples.
            a.SetUINT32(&MF_LOW_LATENCY, 1).map_err(enc("attr"))?;
            // MF_MPEG4SINK_MOOV_BEFORE_MDAT (fast start) is deliberately not set: on the
            // reference machine it fails Finalize with a write-only stream and, with a
            // read-write one, writes sample offsets that no longer match (ffmpeg cannot decode).
            if let Some(m) = &manager {
                a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m)
                    .map_err(enc("attr"))?;
                // The bounded sample pool is the back-pressure; the writer must not block us.
                a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)
                    .map_err(enc("attr"))?;
            }
            a
        };
        let url = HSTRING::from(job.options.path.as_os_str());
        let stream = unsafe {
            MFCreateFile(
                MF_ACCESSMODE_READWRITE,
                MF_OPENMODE_DELETE_IF_EXIST,
                MF_FILEFLAGS_NONE,
                &url,
            )
        }
        .map_err(|e| RecordError::Io(std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF)))?;
        let writer = unsafe { MFCreateSinkWriterFromURL(&url, &stream, &attrs) }
            .map_err(enc("MFCreateSinkWriterFromURL"))?;

        let out = unsafe { MFCreateMediaType() }.map_err(enc("MFCreateMediaType"))?;
        let input = unsafe { MFCreateMediaType() }.map_err(enc("MFCreateMediaType"))?;
        (|| unsafe {
            set_video_common(&out, w, h, fps)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, kbps.saturating_mul(1000))?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            set_video_common(&input, w, h, fps)?;
            if gpu {
                input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
                input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
            } else {
                input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
                // Positive stride = top row first. Without it RGB is read bottom-up.
                input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?;
            }
            Ok(())
        })()
        .map_err(enc("video media type"))?;
        let video = unsafe { writer.AddStream(&out) }.map_err(enc("AddStream video"))?;
        // MF_MT_AVG_BITRATE alone left the AMD encoder in strict CBR at twice the requested
        // rate at 60 fps, padding still screens to the full rate. Peak-constrained VBR with an
        // explicit mean fixes both; encoders that ignore these keys keep their default.
        let params = unsafe {
            let mut a = None;
            MFCreateAttributes(&mut a, 3).map_err(enc("MFCreateAttributes"))?;
            let a = a.unwrap();
            let bps = kbps.saturating_mul(1000);
            a.SetUINT32(
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32,
            )
            .map_err(enc("attr"))?;
            a.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, bps)
                .map_err(enc("attr"))?;
            a.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, bps.saturating_mul(2))
                .map_err(enc("attr"))?;
            a
        };
        unsafe { writer.SetInputMediaType(video, &input, &params) }
            .map_err(enc("SetInputMediaType video"))?;

        let audio = if job.options.system_audio || job.options.microphone.is_some() {
            let aout = unsafe { MFCreateMediaType() }.map_err(enc("MFCreateMediaType"))?;
            let ain = unsafe { MFCreateMediaType() }.map_err(enc("MFCreateMediaType"))?;
            (|| unsafe {
                for t in [&aout, &ain] {
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE)?;
                    t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS)?;
                    t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                }
                aout.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                // 24000 bytes/s = 192 kbit/s, one of the four rates the Microsoft AAC encoder takes.
                aout.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
                ain.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, AUDIO_CHANNELS * 2)?;
                ain.SetUINT32(
                    &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    AUDIO_RATE * AUDIO_CHANNELS * 2,
                )?;
                Ok(())
            })()
            .map_err(enc("audio media type"))?;
            let s = unsafe { writer.AddStream(&aout) }.map_err(enc("AddStream audio"))?;
            unsafe { writer.SetInputMediaType(s, &ain, None) }
                .map_err(enc("SetInputMediaType audio"))?;
            Some(s)
        } else {
            None
        };

        if let Some(m) = manager {
            let converter = Converter::new(cap, fps).map_err(enc("video processor"))?;
            let allocator: IMFVideoSampleAllocatorEx = unsafe {
                let mut p = std::ptr::null_mut();
                MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut p)
                    .map_err(enc("sample allocator"))?;
                IMFVideoSampleAllocatorEx::from_raw(p)
            };
            unsafe {
                allocator
                    .SetDirectXManager(&m)
                    .map_err(enc("allocator device"))?;
                let mut a = None;
                MFCreateAttributes(&mut a, 2).map_err(enc("MFCreateAttributes"))?;
                let a = a.unwrap();
                a.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)
                    .map_err(enc("attr"))?;
                a.SetUINT32(&MF_SA_D3D11_USAGE, D3D11_USAGE_DEFAULT.0 as u32)
                    .map_err(enc("attr"))?;
                // Eight frames in flight is plenty for a low-latency encoder; when all are busy
                // the encoder is behind and the next slot is dropped.
                allocator
                    .InitializeSampleAllocatorEx(4, 8, &a, &input)
                    .map_err(enc("InitializeSampleAllocatorEx"))?;
            }
            path = Some(FramePath::Gpu {
                allocator,
                converter,
                _manager: m,
            });
        }
        let path = match path {
            Some(p) => p,
            None => {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut s = None;
                unsafe { cap.device.CreateTexture2D(&desc, None, Some(&mut s)) }
                    .map_err(gfx("staging texture"))?;
                FramePath::Cpu {
                    staging: s.unwrap(),
                }
            }
        };
        unsafe { writer.BeginWriting() }.map_err(enc("BeginWriting"))?;
        Ok(Encoder {
            writer,
            stream,
            video,
            audio,
            path,
            name: String::new(),
            hardware: false,
            inspected: false,
        })
    }

    /// Writes slot `n`. Returns false when the slot had to be dropped (encoder behind).
    fn write_video(&mut self, cap: &Capture, n: u64, fps: u32) -> R<bool> {
        let t0 = slot_time(n, fps);
        let dur = slot_time(n + 1, fps) - t0;
        let sample = match &mut self.path {
            FramePath::Gpu {
                allocator,
                converter,
                ..
            } => {
                let sample = match unsafe { allocator.AllocateSample() } {
                    Ok(s) => s,
                    Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(false),
                    Err(e) => return Err(RecordError::Encoder(format!("AllocateSample: {e}"))),
                };
                unsafe {
                    let buffer = sample.GetBufferByIndex(0).map_err(enc("sample buffer"))?;
                    let dxgi: IMFDXGIBuffer = buffer.cast().map_err(enc("IMFDXGIBuffer"))?;
                    let mut p = std::ptr::null_mut();
                    dxgi.GetResource(&ID3D11Texture2D::IID, &mut p)
                        .map_err(enc("buffer texture"))?;
                    let tex = ID3D11Texture2D::from_raw(p);
                    let sub = dxgi.GetSubresourceIndex().map_err(enc("subresource"))?;
                    converter
                        .convert(&tex, sub)
                        .map_err(enc("VideoProcessorBlt"))?;
                    let len = buffer.GetMaxLength().map_err(enc("buffer length"))?;
                    buffer.SetCurrentLength(len).map_err(enc("buffer length"))?;
                }
                sample
            }
            FramePath::Cpu { staging } => unsafe {
                let (w, h) = (cap.crop.w as usize, cap.crop.h as usize);
                cap.ctx.CopyResource(&*staging, &cap.current);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                cap.ctx
                    .Map(&*staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(gfx("Map staging"))?;
                let row = w * 4;
                let filled = (|| {
                    let buffer = MFCreateMemoryBuffer((row * h) as u32)?;
                    let mut dst = std::ptr::null_mut();
                    buffer.Lock(&mut dst, None, None)?;
                    for y in 0..h {
                        std::ptr::copy_nonoverlapping(
                            (mapped.pData as *const u8).add(y * mapped.RowPitch as usize),
                            dst.add(y * row),
                            row,
                        );
                    }
                    buffer.Unlock()?;
                    buffer.SetCurrentLength((row * h) as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buffer)?;
                    Ok::<_, windows::core::Error>(sample)
                })();
                cap.ctx.Unmap(&*staging, 0);
                filled.map_err(enc("frame buffer"))?
            },
        };
        unsafe {
            sample.SetSampleTime(t0).map_err(enc("SetSampleTime"))?;
            // Without a duration the last frame is zero-length and the file comes up short.
            sample
                .SetSampleDuration(dur)
                .map_err(enc("SetSampleDuration"))?;
            self.writer
                .WriteSample(self.video, &sample)
                .map_err(enc("WriteSample video"))?;
        }
        if !self.inspected {
            self.inspected = true;
            self.inspect();
        }
        Ok(true)
    }

    /// Asks the sink writer which encoder it inserted, so the report is fact, not assumption.
    fn inspect(&mut self) {
        let Ok(ex) = self.writer.cast::<IMFSinkWriterEx>() else {
            return;
        };
        for i in 0..8 {
            let mut cat = windows::core::GUID::zeroed();
            let mut t = None;
            if unsafe { ex.GetTransformForStream(self.video, i, Some(&mut cat), &mut t) }.is_err() {
                break;
            }
            if cat != MFT_CATEGORY_VIDEO_ENCODER {
                continue;
            }
            let Some(t) = t else { continue };
            if let Ok(a) = unsafe { t.GetAttributes() } {
                let read = |key: &windows::core::GUID| unsafe {
                    let n = a.GetStringLength(key).ok()?;
                    let mut buf = vec![0u16; n as usize + 1];
                    a.GetString(key, &mut buf, None).ok()?;
                    Some(super::from_wide(&buf))
                };
                let url = read(&MFT_ENUM_HARDWARE_URL_Attribute);
                self.hardware = url.is_some();
                self.name = read(&MFT_FRIENDLY_NAME_Attribute)
                    .or(url)
                    .unwrap_or_default();
            }
            if self.name.is_empty() {
                self.name = if self.hardware {
                    "hardware H.264 encoder"
                } else {
                    "Microsoft H.264 software encoder"
                }
                .into();
            }
            return;
        }
    }

    /// Writes interleaved 16-bit stereo PCM starting at audio frame `at`.
    fn write_audio(&self, pcm: &[i16], at: u64) -> R<()> {
        let Some(stream) = self.audio else {
            return Ok(());
        };
        if pcm.is_empty() {
            return Ok(());
        }
        let frames = (pcm.len() / AUDIO_CHANNELS as usize) as u64;
        let ts = |f: u64| (f as u128 * 10_000_000 / AUDIO_RATE as u128) as i64;
        unsafe {
            let bytes = (pcm.len() * 2) as u32;
            let buffer = MFCreateMemoryBuffer(bytes).map_err(enc("audio buffer"))?;
            let mut dst = std::ptr::null_mut();
            buffer
                .Lock(&mut dst, None, None)
                .map_err(enc("audio lock"))?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, dst, bytes as usize);
            buffer.Unlock().map_err(enc("audio unlock"))?;
            buffer
                .SetCurrentLength(bytes)
                .map_err(enc("audio length"))?;
            let sample = MFCreateSample().map_err(enc("audio sample"))?;
            sample.AddBuffer(&buffer).map_err(enc("audio sample"))?;
            sample.SetSampleTime(ts(at)).map_err(enc("audio time"))?;
            sample
                .SetSampleDuration(ts(at + frames) - ts(at))
                .map_err(enc("audio time"))?;
            self.writer
                .WriteSample(stream, &sample)
                .map_err(enc("WriteSample audio"))?;
        }
        Ok(())
    }

    /// Abandons the file: closes the byte stream so the path can be deleted or reopened.
    fn close(&self) {
        unsafe {
            let _ = self.stream.Close();
        }
    }

    fn finalize(&self) -> R<()> {
        unsafe { self.writer.Finalize() }.map_err(enc("Finalize"))
    }
}

/// High-resolution waitable timer: plain Sleep rounds up to the 1-15.6 ms scheduler tick,
/// which would jitter 60 fps slots by up to a whole frame.
struct Waiter(Option<HANDLE>);

impl Waiter {
    fn new() -> Waiter {
        let h = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        Waiter(h.ok())
    }

    fn sleep(&self, d: Duration) {
        if d.is_zero() {
            return;
        }
        if let Some(h) = self.0 {
            let due = -((d.as_nanos() / 100).max(1) as i64);
            unsafe {
                if SetWaitableTimer(h, &due, 0, None, None, false).is_ok() {
                    WaitForSingleObject(h, INFINITE);
                    return;
                }
            }
        }
        std::thread::sleep(d);
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }
}

struct Session {
    shared: Arc<Shared>,
    job: Job,
    cap: Capture,
    encoder: Encoder,
    /// Each audio source (system audio, microphone) with what it delivered and not yet mixed.
    audio: Vec<(AudioCapture, std::collections::VecDeque<i16>)>,
    audio_written: u64,
    /// The camera overlay: the camera and what draws it into the frame.
    camera: Option<(super::camera::Camera, super::camera::Overlay)>,
    /// Silence the worker itself wrote (stop tail, dead loopback thread), in frames.
    audio_tail_padded: u64,
    frames: u64,
    dropped: u64,
    /// Next frame slot to fill.
    next: u64,
}

impl Session {
    fn open(job: &Job, shared: Arc<Shared>) -> R<Session> {
        let outputs = enumerate_outputs()?;
        let entry = outputs
            .iter()
            .find(|o| o.id == job.monitor_id)
            .ok_or_else(|| RecordError::MonitorNotFound {
                id: job.monitor_id.clone(),
                available: outputs.iter().map(|o| o.id.clone()).collect(),
            })?;
        let (cap, video_support) = Capture::open(entry, job.crop, job.options.cursor, job.options.hdr_tone_mapping)?;
        let job = job.clone();
        let encoder =
            match (video_support && !job.force_cpu).then(|| Encoder::open(&job, &cap, true)) {
                Some(Ok(e)) => e,
                Some(Err(e)) => {
                    log::warn!("recording: GPU frame path refused ({e}); using CPU readback");
                    Encoder::open(&job, &cap, false)?
                }
                None => Encoder::open(&job, &cap, false)?,
            };
        let camera = match &job.options.camera {
            Some(o) => {
                let started = super::camera::Camera::start(o).and_then(|c| super::camera::Overlay::new(&cap.current, cap.crop.w as u32, cap.crop.h as u32, o.clone()).map(|ov| (c, ov)));
                match started {
                    Ok(c) => Some(c),
                    Err(e) => {
                        encoder.close();
                        let _ = std::fs::remove_file(&job.options.path);
                        return Err(RecordError::Unsupported(e));
                    }
                }
            }
            None => None,
        };
        let mut sources = Vec::new();
        if job.options.system_audio {
            sources.push(AudioSource { loopback: true, device: job.options.system_audio_device.clone(), gain: job.options.system_audio_gain });
        }
        if let Some(mic) = &job.options.microphone {
            sources.push(AudioSource { loopback: false, device: mic.clone(), gain: job.options.microphone_gain });
        }
        let mut audio = Vec::new();
        for src in sources {
            match AudioCapture::start(shared.clone(), src) {
                Ok(a) => audio.push((a, std::collections::VecDeque::new())),
                Err(e) => {
                    // The encoder already created the file; leave nothing half-made behind.
                    encoder.close();
                    let _ = std::fs::remove_file(&job.options.path);
                    return Err(e);
                }
            }
        }
        Ok(Session {
            shared,
            job,
            cap,
            encoder,
            audio,
            camera,
            audio_written: 0,
            audio_tail_padded: 0,
            frames: 0,
            dropped: 0,
            next: 0,
        })
    }

    fn stopping(&self) -> bool {
        self.shared.stop.load(Ordering::SeqCst)
    }

    fn run(&mut self) -> R<Finished> {
        let waiter = Waiter::new();
        // The clock starts with the first real frame, so the video never opens on black.
        let first_deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if self.cap.take_latest()? {
                self.shared
                    .clock
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .begin(Instant::now());
                self.shared.set_phase(Phase::Running);
                break;
            }
            if Instant::now() > first_deadline {
                self.encoder.close();
                self.discard_file();
                return Err(RecordError::NoFrames);
            }
            waiter.sleep(Duration::from_millis(2));
        }
        let result = self.record(&waiter);
        let end = self.finish();
        match (result, end) {
            (Ok(()), Ok(f)) => Ok(f),
            (Err(e), Ok(f)) => Err(RecordError::Interrupted {
                cause: e.to_string(),
                partial: Box::new(f),
            }),
            (_, Err(e)) => Err(e),
        }
    }

    fn record(&mut self, waiter: &Waiter) -> R<()> {
        let fps = self.job.options.fps;
        let period = Duration::from_nanos(1_000_000_000 / fps as u64);
        while !self.stopping() {
            self.cap.take_latest()?;
            let clock = self.shared.clock();
            if !clock.paused() {
                let t = clock.timeline(Instant::now());
                let due = (t.as_nanos() * fps as u128 / 1_000_000_000) as u64;
                if due >= self.next {
                    // Slots that passed while we were busy are lost, not queued.
                    self.dropped += due - self.next;
                    self.next = due;
                    self.write_slot()?;
                }
            }
            self.pump_audio()?;
            let clock = self.shared.clock();
            let wait = if clock.paused() {
                period
            } else {
                let next_at = Duration::from_nanos(slot_time(self.next, fps) as u64 * 100);
                next_at
                    .saturating_sub(clock.timeline(Instant::now()))
                    .min(period)
            };
            waiter.sleep(wait);
        }
        Ok(())
    }

    fn write_slot(&mut self) -> R<()> {
        let fps = self.job.options.fps;
        // The camera over the newest screen image (drawn again on repeats of a still screen).
        if let Some((cam, overlay)) = &mut self.camera {
            let f = cam.frame();
            overlay.draw(f.as_deref());
        }
        let written = match self.encoder.write_video(&self.cap, self.next, fps) {
            Ok(w) => w,
            // Some hardware encoders accept the media type but refuse the first frame
            // (unusual sizes). Start the file over on the CPU path once.
            Err(e) if self.frames == 0 && matches!(self.encoder.path, FramePath::Gpu { .. }) => {
                log::warn!("recording: first GPU frame refused ({e}); restarting on CPU readback");
                // The old writer holds the file open; release it before recreating the file.
                self.encoder.close();
                self.encoder = Encoder::open(&self.job, &self.cap, false)?;
                self.encoder.write_video(&self.cap, self.next, fps)?
            }
            Err(e) => return Err(e),
        };
        if written && self.frames == 0 && self.job.options.require_hardware {
            let gpu = matches!(self.encoder.path, FramePath::Gpu { .. });
            if !self.encoder.hardware || !gpu {
                return Err(RecordError::Unsupported(format!(
                    "Windows selected '{}', which does not provide D3D11 hardware video encoding on this GPU. Disable RequireHardwareEncoder to allow Windows software encoding.",
                    self.encoder.name
                )));
            }
        }
        if written {
            self.frames += 1;
        } else {
            self.dropped += 1;
        }
        self.next += 1;
        Ok(())
    }

    fn pump_audio(&mut self) -> R<()> {
        if self.audio.is_empty() {
            return Ok(());
        }
        let clock = self.shared.clock();
        let now = (clock.timeline(Instant::now()).as_nanos() * AUDIO_RATE as u128 / 1_000_000_000) as u64;
        let ch = AUDIO_CHANNELS as u64;
        for (a, queue) in &mut self.audio {
            let mut dead = false;
            loop {
                match a.rx.try_recv() {
                    Ok(c) => queue.extend(c),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        dead = true;
                        break;
                    }
                }
            }
            if dead {
                // The source's thread ended early (device removed or reset). Keep its part
                // level with the video, as silence, so players do not stall or drift.
                if !a.warned.swap(true, Ordering::Relaxed) {
                    log::warn!("recording: an audio source stopped; continuing with silence");
                }
                let have = self.audio_written + queue.len() as u64 / ch;
                let target = now.saturating_sub(AudioPlacer::MARGIN);
                if target > have {
                    queue.extend(std::iter::repeat_n(0i16, ((target - have) * ch) as usize));
                    self.audio_tail_padded += target - have;
                }
            }
        }
        self.mix_ready()
    }

    /// Writes what every source has delivered, mixed (summed, clamped).
    fn mix_ready(&mut self) -> R<()> {
        let n = self.audio.iter().map(|(_, q)| q.len()).min().unwrap_or(0);
        let n = n - n % AUDIO_CHANNELS as usize;
        if n == 0 {
            return Ok(());
        }
        let mut mixed = vec![0i32; n];
        for (_, q) in &mut self.audio {
            for (m, s) in mixed.iter_mut().zip(q.drain(..n)) {
                *m += s as i32;
            }
        }
        let out: Vec<i16> = mixed.into_iter().map(|v| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16).collect();
        self.encoder.write_audio(&out, self.audio_written)?;
        self.audio_written += (n / AUDIO_CHANNELS as usize) as u64;
        Ok(())
    }

    fn pad_audio_to(&mut self, end_frames: u64) -> R<()> {
        while self.audio_written < end_frames {
            let n = (end_frames - self.audio_written).min(AUDIO_RATE as u64 / 10);
            let zeros = vec![0i16; (n * AUDIO_CHANNELS as u64) as usize];
            self.encoder.write_audio(&zeros, self.audio_written)?;
            self.audio_written += n;
            self.audio_tail_padded += n;
        }
        Ok(())
    }

    fn finish(&mut self) -> R<Finished> {
        let fps = self.job.options.fps;
        if self.frames == 0 {
            // Stopped before the first slot was written (or every slot dropped): one frame
            // still makes a valid, playable file.
            self.write_slot()?;
        }
        let end_hns = slot_time(self.next, fps);
        let mut audio_sources = None;
        if !self.audio.is_empty() {
            let end = (end_hns as u128 * AUDIO_RATE as u128 / 10_000_000) as u64;
            for (a, q) in &mut self.audio {
                a.stop();
                for c in a.rx.try_iter() {
                    q.extend(c);
                }
                // Loopback sends nothing while nothing plays; pad each source to the end so
                // they mix to the full length and the tracks end together.
                let have = self.audio_written + q.len() as u64 / AUDIO_CHANNELS as u64;
                if end > have {
                    q.extend(std::iter::repeat_n(0i16, ((end - have) * AUDIO_CHANNELS as u64) as usize));
                }
            }
            self.mix_ready()?;
            self.pad_audio_to(end)?;
            let ms = |frames: u64| frames * 1000 / AUDIO_RATE as u64;
            let a = &self.audio[0].0;
            audio_sources = Some(AudioSources {
                device_ms: ms(a.stats.device.load(Ordering::Relaxed)),
                flagged_silent_ms: ms(a.stats.flagged_silent.load(Ordering::Relaxed)),
                padded_ms: ms(a.stats.padded.load(Ordering::Relaxed) + self.audio_tail_padded),
            });
            self.audio.clear();
        }
        self.encoder.finalize()?;
        let bytes = std::fs::metadata(&self.job.options.path)
            .map(|m| m.len())
            .unwrap_or(0);
        Ok(Finished {
            path: self.job.options.path.clone(),
            duration_ms: (end_hns / 10_000) as u64,
            frames: self.frames,
            dropped: self.dropped,
            width: self.cap.crop.w as u32,
            height: self.cap.crop.h as u32,
            bytes,
            encoder: self.encoder.name.clone(),
            hardware_encoder: self.encoder.hardware,
            gpu_frames: matches!(self.encoder.path, FramePath::Gpu { .. }),
            audio: self.encoder.audio.is_some(),
            audio_sources,
        })
    }

    fn discard_file(&self) {
        let _ = std::fs::remove_file(&self.job.options.path);
    }
}

/// Decides where loopback audio lands on the recording timeline. Loopback only delivers
/// packets while something plays, so gaps must be filled with silence or the audio track
/// would slide earlier than the video. Pure, so it is unit-tested.
#[derive(Debug, Default)]
struct AudioPlacer {
    /// Frames already handed on (sound plus padding).
    written: u64,
}

impl AudioPlacer {
    /// Gaps shorter than this are timing jitter, not silence.
    const JITTER: u64 = AUDIO_RATE as u64 / 100;
    /// With no packets for this long, assume nothing is playing.
    const IDLE: u64 = AUDIO_RATE as u64 / 10;
    /// Idle padding stops this far behind "now" so a late packet still fits after it.
    const MARGIN: u64 = AUDIO_RATE as u64 / 20;

    /// A batch of `len` frames that ended at timeline frame `now`. Returns silence to insert first.
    fn batch(&mut self, now: u64, len: u64) -> u64 {
        let start = now.saturating_sub(len);
        let gap = start.saturating_sub(self.written);
        let pad = if gap > Self::JITTER { gap } else { 0 };
        self.written += pad + len;
        pad
    }

    /// No packets arrived. Returns silence to insert now.
    fn idle(&mut self, now: u64) -> u64 {
        if now > self.written + Self::IDLE {
            let pad = now - Self::MARGIN - self.written;
            self.written += pad;
            pad
        } else {
            0
        }
    }
}

/// Frame counts by origin, written by the loopback thread.
#[derive(Default)]
struct AudioStats {
    device: AtomicU64,
    flagged_silent: AtomicU64,
    padded: AtomicU64,
}

/// One audio source: the output device's loopback or a microphone, by endpoint id (None:
/// the default one), at a volume.
#[derive(Clone, Debug)]
struct AudioSource {
    loopback: bool,
    device: Option<String>,
    gain: f32,
}

struct AudioCapture {
    rx: mpsc::Receiver<Vec<i16>>,
    stop: Arc<AtomicBool>,
    stats: Arc<AudioStats>,
    warned: AtomicBool,
    thread: Option<JoinHandle<()>>,
}

impl AudioCapture {
    fn start(shared: Arc<Shared>, src: AudioSource) -> R<AudioCapture> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<R<()>>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let stats = Arc::new(AudioStats::default());
        let stats2 = stats.clone();
        let thread = std::thread::Builder::new()
            .name("lx-record-audio".into())
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    let r = capture_audio(&shared, &src, &stop2, &stats2, &tx, &ready_tx);
                    unsafe { CoUninitialize() };
                    r
                }));
                match r {
                    Ok(Err(e)) => {
                        let _ = ready_tx.send(Err(e));
                    }
                    Err(p) => {
                        let _ = ready_tx.send(Err(RecordError::Audio(panic_text(&p))));
                    }
                    Ok(Ok(())) => {}
                }
            })
            .map_err(|e| RecordError::Audio(format!("spawn: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(AudioCapture {
                rx,
                stop,
                stats,
                warned: AtomicBool::new(false),
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(RecordError::Audio("audio thread ended during setup".into()))
            }
        }
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn capture_audio(
    shared: &Shared,
    src: &AudioSource,
    stop: &AtomicBool,
    stats: &AudioStats,
    tx: &mpsc::Sender<Vec<i16>>,
    ready: &mpsc::Sender<R<()>>,
) -> R<()> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(aud("MMDeviceEnumerator"))?;
    let device = match &src.device {
        Some(id) if !id.is_empty() => unsafe { enumerator.GetDevice(&HSTRING::from(id.as_str())) }
            .map_err(|e| RecordError::Unsupported(format!("the audio device is not available: {e}")))?,
        _ if src.loopback => unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|e| RecordError::Unsupported(format!("no default audio output device: {e}")))?,
        // AudioCaptureDevices.GetDefaultMicrophone: the communications microphone, else the default one.
        _ => unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications) }
            .or_else(|_| unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) })
            .map_err(|e| RecordError::Unsupported(format!("no microphone: {e}")))?,
    };
    let client: IAudioClient =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(aud("Activate IAudioClient"))?;
    let block = (AUDIO_CHANNELS * 2) as u16;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: AUDIO_CHANNELS as u16,
        nSamplesPerSec: AUDIO_RATE,
        nAvgBytesPerSec: AUDIO_RATE * block as u32,
        nBlockAlign: block,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // Windows converts the mix format (usually 32-bit float, any rate) to exactly what the AAC
    // encoder takes, so no resampler lives here.
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            (if src.loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 })
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            2_000_000,
            0,
            &format,
            None,
        )
    }
    .map_err(aud("IAudioClient::Initialize loopback"))?;
    let capture: IAudioCaptureClient =
        unsafe { client.GetService() }.map_err(aud("IAudioCaptureClient"))?;
    unsafe { client.Start() }.map_err(aud("IAudioClient::Start"))?;
    let _ = ready.send(Ok(()));

    let mut placer = AudioPlacer::default();
    let ch = AUDIO_CHANNELS as usize;
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
        let mut batch: Vec<i16> = Vec::new();
        let mut silent = 0u64;
        loop {
            let n = unsafe { capture.GetNextPacketSize() }.map_err(aud("GetNextPacketSize"))?;
            if n == 0 {
                break;
            }
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
                .map_err(aud("GetBuffer"))?;
            let len = frames as usize * ch;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                batch.resize(batch.len() + len, 0);
                silent += frames as u64;
            } else {
                let pcm = unsafe { std::slice::from_raw_parts(data as *const i16, len) };
                if (src.gain - 1.0).abs() < 0.001 {
                    batch.extend_from_slice(pcm);
                } else {
                    batch.extend(pcm.iter().map(|s| (*s as f32 * src.gain).clamp(i16::MIN as f32, i16::MAX as f32) as i16));
                }
            }
            unsafe { capture.ReleaseBuffer(frames) }.map_err(aud("ReleaseBuffer"))?;
        }
        let clock = shared.clock();
        // Before the first frame and while paused, sound is not part of the recording.
        if clock.started.is_none() || clock.paused() {
            continue;
        }
        let now =
            (clock.timeline(Instant::now()).as_nanos() * AUDIO_RATE as u128 / 1_000_000_000) as u64;
        let pad = if batch.is_empty() {
            placer.idle(now)
        } else {
            placer.batch(now, (batch.len() / ch) as u64)
        };
        stats
            .device
            .fetch_add((batch.len() / ch) as u64, Ordering::Relaxed);
        stats.flagged_silent.fetch_add(silent, Ordering::Relaxed);
        stats.padded.fetch_add(pad, Ordering::Relaxed);
        let mut out = vec![0i16; pad as usize * ch];
        out.extend_from_slice(&batch);
        if !out.is_empty() && tx.send(out).is_err() {
            break;
        }
    }
    unsafe {
        let _ = client.Stop();
    }
    Ok(())
}

/// AudioCaptureDevices.GetMicrophones / GetSystemAudioDevices: the active microphones
/// (`capture`) or output devices, as (endpoint id, name).
pub fn audio_devices(capture: bool) -> Vec<(String, String)> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE;
    use windows::Win32::System::Com::STGM_READ;
    let mut out = Vec::new();
    unsafe {
        let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let list = (|| -> windows::core::Result<()> {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices = enumerator.EnumAudioEndpoints(if capture { eCapture } else { eRender }, DEVICE_STATE_ACTIVE)?;
            for i in 0..devices.GetCount()? {
                let Ok(d) = devices.Item(i) else { continue };
                let Ok(id) = d.GetId() else { continue };
                let id_text = id.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(id.0 as *const _));
                let name = d
                    .OpenPropertyStore(STGM_READ)
                    .and_then(|p| p.GetValue(&PKEY_Device_FriendlyName))
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                out.push((id_text, if name.is_empty() { "Audio device".into() } else { name }));
            }
            Ok(())
        })();
        if let Err(e) = list {
            log::warn!("audio devices could not be listed: {e}");
        }
        if inited {
            CoUninitialize();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_size_rounds_down() {
        assert_eq!(
            even_size(Rect::new(-5, 3, 641, 361)),
            Rect::new(-5, 3, 640, 360)
        );
        assert_eq!(
            even_size(Rect::new(0, 0, 640, 360)),
            Rect::new(0, 0, 640, 360)
        );
        assert_eq!(even_size(Rect::new(0, 0, 1, 1)), Rect::new(0, 0, 0, 0));
    }

    #[test]
    fn bitrate_scales_with_pixels_and_fps() {
        assert_eq!(default_bitrate_kbps(640, 360, 30), 1_000);
        let hd30 = default_bitrate_kbps(1280, 720, 30);
        let hd60 = default_bitrate_kbps(1280, 720, 60);
        assert!(hd60 > hd30 && hd60 < hd30 * 2, "{hd30} {hd60}");
        assert!((2_000..=4_000).contains(&hd30), "{hd30}");
        assert_eq!(default_bitrate_kbps(7680, 4320, 120), 60_000);
    }

    #[test]
    fn slot_times_do_not_drift() {
        assert_eq!(slot_time(30, 30), 10_000_000);
        assert_eq!(slot_time(1, 30), 333_333);
        assert_eq!(slot_time(2, 30), 666_666);
        assert_eq!(slot_time(3600 * 60, 60), 3600 * 10_000_000);
    }

    fn layout() -> Vec<(String, Rect)> {
        vec![
            (r"\\.\DISPLAY1".into(), Rect::new(-2560, 0, 2560, 1440)),
            (r"\\.\DISPLAY3".into(), Rect::new(0, 0, 2560, 1440)),
        ]
    }

    #[test]
    fn resolve_targets() {
        let m = layout();
        let (i, crop) = resolve(&Target::Region(Rect::new(-2400, 200, 641, 361)), &m).unwrap();
        assert_eq!((i, crop), (0, Rect::new(160, 200, 640, 360)));
        let (i, crop) = resolve(&Target::Monitor(r"\\.\display1".into()), &m).unwrap();
        assert_eq!((i, crop), (0, Rect::new(0, 0, 2560, 1440)));
        assert!(matches!(
            resolve(&Target::Monitor(r"\\.\DISPLAY9".into()), &m),
            Err(RecordError::MonitorNotFound { available, .. }) if available.len() == 2
        ));
        assert!(matches!(
            resolve(&Target::Region(Rect::new(-100, 0, 200, 100)), &m),
            Err(RecordError::RegionSpansMonitors { monitors, .. }) if monitors.len() == 2
        ));
        assert!(matches!(
            resolve(&Target::Region(Rect::new(-100, 1400, 50, 100)), &m),
            Err(RecordError::RegionOffScreen(_))
        ));
        assert!(matches!(
            resolve(&Target::Region(Rect::new(9000, 0, 50, 50)), &m),
            Err(RecordError::RegionOffScreen(_))
        ));
        assert!(matches!(
            resolve(&Target::Region(Rect::new(-500, 0, 15, 300)), &m),
            Err(RecordError::RegionTooSmall(_))
        ));
    }

    #[test]
    fn crop_scales_when_coordinates_are_virtualised() {
        let frame = SizeInt32 {
            Width: 2560,
            Height: 1440,
        };
        let same = Rect::new(160, 200, 640, 360);
        assert_eq!(
            physical_crop(same, Rect::new(-2560, 0, 2560, 1440), frame),
            same
        );
        // 125% scaling: the process saw a 2048x1152 monitor.
        let full = physical_crop(
            Rect::new(0, 0, 2048, 1152),
            Rect::new(-2048, 0, 2048, 1152),
            frame,
        );
        assert_eq!(full, Rect::new(0, 0, 2560, 1440));
        let part = physical_crop(
            Rect::new(128, 160, 512, 288),
            Rect::new(-2048, 0, 2048, 1152),
            frame,
        );
        assert_eq!(part, Rect::new(160, 200, 640, 360));
    }

    #[test]
    fn clock_excludes_pauses() {
        let t0 = Instant::now();
        let s = |ms| t0 + Duration::from_millis(ms);
        let mut c = Clock::default();
        assert_eq!(c.timeline(s(50)), Duration::ZERO);
        c.begin(s(100));
        c.pause(s(1100));
        assert_eq!(c.timeline(s(1500)), Duration::from_millis(1000));
        c.resume(s(2100));
        assert_eq!(c.timeline(s(3100)), Duration::from_millis(2000));
        // A pause before the first frame starts counting from the first frame.
        let mut c = Clock::default();
        c.pause(s(0));
        c.begin(s(100));
        c.resume(s(300));
        assert_eq!(c.timeline(s(400)), Duration::from_millis(100));
    }

    #[test]
    fn audio_placer_pads_silence_and_absorbs_jitter() {
        let mut p = AudioPlacer::default();
        // Sound from the start: no padding, small jitter ignored.
        assert_eq!(p.batch(480, 480), 0);
        assert_eq!(p.batch(1000, 480), 0);
        // Nothing playing for 2 s: idle pads up to 50 ms behind now, then holds.
        assert_eq!(p.idle(96_000), 96_000 - 2_400 - 960);
        assert_eq!(p.written, 96_000 - 2_400);
        assert_eq!(p.idle(96_100), 0);
        // Sound resumes 1 s later: the gap before the batch is filled exactly.
        let pad = p.batch(144_000, 480);
        assert_eq!(p.written, 144_000);
        assert_eq!(pad, 144_000 - 480 - (96_000 - 2_400));
        // A batch that arrives slightly early (overlap) is appended, never dropped.
        assert_eq!(p.batch(144_100, 480), 0);
        assert_eq!(p.written, 144_480);
    }

    // ---- Real-desktop tests. They record the LEFT monitor only. ----

    const LEFT: &str = r"\\.\DISPLAY1";

    fn rec_dir() -> PathBuf {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.dev-home/rec");
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// Refuses to record unless DISPLAY1 is where the owner said it is.
    fn left_monitor_ok() -> bool {
        // The app does this at startup; without it DXGI reports 125%-scaled coordinates here.
        crate::win::init_process();
        let outputs = enumerate_outputs().unwrap_or_default();
        let ok = outputs
            .iter()
            .any(|e| e.id == LEFT && e.rect == Rect::new(-2560, 0, 2560, 1440));
        if !ok {
            let seen: Vec<String> = outputs
                .iter()
                .map(|o| format!("{} {:?}", o.id, o.rect))
                .collect();
            eprintln!("skipped: {LEFT} is not at x -2560..0, y 0..1440; outputs: {seen:?}");
        }
        ok
    }

    fn opts(name: &str, fps: u32) -> Options {
        Options {
            fps,
            bitrate_kbps: None,
            cursor: true,
            system_audio: false,
            system_audio_device: None,
            system_audio_gain: 1.0,
            microphone: None,
            microphone_gain: 1.0,
            camera: None,
            require_hardware: false,
            hdr_tone_mapping: false,
            path: rec_dir().join(name),
        }
    }

    /// Starts and waits until frames flow, printing how long each step took.
    fn started(target: Target, o: Options) -> Recorder {
        let t = Instant::now();
        let r = Recorder::start(target, o).unwrap();
        let returned = t.elapsed();
        assert!(
            r.wait_started(Duration::from_secs(5)).unwrap(),
            "no frame within 5 s"
        );
        println!(
            "start returned in {returned:?}, first frame after {:?}",
            t.elapsed()
        );
        r
    }

    fn region() -> Target {
        Target::Region(Rect::new(-2400, 200, 640, 360))
    }

    /// `"key": value` occurrences in ffprobe's JSON, values unquoted.
    fn json_values(json: &str, key: &str) -> Vec<String> {
        let pat = format!("\"{key}\": ");
        json.match_indices(&pat)
            .map(|(i, _)| {
                let rest = &json[i + pat.len()..];
                let end = rest.find([',', '\n', '}']).unwrap_or(rest.len());
                rest[..end].trim().trim_matches('"').to_string()
            })
            .collect()
    }

    struct Probe {
        codecs: Vec<String>,
        width: u32,
        height: u32,
        duration: f64,
        frames: u64,
    }

    fn probe(path: &std::path::Path) -> Option<Probe> {
        let out = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-count_frames",
                "-show_streams",
                "-show_format",
                "-of",
                "json",
            ])
            .arg(path)
            .output();
        let Ok(out) = out else {
            eprintln!("note: ffprobe not on PATH, container checks skipped");
            return None;
        };
        assert!(
            out.status.success(),
            "ffprobe failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json = String::from_utf8_lossy(&out.stdout).to_string();
        let first = |k: &str| json_values(&json, k).into_iter().next().unwrap_or_default();
        let p = Probe {
            codecs: json_values(&json, "codec_name"),
            width: first("width").parse().unwrap_or(0),
            height: first("height").parse().unwrap_or(0),
            // The last "duration" is the format's.
            duration: json_values(&json, "duration")
                .last()
                .and_then(|d| d.parse().ok())
                .unwrap_or(0.0),
            frames: first("nb_read_frames").parse().unwrap_or(0),
        };
        println!(
            "ffprobe {}: codecs {:?}, {}x{}, {:.3} s, {} frames",
            path.display(),
            p.codecs,
            p.width,
            p.height,
            p.duration,
            p.frames
        );
        Some(p)
    }

    fn report(f: &Finished) {
        println!(
            "finished {}: {}x{} {} ms, {} frames, {} dropped, {} bytes, encoder '{}' hardware={} gpu_frames={} audio={}",
            f.path.display(),
            f.width,
            f.height,
            f.duration_ms,
            f.frames,
            f.dropped,
            f.bytes,
            f.encoder,
            f.hardware_encoder,
            f.gpu_frames,
            f.audio
        );
        if let Some(s) = &f.audio_sources {
            println!("audio sources: {s:?}");
        }
    }

    #[test]
    #[ignore = "records the real left monitor for 2 s"]
    fn record_region_2s_30fps() {
        if !left_monitor_ok() {
            return;
        }
        let r = started(region(), opts("region-30.mp4", 30));
        std::thread::sleep(Duration::from_secs(2));
        let f = r.stop().unwrap();
        report(&f);
        assert_eq!((f.width, f.height), (640, 360));
        if let Some(p) = probe(&f.path) {
            assert_eq!(p.codecs, vec!["h264".to_string()]);
            assert_eq!((p.width, p.height), (640, 360));
            assert!((1.7..=2.5).contains(&p.duration), "{}", p.duration);
            let expect = p.duration * 30.0;
            assert!(
                (p.frames as f64 - expect).abs() <= 3.0,
                "{} frames for {} s",
                p.frames,
                p.duration
            );
        }
    }

    #[test]
    #[ignore = "records the whole real left monitor for 2 s"]
    fn record_monitor_2s_60fps() {
        if !left_monitor_ok() {
            return;
        }
        let r = started(Target::Monitor(LEFT.into()), opts("monitor-60.mp4", 60));
        std::thread::sleep(Duration::from_secs(2));
        let f = r.stop().unwrap();
        report(&f);
        assert_eq!((f.width, f.height), (2560, 1440));
        if let Some(p) = probe(&f.path) {
            assert_eq!(p.codecs, vec!["h264".to_string()]);
            assert_eq!((p.width, p.height), (2560, 1440));
            assert!((1.7..=2.5).contains(&p.duration), "{}", p.duration);
            assert!(
                (p.frames as f64 - p.duration * 60.0).abs() <= 6.0,
                "{} frames",
                p.frames
            );
        }
    }

    #[test]
    #[ignore = "records the real left monitor for 3 s"]
    fn record_pause_leaves_no_gap() {
        if !left_monitor_ok() {
            return;
        }
        let r = started(region(), opts("pause.mp4", 30));
        std::thread::sleep(Duration::from_millis(1000));
        r.pause();
        assert!(r.is_paused());
        std::thread::sleep(Duration::from_millis(1000));
        r.resume();
        std::thread::sleep(Duration::from_millis(1000));
        let e = r.elapsed();
        let f = r.stop().unwrap();
        report(&f);
        assert!((1800..=2300).contains(&e.as_millis()), "elapsed {e:?}");
        if let Some(p) = probe(&f.path) {
            assert!((1.7..=2.4).contains(&p.duration), "{}", p.duration);
            assert!(
                (p.frames as f64 - p.duration * 30.0).abs() <= 3.0,
                "{} frames",
                p.frames
            );
        }
    }

    #[test]
    #[ignore = "records the real left monitor for 0.3 s"]
    fn record_short_stop_is_valid() {
        if !left_monitor_ok() {
            return;
        }
        let r = started(region(), opts("short.mp4", 30));
        std::thread::sleep(Duration::from_millis(300));
        let f = r.stop().unwrap();
        report(&f);
        assert!(f.frames >= 1);
        if let Some(p) = probe(&f.path) {
            assert_eq!(p.codecs, vec!["h264".to_string()]);
            assert!(
                p.frames >= 1 && p.duration > 0.0 && p.duration < 0.6,
                "{} s",
                p.duration
            );
        }
    }

    #[test]
    #[ignore = "records the real left monitor for a moment"]
    fn record_stop_before_first_frame_is_valid() {
        if !left_monitor_ok() {
            return;
        }
        // stop() arrives while the worker is still setting up.
        let r = Recorder::start(region(), opts("instant.mp4", 30)).unwrap();
        let f = r.stop().unwrap();
        report(&f);
        assert_eq!(f.frames, 1);
        if let Some(p) = probe(&f.path) {
            assert_eq!(p.codecs, vec!["h264".to_string()]);
            assert_eq!(p.frames, 1);
        }
    }

    #[test]
    #[ignore = "enumerates the real monitors (records nothing)"]
    fn record_bad_targets_give_specific_errors() {
        if !left_monitor_ok() {
            return;
        }
        let e = Recorder::start(
            Target::Monitor(r"\\.\DISPLAY42".into()),
            opts("never.mp4", 30),
        )
        .err()
        .unwrap();
        println!("{e}");
        assert!(matches!(e, RecordError::MonitorNotFound { .. }));
        // Straddles the left/middle boundary at x = 0.
        let e = Recorder::start(
            Target::Region(Rect::new(-100, 100, 200, 100)),
            opts("never.mp4", 30),
        )
        .err()
        .unwrap();
        println!("{e}");
        assert!(matches!(e, RecordError::RegionSpansMonitors { .. }));
        assert!(!rec_dir().join("never.mp4").exists());
    }

    #[test]
    #[ignore = "records the real left monitor for 2 s through the CPU readback path"]
    fn record_cpu_path() {
        if !left_monitor_ok() {
            return;
        }
        std::env::set_var("LAWYERX_RECORD_CPU", "1");
        let r = Recorder::start(region(), opts("region-cpu.mp4", 30));
        std::env::remove_var("LAWYERX_RECORD_CPU");
        let r = r.unwrap();
        assert!(r.wait_started(Duration::from_secs(5)).unwrap());
        std::thread::sleep(Duration::from_secs(2));
        let f = r.stop().unwrap();
        report(&f);
        assert!(!f.gpu_frames);
        if let Some(p) = probe(&f.path) {
            assert_eq!(p.codecs, vec!["h264".to_string()]);
            assert_eq!((p.width, p.height), (640, 360));
            assert!((1.7..=2.5).contains(&p.duration));
            // Decodable frames, not just a container that claims them.
            assert!(
                (p.frames as f64 - p.duration * 30.0).abs() <= 3.0,
                "{} frames",
                p.frames
            );
        }
    }

    #[test]
    #[ignore = "records the real left monitor and system audio for 2 s"]
    fn record_with_audio() {
        if !left_monitor_ok() {
            return;
        }
        let mut o = opts("audio.mp4", 30);
        o.system_audio = true;
        let r = Recorder::start(region(), o).unwrap();
        match r.wait_started(Duration::from_secs(5)) {
            Err(RecordError::Unsupported(s)) => {
                eprintln!("skipped: {s}");
                return;
            }
            s => assert!(s.unwrap()),
        }
        std::thread::sleep(Duration::from_secs(2));
        let f = r.stop().unwrap();
        report(&f);
        assert!(f.audio);
        if let Some(p) = probe(&f.path) {
            assert_eq!(p.codecs, vec!["h264".to_string(), "aac".to_string()]);
            assert!((1.7..=2.5).contains(&p.duration));
        }
        // Per-stream durations must agree within two video frames.
        let out = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,duration",
                "-of",
                "csv=p=0",
            ])
            .arg(&f.path)
            .output();
        if let Ok(out) = out {
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            println!("stream durations: {}", text.trim().replace('\n', " | "));
            let d: Vec<f64> = text
                .lines()
                .filter_map(|l| l.split(',').nth(1)?.trim().parse().ok())
                .collect();
            assert_eq!(d.len(), 2);
            assert!((d[0] - d[1]).abs() < 0.07, "{d:?}");
        }
    }

    fn cpu_time() -> Duration {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let (mut a, mut b, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap() };
        let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        Duration::from_nanos((v(k) + v(u)) * 100)
    }

    #[test]
    #[ignore = "records 1280x720 of the real left monitor at 60 fps for 3 s and measures CPU"]
    fn record_cpu_use_720p60() {
        if !left_monitor_ok() {
            return;
        }
        let r = started(
            Target::Region(Rect::new(-2400, 200, 1280, 720)),
            opts("720p60.mp4", 60),
        );
        // Measure steady state, after setup.
        std::thread::sleep(Duration::from_millis(300));
        let (c0, t0) = (cpu_time(), Instant::now());
        std::thread::sleep(Duration::from_secs(3));
        let (c1, t1) = (cpu_time(), Instant::now());
        let f = r.stop().unwrap();
        report(&f);
        let share = (c1 - c0).as_secs_f64() / (t1 - t0).as_secs_f64();
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        println!(
            "CPU while recording 1280x720@60: {:.1}% of one core, {:.2}% of all {cores} logical cores",
            share * 100.0,
            share * 100.0 / cores as f64
        );
    }

    /// Duplicates DISPLAY1 (only) and counts yellow pixels on its outer edge.
    fn yellow_edge_pixels() -> Option<usize> {
        // Keep the filter set through capture_all: it may re-enumerate outputs, and without
        // the filter that would duplicate the monitor that is in use.
        std::env::set_var("LAWYERX_MONITORS", "DISPLAY1");
        let frames = crate::win::Gfx::new().ok().map(|mut g| {
            let frames = crate::win::capture_all(&mut g);
            (g, frames)
        });
        std::env::remove_var("LAWYERX_MONITORS");
        let (g, frames) = frames?;
        let f = frames.iter().find(|f| f.monitor.id == LEFT)?;
        let (w, h) = (f.width() as i32, f.height() as i32);
        let strips = [
            Rect::new(0, 0, w, 3),
            Rect::new(0, h - 3, w, 3),
            Rect::new(0, 0, 3, h),
            Rect::new(w - 3, 0, 3, h),
        ];
        let mut n = 0;
        for s in strips {
            let b = f.read(&g, s).ok()?;
            n += b
                .bgra()
                .as_chunks::<4>().0.iter()
                .filter(|p| p[2] > 200 && p[1] > 150 && p[0] < 90)
                .count();
        }
        Some(n)
    }

    #[test]
    #[ignore = "records the real left monitor for 1 s and duplicates it to look for the capture border"]
    fn record_border_probe() {
        if !left_monitor_ok() {
            return;
        }
        let before = yellow_edge_pixels();
        let r = started(region(), opts("border.mp4", 30));
        std::thread::sleep(Duration::from_millis(600));
        let during = yellow_edge_pixels();
        std::thread::sleep(Duration::from_millis(400));
        let f = r.stop().unwrap();
        report(&f);
        println!("yellow edge pixels on {LEFT}: before {before:?}, during recording {during:?}");
        // With the border on, this probe counted 10884 yellow edge pixels on the reference machine.
        if let (Some(b), Some(d)) = (before, during) {
            assert!(d <= b, "capture border visible");
        }
    }
}
