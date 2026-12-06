//! ShareX's FFmpeg screen recorder (ScreenRecordUseNative off): ffmpeg.exe records the area
//! with the Screen recording options' sources and encoders. Pause ends the current part and
//! resume starts the next; the parts are joined at the end (ScreenRecordManager's concat).
//! With ScreenRecordTwoPassEncoding (always for GIF, WebP and APNG) the recording is lossless
//! x264 first and is encoded with the options afterwards (ProcessTwoPassEncoding).

use crate::ffmpeg::{self, Run};
use crate::ffmpegopts::{self as fo, Job};
use crate::tasksettings::TaskDoc;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub struct FfRecorder {
    exe: PathBuf,
    doc: TaskDoc,
    job: Job,
    /// Finished parts, oldest first.
    parts: Vec<PathBuf>,
    /// Parts ffmpeg is still finishing after `q` (pause does not wait for them).
    closing: Vec<std::thread::JoinHandle<()>>,
    run: Option<(Run, PathBuf, Instant)>,
    /// Recorded time before the current part.
    before: Duration,
    pub two_pass: bool,
}

/// How the recording stands.
#[derive(Debug, PartialEq)]
pub enum State {
    Recording,
    Paused,
    /// ffmpeg ended on its own: a fixed duration was reached.
    Ended,
    /// ffmpeg stopped without writing the part: its output.
    Failed(String),
}

/// Why a recording failed.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// Shown in a message box (ScreenRecordManager.cs:401).
    Message(String),
    /// ffmpeg's whole output. FFmpegCLIManager with ShowError shows it in an output box titled
    /// "FFmpeg error", scrolled to the end (FFmpegCLIManager.cs:98-101).
    FFmpeg(String),
}

impl Failure {
    /// ffmpeg's output, or this message when it wrote nothing.
    fn ffmpeg(output: String, otherwise: &str) -> Failure {
        if output.trim().is_empty() {
            Failure::Message(otherwise.into())
        } else {
            Failure::FFmpeg(output)
        }
    }
}

impl From<String> for Failure {
    fn from(m: String) -> Failure {
        Failure::Message(m)
    }
}

impl FfRecorder {
    /// Checks ffmpeg and the sources (CheckFFmpeg, IsSourceSelected) and starts recording.
    /// `job.preview.output` is where the recording goes, without its extension.
    pub fn start(doc: TaskDoc, mut job: Job, two_pass: bool) -> Result<FfRecorder, String> {
        let Some(exe) = ffmpeg::locate(&doc) else { return Err(ffmpeg::missing_message(&doc)) };
        if !fo::source_selected(&doc) {
            return Err("FFmpeg video and audio source can't both be \"None\".".into());
        }
        // Animated images always record losslessly first.
        let two_pass = two_pass || fo::animated(&doc);
        job.lossless = two_pass;
        job.input = None;
        let mut r = FfRecorder { exe, doc, job, parts: Vec::new(), closing: Vec::new(), run: None, before: Duration::ZERO, two_pass };
        r.start_part()?;
        Ok(r)
    }

    /// The file this recording is written to (the first pass for two-pass).
    pub fn recording_path(&self) -> PathBuf {
        Path::new(&self.job.preview.output).with_extension(self.recorded_ext())
    }

