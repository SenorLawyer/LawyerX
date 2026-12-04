//! Background services: everything slow that follows a capture.
//!
//! Two worker threads keep the UI thread free:
//!
//! * `lx-store` owns the history database and does file work: encode, save, thumbnail,
//!   search. It handles jobs strictly in order, so a capture is saved before anything
//!   later can refer to it.
//! * `lx-ocr` reads text out of captures. OCR takes a few hundred milliseconds, so it
//!   has its own queue and never delays a save or a search.
//!
//! Nothing here uses the network. The database and the text index stay on this machine.

use crate::app::UserEvent;
use crate::pipeline::{self, Capture};
use lx_core::history::{Entry, History, MediaKind, NewEntry, Query};
use lx_core::upload::{self, Destination};
use lx_core::{encode, Bitmap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Instant;
use winit::event_loop::EventLoopProxy;

/// How a capture is named and encoded when it is saved or uploaded.
#[derive(Clone, Debug)]
pub struct SaveFormat {
    pub pattern: String,
    pub format: crate::settings::ImageFormat,
    pub jpeg_quality: u8,
    pub auto_jpeg_kb: u32,
    /// Also save a thumbnail next to the image (ShareX's "Save thumbnail image to file").
    pub thumbnail: Option<ThumbSpec>,
    /// The sub folder of the screenshots folder (ShareX's pattern, "%y-%mo"; empty for none).
    pub sub_folder: String,
    /// What to do when the file exists (ImageSettings.FileExistAction).
    pub file_exist: String,
    /// The name pattern's limits and time zone.
    pub name: pipeline::NameOpts,
    /// ImageSettings beyond PNG and JPEG: the format chosen and every format's options
    /// (`format` then only says whether JPEG or automatic JPEG applies).
    pub image: Option<Box<ImageSave>>,
}

/// TaskHelpers.PrepareImage's settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageSave {
    pub opts: lx_core::imagetools::convert::Options,
    /// ImageAutoUseJPEG: switch to JPEG above this many bytes (ImageAutoUseJPEGSize x 1000).
    pub auto_jpeg: Option<u64>,
    /// ImageAutoJPEGQuality: then the quality that keeps it near the size.
    pub auto_quality: bool,
}

impl ImageSave {
    /// The encoded image, its extension and MIME type.
    pub fn encode(&self, b: &Bitmap) -> Option<(Vec<u8>, &'static str, &'static str)> {
        use lx_core::imagetools::convert::{Depth, Format, PngFilter, Subsampling as S};
        let o = &self.opts;
        let sub = match o.subsampling {
            S::S420 => encode::Subsampling::S420,
            S::S422 => encode::Subsampling::S422,
            S::S444 => encode::Subsampling::S444,
        };
        let jpeg = |q: u8| encode::jpeg_with(b, q, Some(sub)).ok().map(|v| (v, "jpg", "image/jpeg"));
        let first = match o.format {
            Format::Jpeg => return jpeg(o.quality),
            // PNG on every core, with ShareX's level, filter and bit depth.
            Format::Png => {
                let filter = match o.png_filter {
                    PngFilter::Automatic => None,
                    PngFilter::None => Some(0),
                    PngFilter::Sub => Some(1),
                    PngFilter::Up => Some(2),
                    PngFilter::Average => Some(3),
                    PngFilter::Paeth => Some(4),
                };
                let alpha = match o.png_depth {
                    Depth::Bit32 => Some(true),
                    Depth::Bit24 => Some(false),
                    Depth::Automatic => None,
                };
                encode::png_with(b, &encode::PngSettings { level: o.png_level, filter, alpha }).ok().map(|v| (v, "png", "image/png"))
            }
            f => lx_core::imagetools::convert::encode(b, o).ok().map(|v| (v, f.extension(), match f {
                Format::Webp => "image/webp",
                Format::Gif => "image/gif",
                _ => "image/bmp",
            })),
        };
        match (first, self.auto_jpeg) {
            (Some(f), Some(limit)) if f.0.len() as u64 > limit => {
                let j = if self.auto_quality { encode::jpeg_auto_quality(b, limit, Some(sub)).ok().map(|v| (v, "jpg", "image/jpeg")) } else { jpeg(o.quality) };
                j.or(Some(f))
            }
            (f, _) => f,
        }
    }
}

/// ShareX's thumbnail settings (TaskSettingsImage.Thumbnail*).
#[derive(Clone, Debug, PartialEq)]
pub struct ThumbSpec {
    pub width: u32,
    pub height: u32,
    /// Added to the image's name: "-thumbnail" makes "Shot-thumbnail.jpg".
    pub name: String,
    /// Only when the image is bigger than the thumbnail.
    pub check_size: bool,
}

/// Writes the thumbnail ShareX makes (TaskHelpers.CreateThumbnail): resized (a 0 side keeps
/// the aspect ratio), on white, as JPEG quality 90, named after the image. Returns its path.
pub fn write_thumbnail(image: &Bitmap, saved: &std::path::Path, t: &ThumbSpec) -> Option<PathBuf> {
    if t.width == 0 && t.height == 0 {
        return None;
    }
    if t.check_size && !(image.width() > t.width && image.height() > t.height) {
        return None;
    }
    let mut thumb = image.resized(t.width, t.height);
    // FillBackground(White): the alpha over white.
    for p in thumb.bgra_mut().chunks_exact_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        }
        p[3] = 255;
    }
    let stem = saved.file_stem()?.to_string_lossy();
    let dir = saved.parent()?;
    let mut path = dir.join(format!("{stem}{}.jpg", t.name));
    // An existing file gets a number, as the image itself does.
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{stem}{} ({n}).jpg", t.name));
        n += 1;
    }
    let bytes = encode::jpeg_bytes(&thumb, 90).ok()?;
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

impl SaveFormat {
    /// The encoded image, its extension and its MIME type.
    pub fn encode(&self, b: &Bitmap) -> Option<(Vec<u8>, &'static str, &'static str)> {
        use crate::settings::ImageFormat;
        if let Some(image) = &self.image {
            return image.encode(b);
        }
        let png = || encode::png_bytes(b, encode::PngEffort::Fast).ok().map(|v| (v, "png", "image/png"));
        let jpeg = || encode::jpeg_bytes(b, self.jpeg_quality).ok().map(|v| (v, "jpg", "image/jpeg"));
        match self.format {
            ImageFormat::Png => png(),
            ImageFormat::Jpeg => jpeg().or_else(png),
            ImageFormat::Auto => match png() {
                Some(p) if p.0.len() as u64 > self.auto_jpeg_kb as u64 * 1024 => jpeg().or(Some(p)),
                other => other,
            },
        }
    }
}

// A handful of jobs a second at most: the size of the largest one costs nothing measurable.
#[allow(clippy::large_enum_variant)]
pub enum Job {
    /// Record a new capture: optionally save it, add it to history, index its text.
    /// `actions` run on the saved file (Perform actions) before it is uploaded.
    /// `save_as` asks where to save it as well (Save image to file as...), owned by that window.
    Add { seq: u64, capture: Capture, save_dir: Option<PathBuf>, clipboard_generation: Option<u64>, remember: bool, index_text: bool, upload: Option<Destination>, format: SaveFormat, actions: Vec<crate::pipeline::ExternalProgram>, save_as: Option<(isize, PathBuf)> },
    SetUrl { id: i64, url: String },
    /// A history entry's tags (ShareX's Favorite and Tag).
    /// New tags for each item; one reply for all of them.
    SetTags { items: Vec<(i64, Vec<String>)> },
    /// The file a history entry ended up as (after Save as or actions).
    SetPath { id: i64, path: Option<PathBuf>, bytes: u64 },
    /// Record a finished screen recording (already on disk).
    /// A file that already exists (a recording, or an image chosen with Upload file): kept in
    /// history and, if asked, uploaded as its own bytes.
    /// `upload_name`: the name it goes up as (FileUploadUseNamePattern), else its own.
    AddFile { seq: u64, path: PathBuf, kind: MediaKind, width: u32, height: u32, bytes: u64, thumb: Arc<Bitmap>, app: String, title: String, remember: bool, upload: Option<Destination>, upload_name: Option<String> },
    Search { query: Query, serial: u64 },
    Thumbnail { id: i64 },
    /// Load the full image of a history entry (to edit or copy it).
    Load { id: i64, purpose: LoadPurpose },
    /// Removes these items; one reply for all of them.
    Delete { ids: Vec<i64> },
    /// Empty the history (the History window's port will offer it).
    #[allow(dead_code)]
    Clear,
    SetText { id: i64, text: String },
    /// Read the text of an image for a window (`tag` says which one asked).
    Recognize { tag: u64, bitmap: Arc<Bitmap> },
    /// Image combiner: these captures joined into one, answered as a Loaded(Edit).
    Combine { ids: Vec<i64>, vertical: bool },
    /// List a ShareX history's captures in this one (the files stay where they are).
    ImportShareXHistory { db: PathBuf },
    /// Application settings > Export: a backup with these settings and, if asked, the history.
    Backup { path: PathBuf, settings: Option<Vec<u8>>, history: bool },
    /// Application settings > Import: read a backup and put its history in place; the
    /// settings go back to the app (`Reply::Restored`). ShareX's files go to `scratch`.
    Restore { path: PathBuf, scratch: PathBuf },
    /// Upload bytes that are not a capture (text from the clipboard).
    UploadBytes { seq: u64, name: String, mime: &'static str, bytes: Vec<u8>, dest: Destination },
}

enum OcrJob {
    Index(i64, Arc<Bitmap>),
    Read(u64, Arc<Bitmap>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadPurpose {
    Edit,
    Copy,
    Pin,
    /// The History window's preview of this item.
    Preview(i64),
}

#[derive(Debug)]
pub enum Reply {
    Added { seq: u64, id: Option<i64>, path: Option<PathBuf>, error: Option<String>, ms: f64 },
    /// The capture's actions have run; `path` is the file they left (None: one failed).
    ActionsDone { seq: u64, path: Option<PathBuf> },
    Results { serial: u64, entries: Vec<Entry>, total: u64 },
    Thumbnail { id: i64, bitmap: Option<Bitmap> },
    Loaded { purpose: LoadPurpose, capture: Option<Capture>, error: Option<String> },
    /// The index changed (text recognised, entry deleted); open views should refresh.
    Changed,
    Recognized { tag: u64, result: Result<lx_core::ocr::OcrResult, String> },
    /// An upload finished: the link, or a message safe to show.
    Uploaded { seq: u64, destination: String, result: Result<String, String> },
    /// The whole answer of an upload, sent just before `Uploaded` (Response, After upload).
    UploadInfo(Box<crate::uploadwins::Record>),
    /// The large file warning or Before upload stopped the upload: not a failure.
    UploadCancelled { seq: u64 },
    /// A background step of an upload window wants something done (crate::uploadwins).
    Upload(crate::uploadwins::UpRequest),
    /// A ShareX history import finished: captures added, captures found, or why it failed.
    Imported { added: usize, found: usize, error: Option<String> },
    /// A backup was written (or why not).
    BackedUp { path: PathBuf, error: Option<String> },
    /// A backup was read and its history put in place; its settings are for the app.
    Restored { path: PathBuf, result: Result<crate::backup::Contents, String> },
}

#[derive(Clone)]
pub struct Services {
    tx: Sender<Job>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Thumbnails are stored at twice the largest size they are shown, for sharp
/// rendering on high-density displays.
const THUMB_W: u32 = 520;
const THUMB_H: u32 = 360;

fn reads_or_index(job: OcrJob, reads: &mut std::collections::VecDeque<OcrJob>, indexing: &mut std::collections::VecDeque<OcrJob>) {
    match job {
        OcrJob::Read(..) => reads.push_back(job),
        OcrJob::Index(..) => indexing.push_back(job),
    }
}

impl Services {
    pub fn start(home: &Path, proxy: EventLoopProxy<UserEvent>) -> Self {
        let (tx, rx) = channel::<Job>();
        let (ocr_tx, ocr_rx) = channel::<OcrJob>();
        let db_path = home.join("history.db");
        let _ = std::fs::create_dir_all(home);

        let store_tx = tx.clone();
        let ocr_proxy = proxy.clone();
        std::thread::Builder::new()
            .name("lx-ocr".into())
            .spawn(move || {
                // Requested reads (Tools > OCR, the editor) go before indexing, and indexing
                // runs in Windows' background mode so it never slows the app in front.
                let mut reads = std::collections::VecDeque::new();
                let mut indexing = std::collections::VecDeque::new();
                let mut background = false;
                loop {
                    if reads.is_empty() && indexing.is_empty() {
                        match ocr_rx.recv() {
                            Ok(j) => reads_or_index(j, &mut reads, &mut indexing),
                            Err(_) => break,
                        }
                    }
                    while let Ok(j) = ocr_rx.try_recv() {
                        reads_or_index(j, &mut reads, &mut indexing);
                    }
                    let Some(job) = reads.pop_front().or_else(|| indexing.pop_front()) else { continue };
                    let want_background = matches!(job, OcrJob::Index(..));
                    if want_background != background {
                        lx_platform::os::wins::set_background_mode(want_background);
                        background = want_background;
                    }
                    let t = Instant::now();
                    match job {
                        OcrJob::Index(id, bitmap) => match lx_platform::os::ocr::recognize_in_background(&bitmap, None) {
                            Ok(result) => {
                                let text = result.text();
                                log::info!("indexed text of capture {id}: {} characters in {:.0} ms", text.len(), t.elapsed().as_secs_f64() * 1000.0);
                                if !text.is_empty() {
                                    let _ = store_tx.send(Job::SetText { id, text });
                                }
                            }
                            Err(e) => log::warn!("text recognition failed for capture {id}: {e}"),
                        },
                        OcrJob::Read(tag, bitmap) => {
                            let result = lx_platform::os::ocr::recognize(&bitmap, None).map_err(|e| e.to_string());
                            log::info!("read text for a window in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
                            let _ = ocr_proxy.send_event(UserEvent::Service(Reply::Recognized { tag, result }));
                        }
                    }
                }
            })
            .ok();

        let upload_tx = tx.clone();
        std::thread::Builder::new()
            .name("lx-store".into())
            .spawn(move || {
                let mut history = match History::open(&db_path) {
                    Ok(h) => Some(h),
                    Err(e) => {
                        // History is a convenience; capture must keep working without it.
                        log::error!("history database unavailable ({e}); captures will still be copied and saved");
                        None
                    }
                };
                let reply = |r: Reply| {
                    let _ = proxy.send_event(UserEvent::Service(r));
                };
                for job in rx {
                    match job {
                        Job::Add { seq, capture, save_dir, clipboard_generation, remember, index_text, upload, format, actions, save_as } => {
                            let t = Instant::now();
                            let mut path = None;
                            let mut error = None;
                            let mut bytes = 0u64;
                            // Encode once; the file, the clipboard and the upload share the bytes.
                            let screenshots = save_dir.clone().or_else(|| save_as.as_ref().map(|(_, d)| d.clone()));
                            let save_as = save_as.map(|(owner, _)| owner);
                            let encoded = if save_dir.is_some() || upload.is_some() || save_as.is_some() { format.encode(&capture.bitmap).map(|(v, ext, mime)| (Arc::new(v), ext, mime)) } else { None };
                            let now = crate::clock::Local::now();
                            let name = encoded.as_ref().map(|(_, ext, _)| pipeline::name_with(&format.pattern, now, &capture.app, &capture.title, ext, &format.name));
                            if let (Some(dir), Some((data, ext, _)), Some(name)) = (save_dir, encoded.as_ref(), name.as_ref()) {
                                // The clipboard's "PNG" format can take the bytes only if they are PNG.
                                let generation = clipboard_generation.filter(|_| *ext == "png");
                                let dir = pipeline::folder_from_pattern(&format.sub_folder, now, &capture.app, &capture.title).map(|sub| dir.join(sub)).unwrap_or(dir);
                                match save(data, &dir, generation, name, &format.file_exist) {
                                    Ok(None) => log::info!("{name} exists and was not saved again"),
                                    Ok(Some((p, n))) => {
                                        if let Some(t) = &format.thumbnail {
                                            if write_thumbnail(&capture.bitmap, &p, t).is_none() {
                                                log::debug!("no thumbnail made for {}", p.display());
                                            }
                                        }
                                        path = Some(p);
                                        bytes = n;
                                    }
                                    Err(e) => error = Some(e),
                                }
                            }
                            let mut id = None;
                            if let (true, Some(h)) = (remember, history.as_ref()) {
                                let entry = NewEntry {
                                    created_ms: now_ms(),
                                    kind: MediaKind::Image,
                                    path: path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                                    width: capture.bitmap.width(),
                                    height: capture.bitmap.height(),
                                    bytes,
                                    app: capture.app.clone(),
                                    title: capture.title.clone(),
                                };
                                match h.insert(&entry) {
                                    Ok(new_id) => {
                                        id = Some(new_id);
                                        let thumb = capture.bitmap.thumbnail(THUMB_W, THUMB_H);
                                        if let Ok(png) = encode::png_bytes(&thumb, encode::PngEffort::Fast) {
                                            let _ = h.set_thumbnail(new_id, &png);
                                        }
                                        if index_text {
                                            let _ = ocr_tx.send(OcrJob::Index(new_id, capture.bitmap.clone()));
                                        }
                                    }
                                    Err(e) => log::error!("could not add capture to history: {e}"),
                                }
                            }
                            if save_as.is_some() || (!actions.is_empty() && path.is_some()) {
                                // ShareX does these on the task's own thread: the save dialog, then
                                // each action, waiting for each program; the upload then sends the
                                // file they left.
                                let (proxy, store) = (proxy.clone(), upload_tx.clone());
                                let bitmap = capture.bitmap.clone();
                                let encoded = encoded.clone();
                                let saved = path.clone();
                                let default_name = name.clone().unwrap_or_else(|| pipeline::file_name(now));
                                let screenshots = screenshots.map(|d| pipeline::folder_from_pattern(&format.sub_folder, now, &capture.app, &capture.title).map(|sub| d.join(sub)).unwrap_or(d));
                                let jpeg_quality = format.jpeg_quality;
                                let _ = std::thread::Builder::new().name("lx-after-save".into()).spawn(move || {
                                    let mut file = saved.clone();
                                    if let (Some(owner), Some((data, ext, _))) = (save_as, encoded.as_ref()) {
                                        if let Some(p) = save_with_dialog(owner, &bitmap, data, ext, &default_name, screenshots.as_deref(), jpeg_quality) {
                                            file = Some(p);
                                        }
                                    }
                                    // An action that leaves no file stops the task: nothing is uploaded
                                    // (WorkerTask.DoFileJobs returns false).
                                    let (done, failed) = match file {
                                        Some(f) if !actions.is_empty() => match run_actions(&actions, f) {
                                            Some(p) => (Some(p), false),
                                            None => (None, true),
                                        },
                                        other => (other, false),
                                    };
                                    // History points at the file the task ended with.
                                    if let (Some(id), true) = (id, done != saved) {
                                        let bytes = done.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
                                        let _ = store.send(Job::SetPath { id, path: done.clone(), bytes });
                                    }
                                    let skip = |why: String| {
                                        log::warn!("{why}");
                                        let _ = proxy.send_event(UserEvent::Service(Reply::Uploaded { seq, destination: String::new(), result: Err(why) }));
                                    };
                                    match (upload, done.as_ref()) {
                                        (Some(_), _) if failed => skip("An action left no file, so nothing was uploaded".into()),
                                        (Some(dest), Some(p)) => match std::fs::read(p) {
                                            Ok(bytes) => {
                                                // The capture's own name, with the extension of the file sent.
                                                let ext = p.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
                                                let name = Path::new(&default_name).with_extension(ext).to_string_lossy().into_owned();
                                                spawn_upload(seq, dest, name, Arc::new(bytes), mime_of(p), id, store, proxy.clone());
                                            }
                                            Err(e) => skip(format!("could not read {} to upload it: {e}", p.display())),
                                        },
                                        (Some(dest), None) => match encoded {
                                            Some((data, _, mime)) => spawn_upload(seq, dest, default_name, data, mime, id, store, proxy.clone()),
                                            None => skip("nothing to upload".into()),
                                        },
                                        _ => {}
                                    }
                                    let _ = proxy.send_event(UserEvent::Service(Reply::ActionsDone { seq, path: done }));
                                });
                            } else if let (Some(dest), Some((data, _, mime))) = (upload, encoded) {
                                let name = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).or(name).unwrap_or_else(|| pipeline::file_name(now));
                                spawn_upload(seq, dest, name, data, mime, id, upload_tx.clone(), proxy.clone());
                            }
                            reply(Reply::Added { seq, id, path, error, ms: t.elapsed().as_secs_f64() * 1000.0 });
                            if id.is_some() {
                                reply(Reply::Changed);
                            }
                        }
                        Job::Combine { ids, vertical } => {
                            let images: Result<Vec<Bitmap>, String> = ids
                                .iter()
                                .map(|id| {
                                    let e = history.as_ref().and_then(|h| h.get(*id).ok().flatten()).ok_or("A capture is no longer in history")?;
                                    load_file(Path::new(e.path.as_deref().ok_or("A capture was not saved to a file")?))
                                })
                                .collect();
                            match images {
                                Ok(images) => {
                                    let combined = lx_core::bitmap::combine(&images, vertical, 0, [0, 0, 0, 0]);
                                    let rect = lx_core::Rect::new(0, 0, combined.width() as i32, combined.height() as i32);
                                    let capture = Capture { bitmap: Arc::new(combined), rect, app: String::new(), title: format!("{} images combined", images.len()) };
                                    reply(Reply::Loaded { purpose: LoadPurpose::Edit, capture: Some(capture), error: None });
                                }
                                Err(error) => reply(Reply::Loaded { purpose: LoadPurpose::Edit, capture: None, error: Some(error) }),
                            }
                        }
                        Job::UploadBytes { seq, name, mime, bytes, dest } => {
                            spawn_upload(seq, dest, name, Arc::new(bytes), mime, None, upload_tx.clone(), proxy.clone());
                        }
                        Job::Recognize { tag, bitmap } => {
                            let _ = ocr_tx.send(OcrJob::Read(tag, bitmap));
                        }
                        Job::AddFile { seq, path, kind, width, height, bytes, thumb, app, title, remember, upload, upload_name } => {
                            let mut id = None;
                            if let (true, Some(h)) = (remember, history.as_ref()) {
                                let entry = NewEntry { created_ms: now_ms(), kind, path: Some(path.to_string_lossy().into_owned()), width, height, bytes, app, title };
                                if let Ok(new_id) = h.insert(&entry) {
                                    id = Some(new_id);
                                    if let Ok(png) = encode::png_bytes(&thumb.thumbnail(THUMB_W, THUMB_H), encode::PngEffort::Fast) {
                                        let _ = h.set_thumbnail(new_id, &png);
                                    }
                                }
                            }
                            if let Some(dest) = upload {
                                match std::fs::read(&path) {
                                    Ok(data) => {
                                        let name = upload_name.clone().unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                                        spawn_upload(seq, dest, name, Arc::new(data), mime_for(&path), id, upload_tx.clone(), proxy.clone());
                                    }
                                    Err(e) => reply(Reply::Uploaded { seq, destination: dest.name.clone(), result: Err(format!("could not read the file: {e}")) }),
                                }
                            }
                            if id.is_some() {
                                reply(Reply::Changed);
                            }
                        }
                        Job::SetTags { items } => {
                            if let Some(h) = history.as_ref() {
                                for (id, tags) in items {
                                    let _ = h.set_tags(id, &tags);
                                }
                            }
                            reply(Reply::Changed);
                        }
                        Job::SetPath { id, path, bytes } => {
                            if let Some(h) = history.as_ref() {
                                let _ = h.set_path(id, path.as_ref().map(|p| p.to_string_lossy()).as_deref(), bytes);
                            }
                            reply(Reply::Changed);
                        }
                        Job::SetUrl { id, url } => {
                            if let Some(h) = history.as_ref() {
                                let _ = h.set_url(id, Some(&url));
                            }
                            reply(Reply::Changed);
                        }
                        Job::SetText { id, text } => {
                            if let Some(h) = history.as_ref() {
                                if h.set_text(id, &text).is_ok() {
                                    reply(Reply::Changed);
                                }
                            }
                        }
                        Job::Search { query, serial } => {
                            let (entries, total) = match history.as_ref() {
                                Some(h) => (h.search(&query).unwrap_or_default(), h.count(&query).unwrap_or(0)),
                                None => (Vec::new(), 0),
                            };
                            reply(Reply::Results { serial, entries, total });
                        }
                        Job::Thumbnail { id } => {
                            let mut bitmap = history.as_ref().and_then(|h| h.thumbnail(id).ok().flatten()).and_then(|png| encode::decode_png(&png).ok());
                            // Imported captures (ShareX's) have no thumbnail yet: make it from the file
                            // the first time it is shown, and keep it.
                            if bitmap.is_none() {
                                if let Some(h) = history.as_ref() {
                                    // Not from network paths: an unreachable share would hold up this
                                    // thread (saves, uploads) for its whole timeout.
                                    let path = h.get(id).ok().flatten().filter(|e| e.kind == MediaKind::Image).and_then(|e| e.path).filter(|p| !p.starts_with(r"\\") && !p.starts_with("//"));
                                    if let Some(b) = path.and_then(|p| load_file(Path::new(&p)).ok()) {
                                        let thumb = b.thumbnail(THUMB_W, THUMB_H);
                                        if let Ok(png) = encode::png_bytes(&thumb, encode::PngEffort::Fast) {
                                            let _ = h.set_thumbnail(id, &png);
                                        }
                                        bitmap = Some(thumb);
                                    }
                                }
                            }
                            reply(Reply::Thumbnail { id, bitmap });
                        }
                        Job::ImportShareXHistory { db } => {
                            let t = std::time::Instant::now();
                            let result = lx_core::sharex::read_history(&db).and_then(|(items, skipped)| {
                                if skipped > 0 {
                                    log::warn!("ShareX history: {skipped} items skipped (date not readable)");
                                }
                                let found = items.len();
                                let pairs: Vec<_> = items.into_iter().map(|i| (i.entry, i.url)).collect();
                                match history.as_ref() {
                                    Some(h) => h.import(&pairs).map(|added| (added, found)).map_err(|e| e.to_string()),
                                    None => Err("history is turned off or unavailable".to_string()),
                                }
                            });
                            match result {
                                Ok((added, found)) => {
                                    log::info!("ShareX history: {added} of {found} captures added in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
                                    reply(Reply::Imported { added, found, error: None });
                                    reply(Reply::Changed);
                                }
                                Err(e) => reply(Reply::Imported { added: 0, found: 0, error: Some(e) }),
                            }
                        }
                        Job::Load { id, purpose } => {
                            let entry = history.as_ref().and_then(|h| h.get(id).ok().flatten());
                            let result = match entry {
                                None => Err("That capture is no longer in history".to_string()),
                                Some(e) => match &e.path {
                                    None => Err("This capture was not saved to a file".to_string()),
                                    Some(p) => load_file(Path::new(p))
                                        .map(|bitmap| Capture { rect: lx_core::Rect::new(0, 0, bitmap.width() as i32, bitmap.height() as i32), bitmap: Arc::new(bitmap), app: e.app.clone(), title: e.title.clone() }),
                                },
                            };
                            match result {
                                Ok(capture) => reply(Reply::Loaded { purpose, capture: Some(capture), error: None }),
                                Err(error) => reply(Reply::Loaded { purpose, capture: None, error: Some(error) }),
                            }
                        }
                        Job::Delete { ids } => {
                            if let Some(h) = history.as_ref() {
                                for id in ids {
                                    let _ = h.delete(id);
                                }
                            }
                            reply(Reply::Changed);
                        }
                        Job::Backup { path, settings, history: with_history } => {
                            let t = Instant::now();
                            let result = (|| -> Result<(), String> {
                                let db = if with_history {
                                    let h = history.as_ref().ok_or("history is unavailable")?;
                                    let tmp = std::env::temp_dir().join(format!("lx-backup-{}.db", std::process::id()));
                                    h.copy_to(&tmp).map_err(|e| e.to_string())?;
                                    let bytes = std::fs::read(&tmp).map_err(|e| e.to_string());
                                    let _ = std::fs::remove_file(&tmp);
                                    Some(bytes?)
                                } else {
                                    None
                                };
                                crate::backup::write(&path, settings, db).map_err(|e| e.to_string())
                            })();
                            log::info!("backup to {} in {:.0} ms: {result:?}", path.display(), t.elapsed().as_secs_f64() * 1000.0);
                            reply(Reply::BackedUp { path, error: result.err() });
                        }
                        Job::Restore { path, scratch } => {
                            let result = crate::backup::read(&path, &scratch).and_then(|mut c| {
                                if let Some(bytes) = c.history.take() {
                                    // Checked before the open history is let go: a file that is not a
                                    // LawyerX history (or is from a newer one) changes nothing.
                                    let tmp = db_path.with_extension("db.restore");
                                    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
                                    if let Err(e) = History::open(&tmp) {
                                        let _ = std::fs::remove_file(&tmp);
                                        return Err(format!("The backup's history cannot be read: {e}"));
                                    }
                                    for side in ["db.restore-wal", "db.restore-shm"] {
                                        let _ = std::fs::remove_file(db_path.with_extension(side));
                                    }
                                    // The open history lets go of the file before it is replaced.
                                    drop(history.take());
                                    for side in ["db-wal", "db-shm"] {
                                        let _ = std::fs::remove_file(db_path.with_extension(side));
                                    }
                                    let moved = std::fs::rename(&tmp, &db_path).map_err(|e| e.to_string());
                                    history = History::open(&db_path).map_err(|e| log::error!("history unavailable after restore ({e})")).ok();
                                    moved?;
                                }
                                // A ShareX backup's history is listed in this one, as Import from ShareX does.
                                if let (Some(dir), Some(h)) = (c.sharex.as_ref(), history.as_ref()) {
                                    let db = dir.join("History.db");
                                    if db.exists() {
                                        match lx_core::sharex::read_history(&db) {
                                            Ok((items, _)) => {
                                                let pairs: Vec<_> = items.into_iter().map(|i| (i.entry, i.url)).collect();
                                                if let Err(e) = h.import(&pairs) {
                                                    log::warn!("ShareX backup history not added: {e}");
                                                }
                                            }
                                            Err(e) => log::warn!("ShareX backup history not read: {e}"),
                                        }
                                    }
                                }
                                Ok(c)
                            });
                            reply(Reply::Restored { path, result });
                            reply(Reply::Changed);
                        }
                        Job::Clear => {
                            if let Some(h) = history.as_ref() {
                                // Removes the records, not the image files.
                                if let Ok(removed) = h.prune(0) {
                                    log::info!("history cleared: {} entries removed", removed.len());
                                }
                            }
                            reply(Reply::Changed);
                        }
                    }
                }
            })
            .ok();
        Self { tx }
    }

    pub fn send(&self, job: Job) {
        let _ = self.tx.send(job);
    }
}

/// Writes an encoded capture. Returns the path and the file size.
/// When the file exists, `file_exist` decides (TaskHelpers.HandleExistsFile): `Ok(None)` is
/// "do not save".
fn save(png: &Arc<Vec<u8>>, dir: &Path, clipboard_generation: Option<u64>, name: &str, file_exist: &str) -> Result<Option<(PathBuf, u64)>, String> {
    if let Some(generation) = clipboard_generation {
        // A paste of the "PNG" clipboard format now costs nothing.
        lx_platform::os::clipboard::provide_png(generation, png.clone());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Asked on this thread, as ShareX's task does: while File exist is open, other store jobs wait.
    // With a name pattern timed to the second, two captures in one second raise it.
    let Some(path) = crate::fileexist::handle_exists(dir.join(name), file_exist) else { return Ok(None) };
    std::fs::write(&path, png.as_slice()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some((path, png.len() as u64)))
}

/// Reads a saved capture: PNG through the PNG decoder, anything else (JPEG saves, files
/// added with Upload file) through Windows Imaging.
pub fn load_file(path: &Path) -> Result<Bitmap, String> {
    let bytes = std::fs::read(path).map_err(|_| "The file has been moved or deleted".to_string())?;
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        encode::decode_png(&bytes)
    } else {
        lx_platform::os::image::load(path).map_err(|e| format!("The file could not be read: {e}"))
    }
}

/// The MIME type to upload a file as, from its extension.
pub fn mime_for(path: &std::path::Path) -> &'static str {
    match path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("tif" | "tiff") => "image/tiff",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        _ => "application/octet-stream",
    }
}

/// Uploads on its own thread: a slow server must not hold up saving or searching.
/// The folder "Save image to file as..." opened last (HelpersOptions.LastSaveDirectory).
static LAST_SAVE_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Save image to file as...: asks where, until a file is written or the dialog is cancelled
/// (WorkerTask.DoAfterCaptureJobs). Another format than the task's is encoded on the spot.
fn save_with_dialog(owner: isize, bitmap: &Bitmap, data: &[u8], ext: &str, name: &str, screenshots: Option<&Path>, jpeg_quality: u8) -> Option<PathBuf> {
    let filters = [("PNG (*.png)", "*.png"), ("JPEG (*.jpg, *.jpeg, *.jpe, *.jfif)", "*.jpg;*.jpeg;*.jpe;*.jfif"), ("Bitmap (*.bmp)", "*.bmp"), ("All files (*.*)", "*.*")];
    let index = if ext == "jpg" { 1 } else { 0 };
    loop {
        let start = LAST_SAVE_DIR.lock().ok().and_then(|d| d.clone()).filter(|d| d.is_dir()).or_else(|| screenshots.map(Path::to_path_buf));
        let title = format!("Choose a folder to save {name}");
        let mut chosen = lx_platform::os::wins::save_file(owner, &title, name, start.as_deref(), &filters, index, ext)?;
        let picked = chosen.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let bytes: Option<Vec<u8>> = match picked.as_str() {
            "png" if ext != "png" => encode::png_bytes(bitmap, encode::PngEffort::Fast).ok(),
            "jpg" | "jpeg" | "jpe" | "jfif" if ext != "jpg" => encode::jpeg_bytes(bitmap, jpeg_quality).ok(),
            "bmp" => Some(encode::bmp_bytes(bitmap)),
            "png" | "jpg" | "jpeg" | "jpe" | "jfif" => None,
            _ => {
                // A format LawyerX cannot write: the file gets the task format's extension
                // instead of bytes that do not match its name.
                chosen.set_extension(ext);
                None
            }
        };
        if let Ok(mut d) = LAST_SAVE_DIR.lock() {
            *d = chosen.parent().map(Path::to_path_buf);
        }
        match std::fs::write(&chosen, bytes.as_deref().unwrap_or(data)) {
            Ok(()) => {
                log::info!("image saved to file with dialog: {}", chosen.display());
                return Some(chosen);
            }
            Err(e) => log::error!("could not save {}: {e}", chosen.display()),
        }
    }
}

/// Runs each action on the file in turn (WorkerTask.DoFileJobs): each works on the file the
/// one before it left. None when an action's result file does not exist.
fn run_actions(actions: &[crate::pipeline::ExternalProgram], mut file: PathBuf) -> Option<PathBuf> {
    for a in actions {
        let result = a.run(&file);
        let next = result.as_ref().map(|(p, _)| p.clone()).unwrap_or_else(|| file.clone());
        if !next.is_file() {
            log::warn!("action result file does not exist: {}", next.display());
            return None;
        }
        if let Some((p, delete)) = result {
            if let Some(d) = delete {
                if let Err(e) = std::fs::remove_file(&d) {
                    log::warn!("could not delete the action's input {}: {e}", d.display());
                }
            }
            file = p;
        }
    }
    Some(file)
}

/// The upload type of a file an action left, from its extension.
fn mime_of(p: &Path) -> &'static str {
    match p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("webp") => "image/webp",
        Some("tif" | "tiff") => "image/tiff",
        Some("mp4") => "video/mp4",
        Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

/// Application settings > Upload: the simultaneous upload limit (0: none) and how many times a
/// failed upload is tried again (MaxUploadFailRetry). Set from the settings by the app.
pub static UPLOAD_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static UPLOAD_RETRIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
/// UploadSettings.FileUploadReplaceProblematicCharacters.
pub static REPLACE_URL_CHARACTERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// URLHelpers.ReplaceReservedCharacters(name, "_"): anything but letters, digits and "-._~"
/// becomes one underscore per run.
pub fn replace_reserved(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || "-._~".contains(c) {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out
}

/// Uploads running now, and the signal a finished one gives to those waiting (TaskManager's
/// queue: a task over the limit waits in the queue until one ends).
static RUNNING: (std::sync::Mutex<u32>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

struct Slot;

impl Slot {
    fn take() -> Slot {
        let (lock, cv) = &RUNNING;
        let mut n = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let limit = UPLOAD_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
            if limit == 0 || *n < limit {
                break;
            }
            n = cv.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        Slot
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let (lock, cv) = &RUNNING;
        let mut n = lock.lock().unwrap_or_else(|e| e.into_inner());
        *n = n.saturating_sub(1);
        cv.notify_all();
    }
}

fn spawn_upload(seq: u64, dest: Destination, name: String, png: Arc<Vec<u8>>, mime: &'static str, history_id: Option<i64>, store: Sender<Job>, proxy: EventLoopProxy<UserEvent>) {
    let _ = std::thread::Builder::new().name("lx-upload".into()).spawn(move || {
        let _slot = Slot::take();
        let name = if REPLACE_URL_CHARACTERS.load(std::sync::atomic::Ordering::Relaxed) { replace_reserved(&name) } else { name };
        // The large file warning and Before upload, waited for as ShareX's DoUploadJob does.
        let Some(dest) = crate::uploadwins::before_upload(seq, &name, &png, dest) else {
            let _ = proxy.send_event(UserEvent::Service(Reply::UploadCancelled { seq }));
            return;
        };
        let t = Instant::now();
        let file = upload::File { name: &name, mime, bytes: &png };
        let mut outcome = upload::upload_with(&dest, &file, std::time::Duration::from_secs(60), &crate::uploadwins::upload_options());
        // WorkerTask.DoUploadJob: a failed upload is tried again, up to MaxUploadFailRetry times.
        let retries = UPLOAD_RETRIES.load(std::sync::atomic::Ordering::Relaxed);
        let mut retry = 1;
        while outcome.is_err() && retry <= retries {
            log::info!("Upload failed. Retrying upload.");
            outcome = upload::upload_with(&dest, &file, std::time::Duration::from_secs(60), &crate::uploadwins::upload_options());
            retry += 1;
        }
        let record = crate::uploadwins::Record::of(seq, &dest.name, &name, &outcome);
        let result = match outcome {
            Ok(done) => {
                log::info!("uploaded to {} in {:.0} ms", dest.name, t.elapsed().as_secs_f64() * 1000.0);
                if let Some(id) = history_id {
                    let _ = store.send(Job::SetUrl { id, url: done.url.clone() });
                }
                Ok(done.url)
            }
            Err(e) => {
                // `Display` of the error never includes the response body or credentials.
                log::warn!("upload to {} failed: {e}", dest.name);
                Err(e.to_string())
            }
        };
        let _ = proxy.send_event(UserEvent::Service(Reply::UploadInfo(Box::new(record))));
        let _ = proxy.send_event(UserEvent::Service(Reply::Uploaded { seq, destination: dest.name.clone(), result }));
    });
}
#[cfg(test)]
mod format_tests {
    use super::*;

    #[test]
    fn url_problematic_characters_become_one_underscore() {
        assert_eq!(replace_reserved("my shot (1).png"), "my_shot_1_.png");
        assert_eq!(replace_reserved("a~b-c_d.e"), "a~b-c_d.e");
    }

    #[test]
    fn thumbnails_are_made_as_sharex_makes_them() {
        let dir = std::env::temp_dir().join(format!("lx-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shot = dir.join("Shot.png");
        std::fs::write(&shot, b"x").unwrap();
        let image = Bitmap::filled(400, 200, [10, 20, 30, 0]);
        let t = ThumbSpec { width: 200, height: 0, name: "-thumbnail".into(), check_size: false };
        let p = write_thumbnail(&image, &shot, &t).unwrap();
        assert_eq!(p.file_name().unwrap(), "Shot-thumbnail.jpg");
        let again = write_thumbnail(&image, &shot, &t).unwrap();
        assert_eq!(again.file_name().unwrap(), "Shot-thumbnail (1).jpg", "an existing thumbnail is kept");
        // Only bigger images get one, when asked.
        assert!(write_thumbnail(&image, &shot, &ThumbSpec { width: 500, height: 100, check_size: true, ..t.clone() }).is_none());
        assert!(write_thumbnail(&image, &shot, &ThumbSpec { width: 0, height: 0, ..t }).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
    use crate::settings::ImageFormat;

    #[test]
    fn jpeg_and_png_saves_load_back() {
        let dir = std::env::temp_dir().join(format!("lx-load-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let b = Bitmap::filled(64, 40, [30, 60, 90, 255]);
        let jpg = dir.join("a.jpg");
        std::fs::write(&jpg, encode::jpeg_bytes(&b, 90).unwrap()).unwrap();
        let png = dir.join("a.png");
        std::fs::write(&png, encode::png_bytes(&b, encode::PngEffort::Fast).unwrap()).unwrap();
        let j = load_file(&jpg).unwrap();
        assert_eq!((j.width(), j.height()), (64, 40));
        assert!(j.pixel(10, 10).iter().zip([30u8, 60, 90]).all(|(a, b)| (*a as i32 - b as i32).abs() <= 3));
        assert_eq!(load_file(&png).unwrap(), b);
        assert!(load_file(&dir.join("missing.png")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_sharex_image_format_is_written_with_its_options() {
        use lx_core::imagetools::convert::{Format, Options};
        let mut noisy = Bitmap::new(200, 150);
        let mut seed = 7u32;
        for y in 0..150 {
            for x in 0..200 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                noisy.set_pixel(x, y, [(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255]);
            }
        }
        let save = |format, auto: Option<u64>| ImageSave { opts: Options { format, ..Default::default() }, auto_jpeg: auto, auto_quality: true };
        for (f, ext, magic) in [(Format::Png, "png", &[0x89, b'P', b'N', b'G'][..]), (Format::Webp, "webp", &b"RIFF"[..]), (Format::Gif, "gif", &b"GIF8"[..]), (Format::Bmp, "bmp", &b"BM"[..]), (Format::Jpeg, "jpg", &[0xFF, 0xD8][..])] {
            let (bytes, e, _) = save(f, None).encode(&noisy).unwrap();
            assert_eq!(e, ext);
            assert!(bytes.starts_with(magic), "{ext}");
        }
        // Over the size limit: JPEG, at the quality that fits (or 70).
        let (bytes, e, mime) = save(Format::Bmp, Some(30_000)).encode(&noisy).unwrap();
        assert_eq!((e, mime), ("jpg", "image/jpeg"));
        assert!(bytes.len() < 90_000 * 4);
        assert_eq!(save(Format::Bmp, Some(10_000_000)).encode(&noisy).unwrap().1, "bmp", "under the limit it stays");
    }

    #[test]
    fn auto_keeps_png_for_screens_and_switches_for_photos() {
        let f = |format| SaveFormat { pattern: String::new(), format, jpeg_quality: 85, auto_jpeg_kb: 64, thumbnail: None, sub_folder: String::new(), file_exist: "UniqueName".into(), name: Default::default(), image: None };
        let flat = Bitmap::filled(400, 300, [240, 240, 240, 255]);
        let mut noisy = Bitmap::new(400, 300);
        let mut seed = 1u32;
        for y in 0..300 {
            for x in 0..400 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                noisy.set_pixel(x, y, [(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255]);
            }
        }
        assert_eq!(f(ImageFormat::Auto).encode(&flat).unwrap().1, "png");
        let (bytes, ext, mime) = f(ImageFormat::Auto).encode(&noisy).unwrap();
        assert_eq!((ext, mime), ("jpg", "image/jpeg"));
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
        assert_eq!(f(ImageFormat::Jpeg).encode(&flat).unwrap().1, "jpg");
        assert_eq!(f(ImageFormat::Png).encode(&noisy).unwrap().1, "png");
    }
}

#[cfg(test)]
mod action_run_tests {
    use super::*;
    use crate::pipeline::ExternalProgram;

    /// Runs real programs, hidden: a copy to a new extension that deletes its input, then one
    /// that deletes the file (the task must stop: no file).
    #[test]
    fn actions_run_in_turn_and_a_missing_result_stops_the_task() {
        let dir = std::env::temp_dir().join(format!("lx-actions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("shot one.png");
        std::fs::write(&input, b"png").unwrap();
        let copy = ExternalProgram { active: true, name: "copy".into(), path: "%ComSpec%".into(), args: "/c copy \"$input\" \"$output\"".into(), output_ext: "bak".into(), hidden: true, delete_input: true, ..Default::default() };
        let out = run_actions(std::slice::from_ref(&copy), input.clone()).expect("a file is left");
        assert_eq!(out, dir.join("shot one.bak"));
        assert!(out.is_file() && !input.exists(), "the copy exists and its input was deleted");
        let del = ExternalProgram { active: true, name: "del".into(), path: "%ComSpec%".into(), args: "/c del \"$input\"".into(), hidden: true, ..Default::default() };
        assert_eq!(run_actions(&[del], out.clone()), None, "no file left: the task stops");
        // A program that is not there is skipped; the file stays.
        std::fs::write(&input, b"png").unwrap();
        let missing = ExternalProgram { active: true, path: "C:\no such\tool.exe".into(), ..Default::default() };
        assert_eq!(run_actions(&[missing], input.clone()), Some(input.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