    fn recorded_ext(&self) -> &'static str {
        if self.two_pass {
            "mp4"
        } else {
            fo::extension(&self.doc)
        }
    }

    fn part_path(&self, n: usize) -> PathBuf {
        let base = self.recording_path();
        if n == 0 {
            return base;
        }
        let stem = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        base.with_file_name(format!("{stem}-part{n}.{}", self.recorded_ext()))
    }

    fn start_part(&mut self) -> Result<(), String> {
        let path = self.part_path(self.parts.len());
        let _ = std::fs::remove_file(&path);
        let mut job = self.job.clone();
        job.preview.output = path.to_string_lossy().into_owned();
        // A fixed duration counts what is left of it.
        if job.preview.duration > 0.0 {
            job.preview.duration = (job.preview.duration - self.before.as_secs_f32()).max(0.1);
        }
        let args = fo::commands(&self.doc, &job).ok_or_else(|| "FFmpeg video and audio source can't both be \"None\".".to_string())?;
        log::info!("ffmpeg recording: {args}");
        let run = Run::start(&self.exe, &args, None, None).map_err(|e| format!("{}: {e}", self.exe.display()))?;
        self.run = Some((run, path, Instant::now()));
        Ok(())
    }

    pub fn elapsed(&self) -> Duration {
        self.before + self.run.as_ref().map(|r| r.2.elapsed()).unwrap_or_default()
    }

    pub fn is_paused(&self) -> bool {
        self.run.is_none()
    }

    pub fn state(&mut self) -> State {
        let Some((run, path, _)) = self.run.as_mut() else { return State::Paused };
        match run.finished() {
            None => State::Recording,
            Some(_) if path.exists() => State::Ended,
            Some(_) => State::Failed(run.output()),
        }
    }

    /// Ends the current part as ShareX does (`q`, then ffmpeg writes the file out), on its own
    /// thread so a pause does not hold up the window. Only an ffmpeg that is still there after
    /// two minutes is ended by force.
    fn end_part(&mut self) {
        if let Some((mut run, path, started)) = self.run.take() {
            self.before += started.elapsed();
            self.parts.push(path);
            run.stop();
            if let Ok(t) = std::thread::Builder::new().name("lx-ffmpeg-part".into()).spawn(move || {
                if !run.wait_for(Duration::from_secs(120)) {
                    log::warn!("ffmpeg did not finish the recording part: {}", ffmpeg::last_line(&run.output()).unwrap_or_default());
                }
            }) {
                self.closing.push(t);
            }
        }
    }

    /// Waits for the parts ffmpeg is still writing; keeps those that were written.
    fn settle(&mut self) {
        for t in self.closing.drain(..) {
            let _ = t.join();
        }
        self.parts.retain(|p| p.exists());
    }

    pub fn pause(&mut self) {
        self.end_part();
    }

    pub fn resume(&mut self) -> Result<(), String> {
        if self.run.is_none() {
            self.start_part()?;
        }
        Ok(())
    }

    /// Stops and throws the recording away.
    pub fn abort(mut self) {
        if let Some((run, ..)) = self.run.as_mut() {
            run.kill();
        }
        if let Some((mut run, path, _)) = self.run.take() {
            run.wait();
            self.parts.push(path);
        }
        for t in self.closing.drain(..) {
            let _ = t.join();
        }
        for p in &self.parts {
            let _ = std::fs::remove_file(p);
        }
    }

    /// Stops, joins the parts and (two-pass) encodes with the options into `final_dir`
    /// named `final_stem`. Returns the file and how long the recording is.
    pub fn finish(mut self, final_path: impl Fn(&str) -> PathBuf) -> Result<(PathBuf, Duration), Failure> {
        // ffmpeg's own words when it stopped early (a device it could not open, a bad command).
        let failed = match self.state() {
            State::Failed(output) => Some(output),
            _ => None,
        };
        self.end_part();
        self.settle();
        let duration = self.before;
        let Some(first) = self.parts.first().cloned() else { return Err(Failure::ffmpeg(failed.unwrap_or_default(), "FFmpeg did not write a recording.")) };
        let recorded = if self.parts.len() > 1 {
            let temp = first.with_file_name(format!("{}-temp.{}", first.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), self.recorded_ext()));
            let list = PathBuf::from(format!("{}.txt", temp.display()));
            let contents = self.parts.iter().map(|p| format!("file '{}'", p.display())).collect::<Vec<_>>().join("\r\n");
            std::fs::write(&list, contents).map_err(|e| e.to_string())?;
            let (ok, out) = ffmpeg::run_to_end(&self.exe, &format!("-f concat -safe 0 -i \"{}\" -c copy \"{}\"", list.display(), temp.display()), Duration::from_secs(600));
            let _ = std::fs::remove_file(&list);
            if !ok {
                return Err(Failure::ffmpeg(out, "FFmpeg could not join the recording."));
            }
            for p in &self.parts {
                let _ = std::fs::remove_file(p);
            }
            std::fs::rename(&temp, &first).map_err(|e| e.to_string())?;
            first
        } else {
            first
        };
        if !self.two_pass {
            return Ok((recorded, duration));
        }
        // Out of the way of the encoded file, which may want the same name.
        let lossless = recorded.with_file_name(format!("{}-lossless.mp4", recorded.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
        let recorded = if std::fs::rename(&recorded, &lossless).is_ok() { lossless } else { recorded };
        let ext = fo::extension(&self.doc);
        let output = final_path(ext);
        let input = recorded.to_string_lossy().into_owned();
        let out = output.to_string_lossy().into_owned();
        let args = if fo::get_codec(&self.doc) == "gif" {
            fo::gif_args(&self.doc, &input, &out)
        } else {
            let mut job = self.job.clone();
            job.lossless = false;
            job.input = Some(input);
            job.preview.output = out;
            job.preview.duration = 0.0;
            fo::args(&self.doc, &job, false).unwrap_or_default()
        };
        log::info!("ffmpeg encoding: {args}");
        let (ok, text) = ffmpeg::run_to_end(&self.exe, &args, Duration::from_secs(24 * 3600));
        if !output.eq(&recorded) {
            let _ = std::fs::remove_file(&recorded);
        }
        if !ok {
            return Err(Failure::ffmpeg(text, "FFmpeg could not encode the recording."));
        }
        if !output.exists() {
            return Err(Failure::Message("FFmpeg could not encode the recording.".into()));
        }
        Ok((output, duration))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpegopts::Preview;

    fn doc_with(exe: &Path, custom: &str) -> TaskDoc {
        let mut d = TaskDoc::default();
        d.set("CaptureSettings.FFmpegOptions.OverrideCLIPath", true);
        d.set("CaptureSettings.FFmpegOptions.CLIPath", exe.to_string_lossy().into_owned());
        d.set("CaptureSettings.FFmpegOptions.UseCustomCommands", true);
        d.set("CaptureSettings.FFmpegOptions.CustomCommands", custom);
        d
    }

    fn job(out: &Path) -> Job {
        Job { preview: Preview { fps: 10, area: (0, 0, 64, 48), duration: 0.0, cursor: false, output: out.to_string_lossy().into_owned() }, lossless: false, input: None, monitors: Vec::new() }
    }

    // A test pattern instead of the screen: nothing on the desktop is touched.
    const PATTERN: &str = "-re -f lavfi -i testsrc=size=64x48:rate=10 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -y \"$output$\"";

    #[test]
    fn records_pauses_resumes_and_joins_the_parts() {
        let Some(exe) = ffmpeg::locate(&TaskDoc::default()) else { return };
        let dir = std::env::temp_dir().join(format!("lx-ffrec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = FfRecorder::start(doc_with(&exe, PATTERN), job(&dir.join("rec")), false).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(r.state(), State::Recording);
        r.pause();
        assert!(r.is_paused());
        r.resume().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let (path, duration) = r.finish(|ext| dir.join(format!("final.{ext}"))).unwrap();
        assert_eq!(path, dir.join("rec.mp4"));
        assert!(duration >= Duration::from_secs(2));
        let (_, out) = ffmpeg::run_to_end(&exe, &format!("-i \"{}\"", path.display()), Duration::from_secs(20));
        let info = ffmpeg::video_info(&path, &out).unwrap();
        assert!(info.duration >= 2.0, "{info:?}");
        assert!(!dir.join("rec-part1.mp4").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lossless_recording_is_encoded_with_the_options() {
        let Some(exe) = ffmpeg::locate(&TaskDoc::default()) else { return };
        let dir = std::env::temp_dir().join(format!("lx-ffrec2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = dir.join("rec.mp4");
        let (ok, _) = ffmpeg::run_to_end(&exe, &format!("-f lavfi -i testsrc=size=64x48:rate=10:duration=1 -c:v libx264 -qp 0 -y \"{}\"", first.display()), Duration::from_secs(30));
        assert!(ok);
        for (codec, ext) in [("libx264", "mp4"), ("gif", "gif"), ("libvpx_vp9", "webm")] {
            let mut doc = doc_with(&exe, "");
            doc.set("CaptureSettings.FFmpegOptions.VideoCodec", codec);
            let (ok, _) = ffmpeg::run_to_end(&exe, &format!("-f lavfi -i testsrc=size=64x48:rate=10:duration=1 -c:v libx264 -qp 0 -y \"{}\"", first.display()), Duration::from_secs(30));
            assert!(ok);
            let r = FfRecorder { exe: exe.clone(), doc, job: job(&dir.join("rec")), parts: vec![first.clone()], closing: Vec::new(), run: None, before: Duration::from_secs(1), two_pass: true };
            let (path, _) = r.finish(|e| dir.join(format!("final.{e}"))).unwrap();
            assert_eq!(path, dir.join(format!("final.{ext}")));
            assert!(std::fs::metadata(&path).unwrap().len() > 0);
            assert!(!first.exists() && !dir.join("rec-lossless.mp4").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffmpegs_own_error_is_what_the_user_sees() {
        let Some(exe) = ffmpeg::locate(&TaskDoc::default()) else { return };
        let dir = std::env::temp_dir().join(format!("lx-ffrec3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = FfRecorder::start(doc_with(&exe, "-f lavfi -i no_such_source -y \"$output$\""), job(&dir.join("rec")), false).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while r.state() == State::Recording && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        let e = r.finish(|ext| dir.join(format!("x.{ext}"))).unwrap_err();
        let Failure::FFmpeg(out) = e else { panic!("{e:?}") };
        assert!(out.contains("no_such_source"), "the whole output, for the FFmpeg error box: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_source_or_ffmpeg_is_reported_as_sharex_does() {
        let mut d = TaskDoc::default();
        d.set("CaptureSettings.FFmpegOptions.OverrideCLIPath", true);
        d.set("CaptureSettings.FFmpegOptions.CLIPath", "C:/nowhere/ffmpeg.exe");
        let e = FfRecorder::start(d, job(Path::new("x")), false).err().unwrap();
        assert!(e.starts_with("FFmpeg does not exist"));
        let Some(exe) = ffmpeg::locate(&TaskDoc::default()) else { return };
        let mut d = doc_with(&exe, "");
        d.set("CaptureSettings.FFmpegOptions.VideoSource", "");
        d.set("CaptureSettings.FFmpegOptions.AudioSource", "");
        let e = FfRecorder::start(d, job(Path::new("x")), false).err().unwrap();
        assert_eq!(e, "FFmpeg video and audio source can't both be \"None\".");
    }
}
